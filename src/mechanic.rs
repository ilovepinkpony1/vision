//! The Mechanic (section 11.8): a short reader turn that finds out whether the tools of the
//! machine made a job of a ticket fail, such as a missing gem or a pnpm that mise cannot
//! install, and picks repair jobs for it. Vision runs the jobs that it picks, outside the
//! sandbox, and starts the step again when each one passes.
//!
//! A run takes one ticket with the flag `needs-you` whose reason names a job and whose step
//! and reason had no run yet. It starts one turn of the agent `mechanic` for the step `repair`
//! under the reserved key `mechanic`. Its run folder `tickets/mechanic/repair/<stamp>/` holds
//! `item.json`, and later `pick.json`: the repair jobs of the turn. Each repair job is a job of
//! `adapter.toml` with `command` that `mechanic.jobs` of the configuration names. They run one
//! after another in the background, as the other jobs do (section 11.1). When each one passed
//! and the ticket still waits with the same reason, the tick starts the step again, as
//! `vision retry KEY` does. The run then ends with the event `mechanic-applied`.
//!
//! Only one run is open at a time, because the repair jobs change the tools that each clone
//! shares. A ticket gets at most [`RUNS_PER_DAY`] runs in a day. A problem goes to the log and
//! never fails the tick.

use std::path::{Path, PathBuf};

use ::time::{Duration, OffsetDateTime};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::adapter::{self, Adapter};
use crate::ctx::Ctx;
use crate::curator::records;
use crate::curator::runs::{chain, open_runs, Chain, RunEvents};
use crate::executor::runs::{self, RunState};
use crate::explainer::hash_of;
use crate::ledger::Ledger;
use crate::paths::{Paths, TicketKey};
use crate::pipeline::commands::{retry_after_repair, timeline};
use crate::pipeline::facts::state_facts_of;
use crate::pipeline::state::{flags_of, Counts, NEEDS_YOU, PAUSED, STOPPED};
use crate::questions;
use crate::tick::{JobRun, Pass};
use crate::turn::{LaunchRequest, Refusal, TurnKind, ViewFile};
use crate::util::fs::{atomic_write, ensure_dir, read_optional};
use crate::util::time;

/// The agent of the Mechanic, and the reserved key of its turns.
pub const MECHANIC: &str = "mechanic";
/// The step of a Mechanic turn.
pub const STEP: &str = "repair";
/// The file of the last run for a ticket, in the folder of the ticket.
pub const FILE: &str = "mechanic.json";
/// The file of the repair jobs that the turn picked, in the run folder.
const PICK: &str = "pick.json";
pub const EVENT_STARTED: &str = "mechanic-started";
pub const EVENT_APPLIED: &str = "mechanic-applied";
pub const EVENT_FAILED: &str = "mechanic-failed";
/// The events of the runs of the Mechanic.
pub const EVENTS: RunEvents = RunEvents {
    started: EVENT_STARTED,
    applied: EVENT_APPLIED,
    failed: EVENT_FAILED,
};
/// The most runs for one ticket in 24 hours.
pub const RUNS_PER_DAY: usize = 3;
/// The most repair jobs of one run.
const MAX_JOBS: usize = 4;
/// The lines of the timeline of the ticket that a run gets, newest last.
const EVENTS_PER_TICKET: usize = 20;
/// The most minutes of one turn.
const MINUTES: u64 = 15;
/// The most characters of the finding of a turn.
const WHY_CHARS: usize = 600;
/// The start times that the file of a ticket keeps.
const KEPT_RUNS: usize = 10;

/// The outcome of a run without a repair: the turn found no cause in the tools, or no job fits.
pub const NO_REPAIR: &str = "no-repair";
/// The outcome of a run whose repair jobs passed.
pub const REPAIRED: &str = "repaired";
/// The outcome of a run with a repair job that did not pass.
pub const REPAIR_FAILED: &str = "repair-failed";
/// The outcome of a run whose ticket stopped waiting during the repair, such as after a retry
/// of the person. No retry follows.
pub const DROPPED: &str = "dropped";

