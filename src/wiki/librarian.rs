//! The runs of the Librarian (section 17): when one is due, its turn, and the application of
//! its result.
//!
//! A run starts one worker turn of the agent `librarian` for the step `file` under the reserved
//! key `librarian`. Its run folder `tickets/librarian/file/<stamp>/` holds `base/`, an export of
//! the wiki at its last commit, and `wiki/`, a second export that is the working folder of the
//! session. The session view gets the journal entries and the inbox notes that wait, the masked
//! streams of their turns, and a copy of the memory of the person. When the turn ends with a
//! result, [`apply_pending`] tests `wiki/` against `base/`, commits the changes on top of the
//! base commit as the writer `librarian`, and merges them into `main` of the wiki. Only one run
//! is open at a time: a new turn needs no running Librarian turn and no run that waits.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ::time::OffsetDateTime;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::lint::{self, Move};
use crate::config::Config;
use crate::ctx::Ctx;
use crate::curator::records;
use crate::curator::runs::{chain, open_runs, Chain, RunEvents};
use crate::executor::Secrets;
use crate::ledger::journal::JournalRow;
use crate::ledger::notices::{NewNotice, NoticeIssue};
use crate::ledger::turns::STATUS_RUNNING;
use crate::ledger::Ledger;
use crate::memory::Writer;
use crate::paths::{TicketKey, TurnId};
use crate::questions;
use crate::tick::Pass;
use crate::turn::{LaunchRequest, Refusal, TurnKind, ViewFile};
use crate::util::fs::{atomic_write, ensure_dir, read_optional};
use crate::util::git::{self, Author};
use crate::util::time;

/// The agent of the Librarian, and the reserved key of its turns.
pub const LIBRARIAN: &str = "librarian";
/// The step of a Librarian turn.
pub const STEP: &str = "file";
pub const EVENT_STARTED: &str = "librarian-started";
pub const EVENT_APPLIED: &str = "librarian-applied";
pub const EVENT_FAILED: &str = "librarian-failed";
/// The events of the runs of the Librarian.
pub const EVENTS: RunEvents = RunEvents {
    started: EVENT_STARTED,
    applied: EVENT_APPLIED,
    failed: EVENT_FAILED,
};
/// The failed runs in a row that give the person a notice. After them, the tick starts no run
/// until the person starts one with `vision wiki file`. A run that failed at a usage limit or
/// with a login problem does not count.
pub const FAILURES_FOR_NOTICE: usize = 3;
/// The newest runs that [`failure_streak`] reads. Failures that do not count can stand between
/// the ones that count.
const STREAK_RUNS: u32 = 50;
/// The biggest stream of a turn that a run gets, in bytes.
pub const MAX_STREAM_BYTES: u64 = 2_000_000;
/// The biggest `log.md` that a run leaves, in bytes, well under [`lint::MAX_PAGE_BYTES`]. The
/// oldest lines go first, and the git history of the wiki keeps them.
pub const MAX_LOG_BYTES: usize = lint::MAX_PAGE_BYTES / 2;
/// The author of the commits of the Librarian in the wiki.
const AUTHOR: Author<'static> = Author {
    name: "librarian",
    email: "librarian@localhost",
};
/// The sections of a journal entry that hold something to file.
const WORTH_FILING: [&str; 5] = [
    "Learned",
    "Decisions",
    "Notes",
    "Errors and fixes",
    "Answers",
];

/// The reserved key of the turns of the Librarian.
pub fn key() -> Result<TicketKey> {
    TicketKey::parse(LIBRARIAN)
}

/// One journal entry of a run, with the [`JournalRow::hash_for_wiki`] of the text that the run
/// got.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryInput {
    pub turn: String,
    pub hash: String,
}

/// The detail of `librarian-started`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Started {
    /// The first turn of the run.
    pub turn: String,
    pub why: String,
    /// The run folder, with `base/` and `wiki/`.
    pub dir: String,
    /// The commit of the wiki that the run started from.
    pub base: String,
    pub entries: Vec<EntryInput>,
    /// The file names of the inbox notes.
    pub notes: Vec<String>,
}

/// The detail of `librarian-applied`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    pub turn: String,
    pub last_turn: String,
    /// The commit of the run in the wiki.
    pub commit: String,
    pub filed: Vec<String>,
    pub skipped: Vec<String>,
    pub summary: String,
}

/// The detail of `librarian-failed`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failed {
    pub turn: String,
    pub last_turn: String,
    pub reason: String,
    /// The problems that the tests of the wiki found. The next run gets them.
    pub problems: Vec<String>,
    /// For a turn that failed at a usage limit or with a login problem: that cause, such as
    /// "a login problem". Such a failure does not count toward [`FAILURES_FOR_NOTICE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<String>,
}

/// The result object of a Librarian turn (`agents/librarian.schema.json`).
#[derive(Clone, Debug, Default, Deserialize)]
struct Output {
    summary: String,
    filed: Vec<String>,
    skipped: Vec<Skip>,
    moved: Vec<Move>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Skip {
    id: String,
    why: String,
}

/// What waits for the Librarian.
#[derive(Clone, Debug, Default)]
pub struct Waiting {
    /// The rows of the entries whose text the wiki did not get, oldest turn first.
    pub entries: Vec<JournalRow>,
    /// The inbox notes, oldest first.
    pub notes: Vec<PathBuf>,
}

impl Waiting {
    pub fn len(&self) -> usize {
        self.entries.len() + self.notes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The journal entries and the inbox notes that wait for the Librarian.
pub fn waiting(ctx: &Ctx, ledger: &Ledger) -> Result<Waiting> {
    let home = ctx.paths.home();
    let entries = ledger
        .journal_rows_to_file()?
        .into_iter()
        .filter(|row| row.path.as_deref().is_some_and(|p| home.join(p).is_file()))
        .collect();
    Ok(Waiting {
        entries,
        notes: markdown_files(&ctx.paths.inbox_dir()),
    })
}

/// The Markdown files at the top of a folder, by name, such as the notes of the inbox. The
/// name of a note starts with its time, so the order of the names is the order of the notes.
pub fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            let name = file_name(p);
            name.ends_with(".md") && !name.starts_with('.')
        })
        .collect();
    out.sort();
    out
}

/// Why a run is due now, or `None`: [`Config::librarian`] `batch` entries and notes wait, or
/// the oldest of them waits `wait_minutes` minutes.
pub fn due(config: &Config, waiting: &Waiting, now: OffsetDateTime) -> Option<String> {
    let count = waiting.len();
    if count == 0 {
        return None;
    }
    if count >= config.librarian.batch as usize {
        return Some(format!("{count} journal entr(y/ies) and note(s) wait"));
    }
    let oldest = waiting
        .entries
        .iter()
        .filter_map(|row| row.written.as_deref())
        .filter_map(|at| time::parse_rfc3339(at).ok())
        .chain(waiting.notes.iter().filter_map(|p| modified(p)))
        .min()?;
    let minutes = time::seconds_between(oldest, now) / 60;
    (minutes >= i64::from(config.librarian.wait_minutes)).then(|| {
        format!("the oldest of {count} journal entr(y/ies) and note(s) waits {minutes} minutes")
    })
}

fn modified(path: &Path) -> Option<OffsetDateTime> {
    let at = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(OffsetDateTime::from(at))
}

/// What a start did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// A new turn runs with these inputs.
    Started {
        turn: String,
        entries: usize,
        notes: usize,
    },
    /// Nothing waits that has something to file.
    Nothing,
    /// A run is open: its turn runs, or its result waits to be applied.
    Busy { turn: String },
}