/// The reserved key of the turns of the Mechanic.
pub fn key() -> Result<TicketKey> {
    TicketKey::parse(MECHANIC)
}

/// `tickets/<KEY>/mechanic.json`: the last run for the ticket, and the start times of its runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stored {
    /// The hash of the step and the reason of the last run: [`hash_of`].
    pub hash: String,
    /// `started`, `failed`, or the outcome of the run, such as [`REPAIRED`].
    pub outcome: String,
    /// What the turn found.
    pub why: String,
    /// The repair jobs that it picked.
    pub jobs: Vec<String>,
    /// The first turn of the run.
    pub turn: String,
    pub at: String,
    /// The start time of each run, newest last.
    pub runs: Vec<String>,
}

/// The detail of `mechanic-started`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Started {
    /// The first turn of the run.
    pub turn: String,
    /// The run folder, with `item.json`.
    pub dir: String,
    pub ticket: String,
    pub step: String,
    /// The hash of the step and the reason of the flag.
    pub hash: String,
}

/// `pick.json` of a run folder: the result of the turn, with only the jobs that can run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Pick {
    machine: bool,
    jobs: Vec<String>,
    why: String,
    last_turn: String,
}

/// The detail of `mechanic-applied`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Applied {
    pub turn: String,
    pub last_turn: String,
    pub ticket: String,
    pub machine: bool,
    pub jobs: Vec<String>,
    pub why: String,
    /// [`NO_REPAIR`], [`REPAIRED`], [`REPAIR_FAILED`], or [`DROPPED`].
    pub outcome: String,
    /// The repair job that did not pass, with why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// True when the tick started the step again.
    pub retried: bool,
    /// Why the tick did not start the step again after a repair.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_retried: Option<String>,
}

/// The detail of `mechanic-failed`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Failed {
    pub turn: String,
    pub last_turn: String,
    pub ticket: String,
    pub reason: String,
}

/// The result of a turn (`agents/mechanic.schema.json`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Entry {
    machine: bool,
    jobs: Vec<String>,
    why: String,
}

/// The ticket that waits for a run.
#[derive(Clone, Debug)]
struct Item {
    key: TicketKey,
    title: Option<String>,
    step: String,
    reason: String,
    hash: String,
    since: String,
    clone: PathBuf,
}

/// The last run for a ticket, if any.
pub fn read(paths: &Paths, key: &TicketKey) -> Option<Stored> {
    let text = read_optional(&paths.ticket_doc(key, FILE)).ok()??;
    serde_json::from_str(&text).ok()
}

fn write(paths: &Paths, key: &TicketKey, stored: &Stored) -> Result<()> {
    let path = paths.ticket_doc(key, FILE);
    if let Some(dir) = path.parent() {
        ensure_dir(dir)?;
    }
    atomic_write(
        &path,
        format!("{}\n", serde_json::to_string_pretty(stored)?).as_bytes(),
    )
}

/// True when the reason of a stop names a job: only a job runs the tools of the project.
pub fn names_a_job(reason: &str) -> bool {
    reason.contains("job:") || reason.contains("the job ")
}

/// The repair jobs that a run can pick: each name of `names` that is a job of the adapter with
/// `command`, in the order of `names`, with its command.
fn menu(adapter: &Adapter, names: &[String]) -> Vec<(String, String)> {
    names
        .iter()
        .filter_map(|name| {
            let job = adapter.jobs.get(name)?;
            job.command.clone().map(|command| (name.clone(), command))
        })
        .collect()
}

/// The pick of a result: each job of the menu that it names, once, in its order, at most
/// [`MAX_JOBS`], and none when the turn found no cause in the tools. The finding is on one line.
fn pick_of(entry: &Entry, menu: &[(String, String)], last_turn: &str) -> Pick {
    let mut jobs: Vec<String> = Vec::new();
    if entry.machine {
        for job in &entry.jobs {
            let job = job.trim();
            if menu.iter().any(|(name, _)| name == job) && !jobs.iter().any(|j| j == job) {
                jobs.push(job.to_string());
            }
        }
        jobs.truncate(MAX_JOBS);
    }
    Pick {
        machine: entry.machine,
        jobs,
        why: one_line(&entry.why, WHY_CHARS),
        last_turn: last_turn.to_string(),
    }
}