/// Starts a Librarian turn with the oldest entries and notes that wait, at most `batch` of
/// them, unless a run is open. An entry with nothing to file is marked filed with no turn. A
/// refusal of the budget is a [`Refusal`] in the error.
pub fn start(
    ctx: &Ctx,
    ledger: &Ledger,
    why: &str,
    actor: &str,
    now: OffsetDateTime,
) -> Result<Start> {
    if let Some(row) = open_runs(ledger, EVENTS)?.into_iter().next() {
        let turn = records::detail_of::<Started>(&row)
            .map(|s| s.turn)
            .unwrap_or_default();
        return Ok(Start::Busy { turn });
    }
    if let Some(row) = ledger
        .turns_with_status(STATUS_RUNNING)?
        .into_iter()
        .find(|t| t.agent.as_deref() == Some(LIBRARIAN))
    {
        return Ok(Start::Busy { turn: row.id });
    }
    let config = ctx.config()?;
    let batch = config.librarian.batch as usize;
    let waiting = waiting(ctx, ledger)?;
    // The notes first: they are few, and the backlog of a seed never holds them back.
    let notes: Vec<PathBuf> = waiting.notes.into_iter().take(batch).collect();
    let mut entries: Vec<(JournalRow, PathBuf)> = Vec::new();
    for row in waiting.entries {
        if notes.len() + entries.len() >= batch {
            break;
        }
        let (Some(rel), Some(hash)) = (row.path.clone(), row.hash_for_wiki().map(str::to_string))
        else {
            continue;
        };
        let path = ctx.paths.home().join(rel);
        let text = read_optional(&path)?.unwrap_or_default();
        let worth = WORTH_FILING
            .iter()
            .any(|name| crate::journal::entry::section(&text, name).is_some());
        if !worth {
            ledger.set_entry_filed(&row.turn, &hash, &time::rfc3339(now))?;
            continue;
        }
        entries.push((row, path));
    }
    if entries.is_empty() && notes.is_empty() {
        return Ok(Start::Nothing);
    }
    super::ensure(&ctx.paths)?;
    let wiki = ctx.paths.wiki_dir();
    let base = {
        let _lock = super::lock(&wiki)?;
        commit_hand_edits(&wiki, config)?;
        git::run(&wiki, &["rev-parse", "HEAD"])?
    };
    let stamp = format!(
        "{}-{}",
        time::compact(now),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let dir = ctx.paths.ticket_dir(&key()?).join(STEP).join(stamp);
    let request = match prepare(ctx, config, ledger, &dir, &base, &entries, &notes) {
        Ok(request) => request,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let started = Started {
        turn: String::new(),
        why: why.to_string(),
        dir: dir.display().to_string(),
        base,
        entries: entries
            .iter()
            .map(|(row, _)| EntryInput {
                turn: row.turn.clone(),
                hash: row.hash_for_wiki().unwrap_or_default().to_string(),
            })
            .collect(),
        notes: notes.iter().map(|p| file_name(p)).collect(),
    };
    let launched = questions::launch_claimed(ctx, ledger, &request, |ledger, launched| {
        if ledger.running_turns_of_agent(LIBRARIAN)? > 1 {
            bail!("a different Librarian turn started meanwhile");
        }
        if !open_runs(ledger, EVENTS)?.is_empty() {
            bail!("a different Librarian run started meanwhile");
        }
        let id = launched.id.to_string();
        records::add(
            ledger,
            actor,
            EVENT_STARTED,
            &id,
            &Started {
                turn: id.clone(),
                ..started.clone()
            },
        )?;
        Ok(())
    });
    let launched = match launched {
        Ok(launched) => launched,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    ctx.log(&format!(
        "librarian: started the turn {} ({why}) with {} journal entr(y/ies) and {} note(s)",
        launched.id,
        entries.len(),
        notes.len()
    ));
    Ok(Start::Started {
        turn: launched.id.to_string(),
        entries: entries.len(),
        notes: notes.len(),
    })
}

/// Makes the run folder: `base/` and `wiki/` from the base commit, and the masked streams in
/// `inputs/`. Gives the launch request, whose view holds the inputs of the turn.
fn prepare(
    ctx: &Ctx,
    config: &Config,
    ledger: &Ledger,
    dir: &Path,
    base: &str,
    entries: &[(JournalRow, PathBuf)],
    notes: &[PathBuf],
) -> Result<LaunchRequest> {
    let wiki = ctx.paths.wiki_dir();
    let work = dir.join("wiki");
    export(&wiki, base, &dir.join("base"))?;
    export(&wiki, base, &work)?;
    let mut view = Vec::new();
    let mut entry_paths = Vec::new();
    let mut stream_paths = Vec::new();
    let mut secrets: Option<Secrets> = None;
    for (row, path) in entries {
        let name = format!("{}.md", row.turn);
        view.push(ViewFile {
            from: path.clone(),
            to: format!("turns/{{turn}}/entries/{name}"),
        });
        entry_paths.push(format!(".vision/turns/{{turn}}/entries/{name}"));
        let Some(stream) = stream_of(ctx, ledger, row) else {
            continue;
        };
        if secrets.is_none() {
            secrets = Some(Secrets::read(config)?);
        }
        let secrets = secrets.as_ref().context("the secrets of [secrets]")?;
        let text = String::from_utf8_lossy(&std::fs::read(&stream)?).into_owned();
        let masked = crate::executor::gates::mask_token_forms(&secrets.mask(&text));
        let staged = dir
            .join("inputs")
            .join("streams")
            .join(format!("{}.jsonl", row.turn));
        if let Some(parent) = staged.parent() {
            ensure_dir(parent)?;
        }
        atomic_write(&staged, masked.as_bytes())?;
        view.push(ViewFile {
            from: staged,
            to: format!("turns/{{turn}}/streams/{}.jsonl", row.turn),
        });
        stream_paths.push(format!(".vision/turns/{{turn}}/streams/{}.jsonl", row.turn));
    }
    let mut note_paths = Vec::new();
    for note in notes {
        let name = file_name(note);
        view.push(ViewFile {
            from: note.clone(),
            to: format!("turns/{{turn}}/notes/{name}"),
        });
        note_paths.push(format!(".vision/turns/{{turn}}/notes/{name}"));
    }
    for (folder, source) in [
        ("decisions", ctx.paths.decisions_dir()),
        ("principles", ctx.paths.principles_dir()),
    ] {
        for file in markdown_files(&source) {
            view.push(ViewFile {
                to: format!("turns/{{turn}}/memory/{folder}/{}", file_name(&file)),
                from: file,
            });
        }
    }
    let mut request = LaunchRequest::new(key()?, LIBRARIAN, STEP, TurnKind::Worker, &work);
    request.facts = json!({
        "entries": entry_paths,
        "notes": note_paths,
        "streams": stream_paths,
        "memory": ".vision/turns/{turn}/memory",
        "problems": last_problems(ledger)?,
        "person": config.user,
    });
    request.view = view;
    Ok(request)
}

/// The stream of the turn of a journal entry, when its folder is still here and it is at most
/// [`MAX_STREAM_BYTES`].
fn stream_of(ctx: &Ctx, ledger: &Ledger, row: &JournalRow) -> Option<PathBuf> {
    let turn = ledger.turn(&row.turn).ok().flatten()?;
    let key = TicketKey::parse(&turn.ticket).ok()?;
    let id = TurnId::parse(&row.turn).ok()?;
    let stream = ctx.paths.turn(&key, &id).stream;
    let size = std::fs::metadata(&stream).ok()?.len();
    (size > 0 && size <= MAX_STREAM_BYTES).then_some(stream)
}

/// The problems of the last run when it failed, for the next run. Empty after a good run.
fn last_problems(ledger: &Ledger) -> Result<Vec<String>> {
    let Some(row) = ledger.latest_event(EVENT_STARTED)? else {
        return Ok(Vec::new());
    };
    let Some(started) = records::detail_of::<Started>(&row) else {
        return Ok(Vec::new());
    };
    Ok(
        match records::read::<Failed>(ledger, EVENT_FAILED, &started.turn)? {
            Some(failed) if failed.problems.is_empty() => vec![failed.reason],
            Some(failed) => failed.problems,
            None => Vec::new(),
        },
    )
}

/// Writes the tree of `commit` of the repo `repo` into `dest` with `git archive` and `tar`.
fn export(repo: &Path, commit: &str, dest: &Path) -> Result<()> {
    ensure_dir(dest)?;
    let tar = git::run_bytes(repo, &["archive", "--format=tar", commit])?;
    let mut child = Command::new("tar")
        .args(["-x", "-f", "-", "-C"])
        .arg(dest)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run tar")?;
    child
        .stdin
        .take()
        .context("tar has no standard input")?
        .write_all(&tar)
        .context("could not give the wiki to tar")?;
    let output = child.wait_with_output().context("tar did not end")?;
    if !output.status.success() {
        bail!(
            "tar could not unpack the wiki at {commit}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Commits each change in the wiki that is not committed yet as a commit of the person. The
/// lock of the wiki must be held.
fn commit_hand_edits(wiki: &Path, config: &Config) -> Result<()> {
    if git::run(wiki, &["status", "--porcelain"])?
        .trim()
        .is_empty()
    {
        return Ok(());
    }
    let person = Writer::person(&config.user)?;
    let (name, email) = crate::memory::store::author_of(&person);
    git::commit_all(
        wiki,
        "The edits of the person",
        Author {
            name: &name,
            email: &email,
        },
    )
}

/// The result of a run that ended with a result.
enum Outcome {
    Applied(Applied),
    /// The tests of the wiki or the merge refused the changes, with the problems.
    Refused(Vec<String>),
}

/// Applies each run whose chain of turns ended: a result is tested, committed, and merged,
/// and a failure or a refusal is recorded, with a notice after [`FAILURES_FOR_NOTICE`] failed
/// runs in a row.
pub fn apply_pending(ctx: &Ctx, ledger: &Ledger) -> Result<()> {
    for row in open_runs(ledger, EVENTS)? {
        let Some(started) = records::detail_of::<Started>(&row) else {
            continue;
        };
        let first = started.turn.clone();
        let failure = match chain(ctx, ledger, &first) {
            Ok(Chain::Running(_)) => None,
            Ok(Chain::Done(last, outcome)) => {
                match apply(ctx, ledger, &started, outcome.result.as_ref()) {
                    Ok(Outcome::Applied(applied)) => {
                        let applied = Applied {
                            last_turn: last,
                            ..applied
                        };
                        records::add(ledger, "tick", EVENT_APPLIED, &first, &applied)?;
                        ctx.log(&format!(
                            "librarian: the run {first} filed {} input(s) as {}",
                            applied.filed.len(),
                            applied.commit
                        ));
                        let _ = std::fs::remove_dir_all(&started.dir);
                        None
                    }
                    Ok(Outcome::Refused(problems)) => Some((
                        last,
                        format!("Vision refused its changes: {}", problems.join("; ")),
                        problems,
                        None,
                    )),
                    Err(e) => Some((
                        last,
                        format!("its result could not be applied: {e:#}"),
                        Vec::new(),
                        None,
                    )),
                }
            }
            Ok(Chain::Failed(last, outcome)) => {
                let reason = outcome.reason.map_or("unknown".into(), |r| r.to_string());
                let detail = outcome
                    .detail
                    .as_deref()
                    .map(|d| format!(": {d}"))
                    .unwrap_or_default();
                Some((
                    last,
                    format!("the turn failed with the reason {reason}{detail}"),
                    Vec::new(),
                    outside_cause(outcome.detail.as_deref()),
                ))
            }
            Err(e) => Some((
                first.clone(),
                format!("its turn could not be read: {e:#}"),
                Vec::new(),
                None,
            )),
        };
        if let Some((last, reason, problems, outside)) = failure {
            ctx.log(&format!("librarian: the run {first} failed: {reason}"));
            let counts = outside.is_none();
            records::add(
                ledger,
                "tick",
                EVENT_FAILED,
                &first,
                &Failed {
                    turn: first.clone(),
                    last_turn: last.clone(),
                    reason: reason.clone(),
                    problems,
                    outside,
                },
            )?;
            if counts {
                notice_after_failures(ledger, &last, &reason)?;
            }
        }
    }
    Ok(())
}

/// Tests the working folder of a run against its base, then commits and merges it.
fn apply(ctx: &Ctx, ledger: &Ledger, started: &Started, result: Option<&Value>) -> Result<Outcome> {
    let result = result.context("the turn ended with no result")?;
    let output: Output = serde_json::from_value(result.clone())
        .context("the result does not fit agents/librarian.schema.json")?;
    let config = ctx.config()?;
    let dir = Path::new(&started.dir);
    let work = dir.join("wiki");
    let problems = lint::check_run(
        &dir.join("base"),
        &work,
        &output.moved,
        &Secrets::read(config)?,
    );
    if !problems.is_empty() {
        return Ok(Outcome::Refused(problems));
    }
    let wiki = ctx.paths.wiki_dir();
    let now = time::now_rfc3339();
    let inputs = started.entries.len() + started.notes.len();
    // An input that the last good run skipped too counts as filed, so that one input never
    // starts a run again and again.
    let skipped_before = skipped_by_last_run(ledger)?;
    let done = |id: &str| {
        output.filed.iter().any(|f| f == id)
            || (output.skipped.iter().any(|s| s.id == id) && skipped_before.iter().any(|s| s == id))
    };
    let summary = output
        .summary
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let message = format!(
        "librarian: filed {} of {inputs} input(s)\n\n{summary}\n\nRun: {}",
        output.filed.len(),
        started.turn
    );
    let log_line = format!(
        "- [{now}] {}: filed {} of {inputs} input(s). {summary}",
        started.turn,
        output.filed.len()
    );
    let commit = {
        let _lock = super::lock(&wiki)?;
        commit_hand_edits(&wiki, config)?;
        let commit = commit_run(&wiki, &started.base, &work, &log_line, &message)?;
        if let Err(problem) = merge(&wiki, &started.base, &commit) {
            return Ok(Outcome::Refused(vec![problem]));
        }
        commit
    };
    for entry in &started.entries {
        if done(&entry.turn) {
            ledger.set_entry_filed(&entry.turn, &entry.hash, &now)?;
        }
    }
    let inbox = ctx.paths.inbox_dir();
    for name in &started.notes {
        let note = inbox.join(name);
        if done(name) && note.is_file() {
            let filed = inbox.join("filed");
            ensure_dir(&filed)?;
            std::fs::rename(&note, filed.join(name))
                .with_context(|| format!("could not move the note {name} to inbox/filed/"))?;
        }
    }
    Ok(Outcome::Applied(Applied {
        turn: started.turn.clone(),
        last_turn: String::new(),
        commit,
        filed: output.filed,
        skipped: output
            .skipped
            .into_iter()
            .map(|s| format!("{}: {}", s.id, s.why))
            .collect(),
        summary,
    }))
}

/// Commits the files of `work` on top of `base` as the Librarian, with `log_line` added to
/// `log.md` and the file cut to [`MAX_LOG_BYTES`], in a private worktree of the wiki that is
/// removed after. Gives the new commit.
fn commit_run(
    wiki: &Path,
    base: &str,
    work: &Path,
    log_line: &str,
    message: &str,
) -> Result<String> {
    let parent = wiki.join(".git").join("vision-work");
    ensure_dir(&parent)?;
    let tree = parent.join(uuid::Uuid::new_v4().to_string());
    let tree_text = tree.display().to_string();
    git::run(
        wiki,
        &["worktree", "add", "--quiet", "--detach", &tree_text, base],
    )?;
    let made = (|| -> Result<String> {
        mirror(work, &tree)?;
        let log = tree.join("log.md");
        let mut text = read_optional(&log)?.unwrap_or_default();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(log_line);
        text.push('\n');
        atomic_write(&log, trim_log(&text, MAX_LOG_BYTES).as_bytes())?;
        git::run(&tree, &["add", "--all"])?;
        git::run_as(
            &tree,
            &["commit", "--quiet", "--no-verify", "-m", message],
            AUTHOR,
        )?;
        git::run(&tree, &["rev-parse", "HEAD"])
    })();
    if git::run(wiki, &["worktree", "remove", "--force", &tree_text]).is_err() {
        let _ = std::fs::remove_dir_all(&tree);
        let _ = git::run(wiki, &["worktree", "prune"]);
    }
    made
}

/// The text of `log.md` with at most `max` bytes: the oldest run lines go first. The head of the
/// file before the first run line stays, and so does the newest line.
fn trim_log(text: &str, max: usize) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let head = lines
        .iter()
        .take_while(|line| !line.starts_with("- "))
        .count();
    let mut size = text.len();
    let mut first = head;
    while size > max && first + 1 < lines.len() {
        size -= lines[first].len();
        first += 1;
    }
    let mut out = lines[..head].concat();
    out.push_str(&lines[first..].concat());
    out
}

/// Makes the files of `tree` the files of `work`: each file that `work` lacks goes away, and
/// each file of `work` is copied. The `.git` file of the worktree and the `.vision` folder of
/// the turn stay out.
fn mirror(work: &Path, tree: &Path) -> Result<()> {
    let wanted = files(work, work);
    for rel in files(tree, tree) {
        if !wanted.contains(&rel) {
            std::fs::remove_file(tree.join(&rel))
                .with_context(|| format!("could not remove {rel} from the worktree"))?;
        }
    }
    for rel in &wanted {
        let to = tree.join(rel);
        if let Some(parent) = to.parent() {
            ensure_dir(parent)?;
        }
        std::fs::copy(work.join(rel), &to)
            .with_context(|| format!("could not copy {rel} into the worktree"))?;
    }
    Ok(())
}

/// The files under `dir`, as paths from `root`, with no link and no file under a folder whose
/// name starts with `.` at the root, such as `.git` and `.vision`.
fn files(root: &Path, dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if dir == root && name.starts_with('.') {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => out.extend(files(root, &path)),
            Ok(kind) if kind.is_file() => out.push(super::rel(root, &path)),
            _ => {}
        }
    }
    out
}

/// Merges `commit` into `main` of the wiki: a fast forward when `main` is still at `base`,
/// else a merge with the edits that came meanwhile. A conflict stops the merge and gives the
/// problem.
fn merge(wiki: &Path, base: &str, commit: &str) -> Result<(), String> {
    let head = git::run(wiki, &["rev-parse", "HEAD"]).map_err(|e| format!("{e:#}"))?;
    let merged = if head == base {
        git::run(wiki, &["merge", "--ff-only", "--quiet", commit]).map(|_| ())
    } else {
        git::run_as(
            wiki,
            &[
                "merge",
                "--no-edit",
                "--quiet",
                "-m",
                "librarian: merge with the edits of the wiki",
                commit,
            ],
            AUTHOR,
        )
        .map(|_| ())
    };
    merged.map_err(|e| {
        let _ = git::run(wiki, &["merge", "--abort"]);
        format!("the changes of the run conflict with a newer edit of the wiki: {e:#}")
    })
}

/// The ids of the inputs that the last good run skipped.
fn skipped_by_last_run(ledger: &Ledger) -> Result<Vec<String>> {
    let Some(row) = ledger.latest_event(EVENT_APPLIED)? else {
        return Ok(Vec::new());
    };
    Ok(records::detail_of::<Applied>(&row)
        .map(|applied| {
            applied
                .skipped
                .iter()
                .filter_map(|s| s.split(": ").next())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default())
}

/// The cause outside the run of a failed turn: "a usage limit" or "a login problem", or
/// `None`. The next run can pass with no change of the wiki or of the prompts.
fn outside_cause(detail: Option<&str>) -> Option<String> {
    let class = crate::turn::codex::classify(detail?);
    matches!(class, "a usage limit" | "a login problem").then(|| class.to_string())
}

/// The failed runs in a row that count, newest first, up to one more than
/// [`FAILURES_FOR_NOTICE`]. A run that is still open, and a run that failed at a usage limit
/// or with a login problem, breaks no streak and adds none.
pub fn failure_streak(ledger: &Ledger) -> Result<usize> {
    let starts = ledger.events_of_kind(EVENT_STARTED, STREAK_RUNS)?;
    let mut streak = 0;
    for started in starts.iter().filter_map(records::detail_of::<Started>) {
        let failed = ledger.event_by_external_id(&records::id_of(EVENT_FAILED, &started.turn))?;
        if let Some(row) = failed {
            if records::detail_of::<Failed>(&row).is_none_or(|f| f.outside.is_none()) {
                streak += 1;
                if streak > FAILURES_FOR_NOTICE {
                    break;
                }
            }
        } else if ledger
            .event_by_external_id(&records::id_of(EVENT_APPLIED, &started.turn))?
            .is_some()
        {
            break;
        }
    }
    Ok(streak)
}

/// True while the last run failed less than `librarian.retry_minutes` minutes before `now`, and
/// no run passed after it. The tick starts no run then, but `vision wiki file` starts one.
fn retry_waits(ledger: &Ledger, config: &Config, now: OffsetDateTime) -> Result<bool> {
    let Some(failed) = ledger.latest_event(EVENT_FAILED)? else {
        return Ok(false);
    };
    if ledger
        .latest_event(EVENT_APPLIED)?
        .is_some_and(|applied| applied.id > failed.id)
    {
        return Ok(false);
    }
    let Ok(at) = time::parse_rfc3339(&failed.at) else {
        return Ok(false);
    };
    Ok(time::seconds_between(at, now) < i64::from(config.librarian.retry_minutes) * 60)
}

/// Adds a notice for the person when the last [`FAILURES_FOR_NOTICE`] runs failed and the run
/// before them did not, so that one streak of failures gives one notice.
fn notice_after_failures(ledger: &Ledger, turn: &str, reason: &str) -> Result<()> {
    if failure_streak(ledger)? != FAILURES_FOR_NOTICE {
        return Ok(());
    }
    let issues = [NoticeIssue {
        id: "LIBRARIAN".into(),
        severity: "high".into(),
        title: crate::journal::errors::cut(reason, 300),
    }];
    let note = format!(
        "The last {FAILURES_FOR_NOTICE} runs of the Librarian failed, so the wiki gets no new facts, and the tick starts no run. See `vision wiki lint` and log/vision.log, then start a run with `vision wiki file`."
    );
    ledger.add_notice(&NewNotice {
        ticket: LIBRARIAN,
        step: STEP,
        turn,
        gate: "wiki",
        doc: "wiki",
        issues: &issues,
        note: Some(&note),
        created: &time::now_rfc3339(),
    })?;
    Ok(())
}

/// The time of the last good run, or `None`.
pub fn last_applied(ledger: &Ledger) -> Result<Option<String>> {
    Ok(ledger.latest_event(EVENT_APPLIED)?.map(|row| row.at))
}

/// The hook of the tick: applies each run whose turn the collector collected, and starts a
/// Librarian turn when one is due. A refusal of the budget waits for a later tick, and a failed
/// run waits `librarian.retry_minutes`. With `librarian.auto` false, or after
/// [`FAILURES_FOR_NOTICE`] failed runs in a row, only the person starts a run.
pub fn tick(pass: &mut Pass) -> Result<()> {
    let ctx = pass.ctx;
    apply_pending(ctx, &pass.ledger)?;
    let config = ctx.config()?;
    if !config.librarian.auto
        || failure_streak(&pass.ledger)? >= FAILURES_FOR_NOTICE
        || retry_waits(&pass.ledger, config, pass.now)?
    {
        return Ok(());
    }
    let waiting = waiting(ctx, &pass.ledger)?;
    let Some(why) = due(config, &waiting, pass.now) else {
        return Ok(());
    };
    match start(ctx, &pass.ledger, &why, "tick", pass.now) {
        Ok(_) => Ok(()),
        Err(e) if e.downcast_ref::<Refusal>().is_some() => {
            ctx.log(&format!("librarian: the turn waits: {e:#}"));
            Ok(())
        }
        Err(e) => Err(e.context("could not start the Librarian")),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_due_for_a_full_batch_or_an_old_entry() {
        let config = Config::default();
        let now = time::parse_rfc3339("2026-12-01T12:00:00Z").unwrap();
        let row = |turn: &str, written: &str| JournalRow {
            turn: turn.into(),
            written: Some(written.into()),
            ..JournalRow::default()
        };
        let mut waiting = Waiting::default();
        assert_eq!(due(&config, &waiting, now), None);
        waiting.entries.push(row("T1", "2026-12-01T11:50:00Z"));
        assert_eq!(due(&config, &waiting, now), None);
        waiting.entries.push(row("T2", "2026-12-01T11:20:00Z"));
        assert!(due(&config, &waiting, now).is_some_and(|why| why.contains("waits 40 minutes")));
        let full = Waiting {
            entries: (0..20)
                .map(|n| row(&format!("T{n}"), "2026-12-01T11:59:00Z"))
                .collect(),
            notes: Vec::new(),
        };
        assert!(due(&config, &full, now).is_some_and(|why| why.starts_with("20 journal")));
    }

    /// Adds a run that started at `at` and that ended with `end`: `None` for an open run,
    /// `Some(None)` for a good run, `Some(Some(failed))` for a failed one.
    fn run(ledger: &Ledger, turn: &str, at: &str, end: Option<Option<Failed>>) {
        let event = |kind: &str, detail: Value| crate::ledger::Event {
            at: at.into(),
            ..crate::ledger::Event::now("tick", kind)
                .external_id(&records::id_of(kind, turn))
                .detail(detail)
        };
        let started = Started {
            turn: turn.into(),
            ..Started::default()
        };
        ledger
            .add_event(&event(EVENT_STARTED, json!(started)))
            .unwrap();
        match end {
            None => {}
            Some(None) => {
                ledger.add_event(&event(EVENT_APPLIED, json!({}))).unwrap();
            }
            Some(Some(failed)) => {
                ledger
                    .add_event(&event(EVENT_FAILED, json!(failed)))
                    .unwrap();
            }
        }
    }

    fn failed(outside: Option<&str>) -> Option<Option<Failed>> {
        Some(Some(Failed {
            reason: "the turn failed".into(),
            outside: outside.map(str::to_string),
            ..Failed::default()
        }))
    }

    #[test]
    fn a_usage_limit_or_a_login_problem_does_not_stop_the_tick() {
        assert_eq!(
            outside_cause(Some("the session ended with the error result `success`: Failed to authenticate. API Error: 401 OAuth access token has expired. Re-authenticate to continue.")),
            Some("a login problem".into())
        );
        assert_eq!(
            outside_cause(Some("the session ended with the error result `success`: You've hit your 5-hour limit · resets 6:30pm (Europe/Kiev)")),
            Some("a usage limit".into())
        );
        assert_eq!(
            outside_cause(Some("the result does not fit the schema")),
            None
        );
        assert_eq!(outside_cause(None), None);

        let ledger = Ledger::open_in_memory().unwrap();
        let at = "2026-12-03T15:00:00Z";
        run(&ledger, "T1", at, Some(None));
        run(&ledger, "T2", at, failed(None));
        run(&ledger, "T3", at, failed(Some("a login problem")));
        run(&ledger, "T4", at, failed(None));
        run(&ledger, "T5", at, failed(Some("a usage limit")));
        run(&ledger, "T6", at, None);
        assert_eq!(failure_streak(&ledger).unwrap(), 2);
        run(&ledger, "T7", at, failed(None));
        assert_eq!(failure_streak(&ledger).unwrap(), FAILURES_FOR_NOTICE);
        run(&ledger, "T8", at, Some(None));
        assert_eq!(failure_streak(&ledger).unwrap(), 0);
    }

    #[test]
    fn the_tick_waits_after_a_failed_run_until_a_run_passes() {
        let config = Config::default();
        let now = time::parse_rfc3339("2026-12-03T15:20:00Z").unwrap();
        let ledger = Ledger::open_in_memory().unwrap();
        assert!(!retry_waits(&ledger, &config, now).unwrap());
        run(&ledger, "T1", "2026-12-03T15:00:00Z", failed(None));
        assert!(retry_waits(&ledger, &config, now).unwrap());
        let later = time::parse_rfc3339("2026-12-03T15:30:00Z").unwrap();
        assert!(!retry_waits(&ledger, &config, later).unwrap());
        run(
            &ledger,
            "T2",
            "2026-12-03T15:10:00Z",
            failed(Some("a login problem")),
        );
        assert!(retry_waits(&ledger, &config, later).unwrap());
        run(&ledger, "T3", "2026-12-03T15:15:00Z", Some(None));
        assert!(!retry_waits(&ledger, &config, now).unwrap());
    }

    #[test]
    fn the_mirror_copies_the_pages_and_drops_the_missing_ones() {
        let work = tempfile::tempdir().unwrap();
        let tree = tempfile::tempdir().unwrap();
        for (root, path) in [
            (work.path(), "tools/a.md"),
            (work.path(), ".vision/turns/x/entries/e.md"),
            (tree.path(), "tools/a.md"),
            (tree.path(), "tools/old.md"),
            (tree.path(), ".git"),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("{}", path.display())).unwrap();
        }
        mirror(work.path(), tree.path()).unwrap();
        assert!(!tree.path().join("tools/old.md").exists());
        assert!(tree.path().join(".git").exists());
        assert!(!tree.path().join(".vision").exists());
        assert_eq!(
            std::fs::read_to_string(tree.path().join("tools/a.md")).unwrap(),
            work.path().join("tools/a.md").display().to_string()
        );
    }

    #[test]
    fn the_log_keeps_its_head_and_the_newest_lines_that_fit() {
        let head = "# Log of the Librarian\n\nOne line for each run, newest last.\n";
        let lines: Vec<String> = (0..10)
            .map(|n| format!("- [2026-12-1{n}T10:00:00Z] run {n}: filed 1 of 1 input(s).\n"))
            .collect();
        let text = format!("{head}{}", lines.concat());
        assert_eq!(trim_log(&text, text.len()), text);
        let max = head.len() + 3 * lines[0].len();
        assert_eq!(
            trim_log(&text, max),
            format!("{head}{}", lines[7..].concat())
        );
        assert_eq!(
            trim_log(&text, max - 1),
            format!("{head}{}", lines[8..].concat())
        );
        // The newest line stays even when it alone is over the limit.
        assert_eq!(trim_log(&text, 10), format!("{head}{}", lines[9]));
        assert_eq!(trim_log(head, 10), head);
    }
}