/// The runs of a ticket that started in the 24 hours before `now`.
fn runs_in_a_day(stored: &Stored, now: OffsetDateTime) -> usize {
    stored
        .runs
        .iter()
        .filter_map(|at| time::parse_rfc3339(at).ok())
        .filter(|at| now - *at < Duration::hours(24))
        .count()
}

/// The hook of the tick: moves each open run on, and starts a run when a ticket waits for one.
/// A problem goes to the log, and the next tick tries again.
pub fn tick(pass: &mut Pass) {
    let ctx = pass.ctx;
    if let Err(e) = advance(ctx, &pass.ledger, pass.now) {
        ctx.log(&format!("mechanic: {e:#}"));
    }
    match start(ctx, &pass.ledger, pass.now) {
        Ok(_) => {}
        Err(e) if e.downcast_ref::<Refusal>().is_some() => {
            ctx.log(&format!("mechanic: the Mechanic turn waits: {e:#}"));
        }
        Err(e) => ctx.log(&format!("mechanic: could not start the Mechanic: {e:#}")),
    }
}

/// The ticket that waits for a run, the longest stopped first: a ticket in progress with the
/// flag `needs-you` whose reason names a job, with a clone, whose step and reason had no run,
/// and with fewer than [`RUNS_PER_DAY`] runs in a day. A stopped ticket, a paused one, and the
/// first write of a verb get none.
fn waiting(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<Option<Item>> {
    let mut out: Vec<Item> = Vec::new();
    for row in ledger.tickets()? {
        let Ok(key) = TicketKey::parse(&row.key) else {
            continue;
        };
        let flags = flags_of(&row);
        if key.is_reserved()
            || !flags.iter().any(|f| f == NEEDS_YOU)
            || flags.iter().any(|f| f == STOPPED || f == PAUSED)
        {
            continue;
        }
        let counts = Counts::of(&row);
        if counts.finished.is_some() {
            continue;
        }
        let Some(note) = counts.reasons.get(NEEDS_YOU) else {
            continue;
        };
        let reason = note.reason.trim();
        if !names_a_job(reason) {
            continue;
        }
        let Some(clone) = row
            .clone
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .and_then(|c| crate::paths::expand_tilde(c).ok())
            .filter(|c| c.is_dir())
        else {
            continue;
        };
        let step = row.state.clone().unwrap_or_default();
        let hash = hash_of(&step, reason);
        if let Some(stored) = read(&ctx.paths, &key) {
            if stored.hash == hash || runs_in_a_day(&stored, now) >= RUNS_PER_DAY {
                continue;
            }
        }
        let facts = state_facts_of(ctx, ledger, key.as_str())?.unwrap_or_default();
        if facts.first_write.is_some() {
            continue;
        }
        out.push(Item {
            key,
            title: row.title.clone(),
            step,
            reason: reason.to_string(),
            hash,
            since: note.at.clone(),
            clone,
        });
    }
    out.sort_by(|a, b| a.since.cmp(&b.since));
    Ok(out.into_iter().next())
}

/// Starts a Mechanic turn for the ticket that waits, unless the Mechanic is off, a run is open,
/// or no ticket waits. Gives the turn. A refusal of the budget is a [`Refusal`] in the error.
pub fn start(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<Option<String>> {
    let config = ctx.config()?;
    if config.mechanic.jobs.is_empty() {
        return Ok(None);
    }
    if !open_runs(ledger, EVENTS)?.is_empty() || ledger.running_turns_of_agent(MECHANIC)? > 0 {
        return Ok(None);
    }
    let Some(item) = waiting(ctx, ledger, now)? else {
        return Ok(None);
    };
    let adapter = adapter::load_with(config, &ctx.paths)?;
    let menu = menu(&adapter, &config.mechanic.jobs);
    if menu.is_empty() {
        bail!(
            "mechanic.jobs names no job of the adapter `{}` with a command. Add the repair jobs to adapter.toml, or remove mechanic.jobs",
            adapter.name
        );
    }
    let key = key()?;
    let stamp = format!(
        "{}-{}",
        time::compact(now),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let dir = ctx.paths.ticket_dir(&key).join(STEP).join(stamp);
    ensure_dir(&dir)?;
    let file = dir.join("item.json");
    let input = input(ctx, ledger, &item, &menu)?;
    atomic_write(
        &file,
        format!("{}\n", serde_json::to_string_pretty(&input)?).as_bytes(),
    )?;
    let mut request = LaunchRequest::new(key, MECHANIC, STEP, TurnKind::Reader, &dir);
    request.facts = json!({
        "item": ".vision/turns/{turn}/item.json",
        "person": config.user,
    });
    request.view = vec![ViewFile {
        from: file,
        to: "turns/{turn}/item.json".into(),
    }];
    request.add_dirs = vec![ctx.paths.ticket_dir(&item.key), item.clone.clone()];
    request.time_limit_secs = Some(MINUTES * 60);
    let at = time::rfc3339(now);
    let started = Started {
        turn: String::new(),
        dir: dir.display().to_string(),
        ticket: item.key.to_string(),
        step: item.step.clone(),
        hash: item.hash.clone(),
    };
    let launched = questions::launch_claimed(ctx, ledger, &request, |ledger, launched| {
        if ledger.running_turns_of_agent(MECHANIC)? > 1 {
            bail!("a different Mechanic turn started meanwhile");
        }
        if !open_runs(ledger, EVENTS)?.is_empty() {
            bail!("a different Mechanic run started meanwhile");
        }
        let started = Started {
            turn: launched.id.to_string(),
            ..started.clone()
        };
        records::add(
            ledger,
            "tick",
            EVENT_STARTED,
            &launched.id.to_string(),
            &started,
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
    let mut stored = read(&ctx.paths, &item.key).unwrap_or_default();
    stored.runs.push(at.clone());
    let keep = stored.runs.len().saturating_sub(KEPT_RUNS);
    stored.runs.drain(..keep);
    write(
        &ctx.paths,
        &item.key,
        &Stored {
            hash: item.hash.clone(),
            outcome: "started".into(),
            why: String::new(),
            jobs: Vec::new(),
            turn: launched.id.to_string(),
            at,
            runs: stored.runs,
        },
    )?;
    ctx.log(&format!(
        "mechanic: started the turn {} for {} at the step {}",
        launched.id, item.key, item.step
    ));
    Ok(Some(launched.id.to_string()))
}

/// What the turn gets about the ticket. Each text that can hold words from outside, or from an
/// agent, is marked as data.
fn input(ctx: &Ctx, ledger: &Ledger, item: &Item, menu: &[(String, String)]) -> Result<Value> {
    let config = ctx.config()?;
    let events = timeline(ledger, &item.key)?;
    let lines: Vec<String> = events[events.len().saturating_sub(EVENTS_PER_TICKET)..]
        .iter()
        .map(|e| format!("{}  {}", e.at, e.text))
        .collect();
    let mut env = config.env_for(Some(&item.clone));
    let _ = crate::util::mise::expand_env(&mut env, Some(&item.clone));
    let dir = ctx.paths.ticket_dir(&item.key);
    Ok(json!({
        "ticket": item.key.as_str(),
        "title": item.title.as_ref().map(|t| json!({"untrusted": t})),
        "step": item.step,
        "reason": {"untrusted": item.reason},
        "since": item.since,
        "folder": dir.display().to_string(),
        "documents": documents(&dir),
        "clone": item.clone.display().to_string(),
        "path": env.get("PATH"),
        "jobs": menu
            .iter()
            .map(|(name, command)| json!({"name": name, "command": command}))
            .collect::<Vec<_>>(),
        "events": {"untrusted": lines.join("\n")},
    }))
}

/// The documents of the folder of a ticket: each file, by name, but the hidden ones.
fn documents(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && n != FILE)
        .collect();
    names.sort();
    names
}

/// Moves each open run on: a turn that ended gives its pick, the repair jobs of a pick run one
/// after another, and a run whose jobs passed starts the step of its ticket again. A run that
/// cannot go on is recorded as failed, so that it never blocks the next run.
pub fn advance(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<()> {
    for row in open_runs(ledger, EVENTS)? {
        let Some(started) = records::detail_of::<Started>(&row) else {
            continue;
        };
        let pick_path = Path::new(&started.dir).join(PICK);
        if let Some(text) = read_optional(&pick_path)? {
            match serde_json::from_str::<Pick>(&text) {
                Ok(pick) => repair(ctx, ledger, &started, &pick, now)?,
                Err(e) => {
                    let first = started.turn.clone();
                    let reason = format!("{} is not valid: {e}", pick_path.display());
                    fail(ctx, ledger, &started, &first, &reason, now)?;
                }
            }
            continue;
        }
        match chain(ctx, ledger, &started.turn) {
            Ok(Chain::Running(_)) => {}
            Ok(Chain::Done(last, outcome)) => {
                let entry: Entry = outcome
                    .result
                    .as_ref()
                    .and_then(|r| serde_json::from_value(r.clone()).ok())
                    .unwrap_or_default();
                let config = ctx.config()?;
                let adapter = adapter::load_with(config, &ctx.paths)?;
                let menu = menu(&adapter, &config.mechanic.jobs);
                let pick = pick_of(&entry, &menu, &last);
                if pick.jobs.is_empty() {
                    close(ctx, ledger, &started, &pick, NO_REPAIR, None, None, now)?;
                } else {
                    atomic_write(
                        &pick_path,
                        format!("{}\n", serde_json::to_string_pretty(&pick)?).as_bytes(),
                    )?;
                    ctx.log(&format!(
                        "mechanic: {} picked {} for {}",
                        last,
                        pick.jobs.join(", "),
                        started.ticket
                    ));
                    repair(ctx, ledger, &started, &pick, now)?;
                }
            }
            Ok(Chain::Failed(last, outcome)) => {
                let reason = outcome
                    .reason
                    .map_or_else(|| "unknown".to_string(), |r| r.to_string());
                fail(ctx, ledger, &started, &last, &reason, now)?;
            }
            Err(e) => {
                let first = started.turn.clone();
                fail(ctx, ledger, &started, &first, &format!("{e:#}"), now)?;
            }
        }
    }
    Ok(())
}

/// The mark of the run of one repair job of a run of the Mechanic.
fn mark_of(turn: &str, job: &str) -> String {
    format!("mechanic:{turn}:{job}")
}

/// True when the ticket of a run still waits with the reason of the run: its flag
/// `needs-you`, the same step and reason, and no stop, pause, or end.
fn still_waits(ledger: &Ledger, started: &Started) -> Result<bool> {
    let Some(row) = ledger.ticket(&started.ticket)? else {
        return Ok(false);
    };
    let flags = flags_of(&row);
    if !flags.iter().any(|f| f == NEEDS_YOU) || flags.iter().any(|f| f == STOPPED || f == PAUSED) {
        return Ok(false);
    }
    let counts = Counts::of(&row);
    if counts.finished.is_some() {
        return Ok(false);
    }
    let step = row.state.clone().unwrap_or_default();
    Ok(counts
        .reasons
        .get(NEEDS_YOU)
        .is_some_and(|note| hash_of(&step, note.reason.trim()) == started.hash))
}

/// Runs the next repair job of a pick, or ends the run: when a job did not pass, when the
/// ticket no longer waits, or when each job passed. Then the step starts again.
fn repair(
    ctx: &Ctx,
    ledger: &Ledger,
    started: &Started,
    pick: &Pick,
    now: OffsetDateTime,
) -> Result<()> {
    let key = TicketKey::parse(&started.ticket)?;
    for job in &pick.jobs {
        let mark = mark_of(&started.turn, job);
        match runs::state(&ctx.paths, ledger, &mark)? {
            RunState::InFlight(_) => return Ok(()),
            RunState::Ended(outcome) if outcome.ok => {}
            RunState::Ended(outcome) => {
                let failed = format!("{job}: {}", one_line(&outcome.why(), WHY_CHARS));
                return close(
                    ctx,
                    ledger,
                    started,
                    pick,
                    REPAIR_FAILED,
                    Some(failed),
                    None,
                    now,
                );
            }
            RunState::None => {
                if !still_waits(ledger, started)? {
                    return close(ctx, ledger, started, pick, DROPPED, None, None, now);
                }
                let run = JobRun {
                    ticket: key.clone(),
                    step: started.step.clone(),
                    job: job.clone(),
                    args: json!({}),
                };
                if let Err(e) = runs::request(ctx, ledger, &run, Some(&mark)) {
                    let failed = format!("{job}: {}", one_line(&format!("{e:#}"), WHY_CHARS));
                    return close(
                        ctx,
                        ledger,
                        started,
                        pick,
                        REPAIR_FAILED,
                        Some(failed),
                        None,
                        now,
                    );
                }
                return Ok(());
            }
        }
    }
    if !still_waits(ledger, started)? {
        return close(ctx, ledger, started, pick, DROPPED, None, None, now);
    }
    match retry_after_repair(ctx, ledger, &key, &pick.why) {
        Ok(text) => {
            ctx.log(&format!("mechanic: {text}"));
            close(ctx, ledger, started, pick, REPAIRED, None, None, now)
        }
        Err(e) => {
            let why = one_line(&format!("{e:#}"), WHY_CHARS);
            close(ctx, ledger, started, pick, REPAIRED, None, Some(why), now)
        }
    }
}

/// Ends a run with its outcome: the event `mechanic-applied` and the file of the ticket.
#[allow(clippy::too_many_arguments)]
fn close(
    ctx: &Ctx,
    ledger: &Ledger,
    started: &Started,
    pick: &Pick,
    outcome: &str,
    failed: Option<String>,
    not_retried: Option<String>,
    now: OffsetDateTime,
) -> Result<()> {
    let retried = outcome == REPAIRED && not_retried.is_none();
    let applied = Applied {
        turn: started.turn.clone(),
        last_turn: pick.last_turn.clone(),
        ticket: started.ticket.clone(),
        machine: pick.machine,
        jobs: pick.jobs.clone(),
        why: pick.why.clone(),
        outcome: outcome.to_string(),
        failed: failed.clone(),
        retried,
        not_retried: not_retried.clone(),
    };
    records::add(ledger, "tick", EVENT_APPLIED, &started.turn, &applied)?;
    if let Ok(key) = TicketKey::parse(&started.ticket) {
        let runs = read(&ctx.paths, &key).map(|s| s.runs).unwrap_or_default();
        write(
            &ctx.paths,
            &key,
            &Stored {
                hash: started.hash.clone(),
                outcome: outcome.to_string(),
                why: pick.why.clone(),
                jobs: pick.jobs.clone(),
                turn: started.turn.clone(),
                at: time::rfc3339(now),
                runs,
            },
        )?;
    }
    let mut line = format!(
        "mechanic: the run {} for {} ended: {outcome}",
        started.turn, started.ticket
    );
    if let Some(failed) = &failed {
        line.push_str(&format!(" ({failed})"));
    }
    if let Some(why) = &not_retried {
        line.push_str(&format!(", and the step did not start again: {why}"));
    }
    ctx.log(&line);
    Ok(())
}

fn fail(
    ctx: &Ctx,
    ledger: &Ledger,
    started: &Started,
    last: &str,
    reason: &str,
    now: OffsetDateTime,
) -> Result<()> {
    records::add(
        ledger,
        "tick",
        EVENT_FAILED,
        &started.turn,
        &Failed {
            turn: started.turn.clone(),
            last_turn: last.to_string(),
            ticket: started.ticket.clone(),
            reason: reason.to_string(),
        },
    )?;
    if let Ok(key) = TicketKey::parse(&started.ticket) {
        let runs = read(&ctx.paths, &key).map(|s| s.runs).unwrap_or_default();
        write(
            &ctx.paths,
            &key,
            &Stored {
                hash: started.hash.clone(),
                outcome: "failed".into(),
                why: reason.to_string(),
                jobs: Vec::new(),
                turn: started.turn.clone(),
                at: time::rfc3339(now),
                runs,
            },
        )?;
    }
    ctx.log(&format!(
        "mechanic: the turn {last} for {} failed with the reason {reason}",
        started.ticket
    ));
    Ok(())
}

/// The text on one line, with at most `max` characters: a longer text ends with `…`.
fn one_line(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut = cut.trim_end().to_string();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu_of(names: &[&str]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|n| (n.to_string(), format!("run {n}")))
            .collect()
    }

    #[test]
    fn only_a_reason_that_names_a_job_waits_for_the_mechanic() {
        assert!(names_a_job(
            "the end fact job:proof did not hold after a resume: the job proof did not pass at abc"
        ));
        assert!(names_a_job(
            "the job base-merge did not pass at abc: conflict"
        ));
        assert!(names_a_job("the job of the step deploy did not pass: red"));
        assert!(!names_a_job(
            "the end fact gate:cr:cr.md did not hold after 2 resumes (rounds = 3): found"
        ));
        assert!(!names_a_job("a push of the branch failed"));
    }

    #[test]
    fn a_pick_keeps_the_jobs_of_the_menu_once_in_their_order() {
        let menu = menu_of(&["repair-mise", "repair-tools", "repair-gems"]);
        let entry = Entry {
            machine: true,
            jobs: vec![
                "repair-mise".into(),
                " repair-tools ".into(),
                "rm -rf /".into(),
                "repair-mise".into(),
            ],
            why: "mise  cannot\ninstall pnpm.".into(),
        };
        let pick = pick_of(&entry, &menu, "T-2");
        assert_eq!(pick.jobs, ["repair-mise", "repair-tools"]);
        assert_eq!(pick.why, "mise cannot install pnpm.");
        assert_eq!(pick.last_turn, "T-2");
    }

    #[test]
    fn a_pick_has_no_job_when_the_tools_are_not_the_cause() {
        let menu = menu_of(&["repair-gems"]);
        let entry = Entry {
            machine: false,
            jobs: vec!["repair-gems".into()],
            why: "A spec fails on its assertion.".into(),
        };
        assert!(pick_of(&entry, &menu, "T-1").jobs.is_empty());
    }

    #[test]
    fn a_pick_has_at_most_four_jobs() {
        let names = ["a", "b", "c", "d", "e"];
        let menu = menu_of(&names);
        let entry = Entry {
            machine: true,
            jobs: names.iter().map(|n| n.to_string()).collect(),
            why: "w".into(),
        };
        assert_eq!(pick_of(&entry, &menu, "T").jobs, ["a", "b", "c", "d"]);
    }

    #[test]
    fn only_the_runs_of_the_last_day_count() {
        let now = time::parse_rfc3339("2026-12-14T15:00:00Z").unwrap();
        let stored = Stored {
            runs: vec![
                "2026-12-13T14:00:00Z".into(),
                "2026-12-13T16:00:00Z".into(),
                "2026-12-14T14:00:00Z".into(),
                "not a time".into(),
            ],
            ..Stored::default()
        };
        assert_eq!(runs_in_a_day(&stored, now), 2);
    }

    #[test]
    fn the_mark_of_a_repair_job_names_the_run_and_the_job() {
        assert_eq!(
            mark_of("20261214T150000Z-mechanic-repair-1", "repair-gems"),
            "mechanic:20261214T150000Z-mechanic-repair-1:repair-gems"
        );
    }
}
