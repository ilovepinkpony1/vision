//! The Vision tasks (section 11.9): what the Inspector proposes to change in Vision itself.
//!
//! A task is the file `tasks/<ID>/task.json` in the home of Vision, with the id `V-<n>`. It
//! holds what the Inspector found (the title, the finding, one example, the effect, and the
//! fix) and where the task is: `proposed` until the person decides, then `approved` or
//! `rejected`, `working` while the session of its fix is open, and `done` after it. The folder
//! of a task also keeps the brief of each session and the report of the fix.
//!
//! The `fingerprint` names the problem of a task. A new proposal with the fingerprint of a task
//! that is proposed, approved, in work, or rejected is dropped, so the person never decides the
//! same thing two times. A proposal with the fingerprint of a done task is kept, because its
//! fix did not hold, and it names that task in `again_of`.

use std::path::{Path, PathBuf};

use ::time::OffsetDateTime;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::explainer::one_line;
use crate::paths::Paths;
use crate::util::fs::{atomic_write, ensure_dir, read_optional};
use crate::util::time;

/// The file of a task in its folder.
pub const FILE: &str = "task.json";
/// The report of the fix in the folder of a task.
pub const REPORT: &str = "report.md";
/// The prefix of a task id.
const PREFIX: &str = "V-";
/// The days that a done or rejected task still shows in the lists.
pub const CLOSED_DAYS: i64 = 7;
/// The areas of a task. An unknown area becomes the first one.
pub const AREAS: [&str; 6] = ["code", "adapter", "config", "agents", "memory", "machine"];
/// The severities of a task, the highest first. An unknown one becomes `medium`.
pub const SEVERITIES: [&str; 3] = ["high", "medium", "low"];

const TITLE_CHARS: usize = 120;
const FINDING_CHARS: usize = 700;
const EXAMPLE_CHARS: usize = 500;
const EFFECT_CHARS: usize = 400;
const FIX_CHARS: usize = 700;
const EVIDENCE_CHARS: usize = 200;
const EVIDENCE: usize = 6;
const FINGERPRINT_CHARS: usize = 60;
const WHY_CHARS: usize = 500;
const REPORT_CHARS: usize = 4000;

/// Where a task is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The Inspector proposed it, and the person did not decide yet.
    #[default]
    Proposed,
    /// The person approved it, and no session of its fix is open yet.
    Approved,
    /// A session works on its fix.
    Working,
    /// Its fix is done.
    Done,
    /// The person rejected it.
    Rejected,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Proposed => "proposed",
            State::Approved => "approved",
            State::Working => "working",
            State::Done => "done",
            State::Rejected => "rejected",
        }
    }

    /// True while the task still asks for something: a decision, a session, or the end of one.
    pub fn open(self) -> bool {
        matches!(self, State::Proposed | State::Approved | State::Working)
    }

    /// The place of the state in a list: the work first, then what waits, then what ended.
    fn rank(self) -> u8 {
        match self {
            State::Working => 0,
            State::Approved => 1,
            State::Proposed => 2,
            State::Done => 3,
            State::Rejected => 4,
        }
    }
}

/// One Vision task.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    /// `V-<n>`.
    pub id: String,
    /// The stable name of the problem, in lower case with hyphens.
    pub fingerprint: String,
    pub title: String,
    /// What goes wrong, how often, and since when.
    pub finding: String,
    /// One real case, with the line that shows it.
    pub example: String,
    /// What the problem costs now.
    pub effect: String,
    /// What to change, and how Vision works after the change.
    pub fix: String,
    /// One of [`AREAS`].
    pub area: String,
    /// One of [`SEVERITIES`].
    pub severity: String,
    /// The paths and names that prove the finding.
    pub evidence: Vec<String>,
    pub state: State,
    /// When the Inspector proposed it, RFC 3339 UTC.
    pub created: String,
    /// The turn of the Inspector that proposed it.
    pub turn: String,
    /// The done task with the same fingerprint, when the fix of that task did not hold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub again_of: Option<String>,
    /// When the person approved or rejected it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided: Option<String>,
    /// Why the person rejected it, or opened it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The start of each session of its fix.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<String>,
    /// The brief of the last session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// When its fix ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    /// What the fix changed, in the words of the session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
}

impl Task {
    /// The number of the id: 7 for `V-7`.
    pub fn number(&self) -> u64 {
        number_of(&self.id).unwrap_or(0)
    }

    /// The place of the severity among [`SEVERITIES`].
    fn severity_rank(&self) -> usize {
        SEVERITIES
            .iter()
            .position(|s| *s == self.severity)
            .unwrap_or(1)
    }

    /// The time of the last change of the state.
    pub fn changed(&self) -> &str {
        self.ended
            .as_deref()
            .or(self.sessions.last().map(String::as_str))
            .or(self.decided.as_deref())
            .unwrap_or(&self.created)
    }

    /// The state in the words of the person.
    pub fn state_text(&self) -> &'static str {
        match self.state {
            State::Proposed => "waits for your decision",
            State::Approved => "approved, waits for its session",
            State::Working => "an agent works on it",
            State::Done => "done",
            State::Rejected => "rejected",
        }
    }
}

/// The folder of the tasks in the home of Vision.
pub fn dir(paths: &Paths) -> PathBuf {
    paths.tasks_dir()
}

/// The folder of one task.
pub fn task_dir(paths: &Paths, id: &str) -> PathBuf {
    dir(paths).join(id)
}

fn number_of(id: &str) -> Option<u64> {
    id.strip_prefix(PREFIX)?.parse().ok()
}

/// The id of a task as the person typed it: `V-7`, `v-7`, or `7`.
pub fn parse_id(text: &str) -> Result<String> {
    let text = text.trim();
    let digits = text
        .strip_prefix(PREFIX)
        .or_else(|| text.strip_prefix("v-"))
        .unwrap_or(text);
    match digits.parse::<u64>() {
        Ok(n) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            Ok(format!("{PREFIX}{n}"))
        }
        _ => bail!(
            "`{text}` is not the id of a Vision task. An id is V- and a number, such as V-7. Run `vision tasks` to see the tasks"
        ),
    }
}

/// Each task, by its number. A folder with no valid file is left out.
pub fn list(paths: &Paths) -> Vec<Task> {
    let mut tasks: Vec<Task> = std::fs::read_dir(dir(paths))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            number_of(&id)?;
            let text = read_optional(&entry.path().join(FILE)).ok()??;
            let task: Task = serde_json::from_str(&text).ok()?;
            (task.id == id).then_some(task)
        })
        .collect();
    tasks.sort_by_key(Task::number);
    tasks
}

/// The task with this id.
pub fn read(paths: &Paths, id: &str) -> Result<Task> {
    let id = parse_id(id)?;
    list(paths).into_iter().find(|t| t.id == id).ok_or_else(|| {
        anyhow!("no Vision task has the id {id}. Run `vision tasks --all` to see each task")
    })
}

/// Writes the file of a task.
pub fn write(paths: &Paths, task: &Task) -> Result<()> {
    let folder = task_dir(paths, &task.id);
    ensure_dir(&folder)?;
    atomic_write(
        &folder.join(FILE),
        format!("{}\n", serde_json::to_string_pretty(task)?).as_bytes(),
    )
}

/// The tasks in the order of the lists: the task in work, the approved ones, the proposed ones
/// with the highest severity first, and then the done and the rejected ones, newest first.
pub fn ordered(mut tasks: Vec<Task>) -> Vec<Task> {
    tasks.sort_by(|a, b| {
        a.state
            .rank()
            .cmp(&b.state.rank())
            .then_with(|| match a.state {
                State::Proposed => a
                    .severity_rank()
                    .cmp(&b.severity_rank())
                    .then(b.number().cmp(&a.number())),
                State::Done | State::Rejected => b.changed().cmp(a.changed()),
                _ => a.number().cmp(&b.number()),
            })
    });
    tasks
}

/// The tasks that the lists show: each open task, and each done or rejected task of the last
/// [`CLOSED_DAYS`] days, in the order of [`ordered`].
pub fn shown(tasks: Vec<Task>, now: OffsetDateTime) -> Vec<Task> {
    let since = time::rfc3339(now - ::time::Duration::days(CLOSED_DAYS));
    ordered(
        tasks
            .into_iter()
            .filter(|t| t.state.open() || t.changed() >= since.as_str())
            .collect(),
    )
}

/// The task whose session is open.
pub fn working(tasks: &[Task]) -> Option<&Task> {
    tasks.iter().find(|t| t.state == State::Working)
}

/// One task of the result of the Inspector, as the session gave it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Candidate {
    pub fingerprint: String,
    pub title: String,
    pub finding: String,
    pub example: String,
    pub effect: String,
    pub fix: String,
    pub area: String,
    pub severity: String,
    pub evidence: Vec<String>,
}

/// The stable form of a fingerprint: lower case, with one hyphen for each run of other
/// characters.
pub fn fingerprint_of(text: &str) -> String {
    let mut out = String::new();
    for c in text.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let cut: String = out.chars().take(FINGERPRINT_CHARS).collect();
    cut.trim_end_matches('-').to_string()
}

/// The candidate with each text on one line and in its length, or why it is not a task: a task
/// needs a title, a finding, an example, an effect, and a fix.
pub fn valid(candidate: &Candidate) -> Result<Candidate, String> {
    let text = |name: &str, value: &str, max: usize| -> Result<String, String> {
        let value = one_line(value, max);
        if value.is_empty() {
            return Err(format!("it has no {name}"));
        }
        Ok(value)
    };
    let title = text("title", &candidate.title, TITLE_CHARS)?;
    let fingerprint = match fingerprint_of(&candidate.fingerprint) {
        empty if empty.is_empty() => fingerprint_of(&title),
        given => given,
    };
    if fingerprint.is_empty() {
        return Err("it has no fingerprint".into());
    }
    let area = candidate.area.trim().to_ascii_lowercase();
    let severity = candidate.severity.trim().to_ascii_lowercase();
    Ok(Candidate {
        fingerprint,
        finding: text("finding", &candidate.finding, FINDING_CHARS)?,
        example: text("example", &candidate.example, EXAMPLE_CHARS)?,
        effect: text("effect", &candidate.effect, EFFECT_CHARS)?,
        fix: text("fix", &candidate.fix, FIX_CHARS)?,
        area: if AREAS.contains(&area.as_str()) {
            area
        } else {
            AREAS[0].to_string()
        },
        severity: if SEVERITIES.contains(&severity.as_str()) {
            severity
        } else {
            SEVERITIES[1].to_string()
        },
        evidence: candidate
            .evidence
            .iter()
            .map(|e| one_line(e, EVIDENCE_CHARS))
            .filter(|e| !e.is_empty())
            .take(EVIDENCE)
            .collect(),
        title,
    })
}

/// A candidate that became no task, with the reason.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dropped {
    pub title: String,
    pub why: String,
}

/// Makes a task of each candidate of the turn `turn`, at most `limit` of them, and writes each
/// one. A candidate that is not valid is dropped, and so is one whose fingerprint an earlier
/// task or an earlier candidate of the same run has, unless that task is done.
pub fn add(
    paths: &Paths,
    candidates: &[Candidate],
    turn: &str,
    now: OffsetDateTime,
    limit: usize,
) -> Result<(Vec<Task>, Vec<Dropped>)> {
    let mut tasks = list(paths);
    let mut next = tasks.iter().map(Task::number).max().unwrap_or(0) + 1;
    let (mut added, mut dropped) = (Vec::new(), Vec::new());
    for candidate in candidates {
        let mut drop = |why: String| {
            dropped.push(Dropped {
                title: one_line(&candidate.title, TITLE_CHARS),
                why,
            })
        };
        let draft = match valid(candidate) {
            Ok(draft) => draft,
            Err(why) => {
                drop(why);
                continue;
            }
        };
        let same: Vec<&Task> = tasks
            .iter()
            .filter(|t| t.fingerprint == draft.fingerprint)
            .collect();
        if let Some(task) = same.iter().find(|t| t.state != State::Done) {
            drop(format!(
                "the task {} is about the same problem, and it is {}",
                task.id,
                task.state.as_str()
            ));
            continue;
        }
        if added.len() >= limit {
            drop(format!("a run gives at most {limit} task(s)"));
            continue;
        }
        let task = Task {
            id: format!("{PREFIX}{next}"),
            fingerprint: draft.fingerprint,
            title: draft.title,
            finding: draft.finding,
            example: draft.example,
            effect: draft.effect,
            fix: draft.fix,
            area: draft.area,
            severity: draft.severity,
            evidence: draft.evidence,
            state: State::Proposed,
            created: time::rfc3339(now),
            turn: turn.to_string(),
            again_of: same.iter().map(|t| t.id.clone()).next_back(),
            ..Task::default()
        };
        write(paths, &task)?;
        next += 1;
        tasks.push(task.clone());
        added.push(task);
    }
    Ok((added, dropped))
}

/// The person approves a proposed task.
pub fn approve(paths: &Paths, id: &str, now: OffsetDateTime) -> Result<Task> {
    let mut task = read(paths, id)?;
    if task.state != State::Proposed {
        bail!(
            "the Vision task {} is {}, so there is nothing to approve. Only a proposed task takes an approval",
            task.id,
            task.state.as_str()
        );
    }
    task.state = State::Approved;
    task.decided = Some(time::rfc3339(now));
    task.why = None;
    write(paths, &task)?;
    Ok(task)
}

/// The person rejects a task that is not in work and not done, with the reason. The Inspector
/// reads the reason, and it never proposes the same problem again.
pub fn reject(paths: &Paths, id: &str, why: &str, now: OffsetDateTime) -> Result<Task> {
    let mut task = read(paths, id)?;
    if !matches!(task.state, State::Proposed | State::Approved) {
        bail!(
            "the Vision task {} is {}, so it cannot be rejected. Only a proposed or an approved task can",
            task.id,
            task.state.as_str()
        );
    }
    let why = one_line(why, WHY_CHARS);
    if why.is_empty() {
        bail!(
            "give the reason of the reject, such as `vision task reject {} \"the VPN is my job\"`. The Inspector reads it",
            task.id
        );
    }
    task.state = State::Rejected;
    task.decided = Some(time::rfc3339(now));
    task.why = Some(why);
    write(paths, &task)?;
    Ok(task)
}

/// A session of the fix of an approved task starts, or starts again for a task in work.
pub fn start(paths: &Paths, id: &str, brief: &Path, now: OffsetDateTime) -> Result<Task> {
    let mut task = read(paths, id)?;
    if !matches!(task.state, State::Approved | State::Working) {
        bail!(
            "the Vision task {} is {}, so no session opens for it. Approve it first with `vision task approve {}`",
            task.id,
            task.state.as_str(),
            task.id
        );
    }
    task.state = State::Working;
    task.sessions.push(time::rfc3339(now));
    task.brief = Some(brief.display().to_string());
    write(paths, &task)?;
    Ok(task)
}

/// The fix of a task is done. `report` says what changed, and it also goes to `report.md` in
/// the folder of the task.
pub fn done(paths: &Paths, id: &str, report: &str, now: OffsetDateTime) -> Result<Task> {
    let mut task = read(paths, id)?;
    if !matches!(task.state, State::Approved | State::Working) {
        bail!(
            "the Vision task {} is {}, so it cannot end as done. Only an approved task or a task in work can",
            task.id,
            task.state.as_str()
        );
    }
    let report = report.trim();
    if report.is_empty() {
        bail!(
            "give what the fix changed, such as `vision task done {} --report FILE` or `vision task done {} \"TEXT\"`",
            task.id,
            task.id
        );
    }
    let folder = task_dir(paths, &task.id);
    ensure_dir(&folder)?;
    atomic_write(&folder.join(REPORT), format!("{report}\n").as_bytes())
        .with_context(|| format!("could not write the report of {}", task.id))?;
    task.state = State::Done;
    task.ended = Some(time::rfc3339(now));
    task.report = Some(cut_text(report, REPORT_CHARS));
    write(paths, &task)?;
    Ok(task)
}

/// A task goes back to `approved`: its session ended with no fix, or its fix did not hold.
pub fn reopen(paths: &Paths, id: &str, why: &str, now: OffsetDateTime) -> Result<Task> {
    let mut task = read(paths, id)?;
    if !matches!(task.state, State::Working | State::Done | State::Rejected) {
        bail!(
            "the Vision task {} is {}, so there is nothing to open again",
            task.id,
            task.state.as_str()
        );
    }
    task.state = State::Approved;
    task.decided = Some(time::rfc3339(now));
    task.ended = None;
    let why = one_line(why, WHY_CHARS);
    task.why = (!why.is_empty()).then_some(why);
    write(paths, &task)?;
    Ok(task)
}

/// The text with at most `max` characters: a longer text ends with `…`.
fn cut_text(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::time::macros::datetime;

    const NOW: OffsetDateTime = datetime!(2026-11-20 10:00:00 UTC);

    fn paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("vision"));
        (dir, paths)
    }

    fn candidate(fingerprint: &str, title: &str) -> Candidate {
        Candidate {
            fingerprint: fingerprint.into(),
            title: title.into(),
            finding: "The job fails 5 times a day.".into(),
            example: "DEMO-12 at qa: the app does not answer".into(),
            effect: "Each stop waits for the person.".into(),
            fix: "Start the app again before the job.".into(),
            area: "adapter".into(),
            severity: "high".into(),
            evidence: vec!["tickets/DEMO-12/qa.md".into()],
        }
    }

    #[test]
    fn an_id_is_v_and_a_number_in_each_form_of_the_person() {
        for text in ["V-7", "v-7", "7", " V-7 "] {
            assert_eq!(parse_id(text).unwrap(), "V-7", "{text}");
        }
        for text in ["", "V-", "DEMO-12", "V-x", "-7", "V--7"] {
            assert!(parse_id(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_fingerprint_is_lower_case_with_hyphens() {
        assert_eq!(
            fingerprint_of(" Local QA: app_error stops the step! "),
            "local-qa-app-error-stops-the-step"
        );
        assert_eq!(fingerprint_of("---"), "");
        assert!(fingerprint_of(&"a".repeat(200)).len() <= FINGERPRINT_CHARS);
    }

    #[test]
    fn a_candidate_needs_each_text_and_gets_a_known_area_and_severity() {
        let mut c = candidate("", "Start the app\nagain");
        c.area = "Rust".into();
        c.severity = "urgent".into();
        c.evidence = vec!["a".into(), " ".into(), "b".into()];
        let task = valid(&c).unwrap();
        assert_eq!(task.title, "Start the app again");
        assert_eq!(task.fingerprint, "start-the-app-again");
        assert_eq!(
            (task.area.as_str(), task.severity.as_str()),
            ("code", "medium")
        );
        assert_eq!(task.evidence, ["a", "b"]);
        for (field, name) in [
            (0, "title"),
            (1, "finding"),
            (2, "example"),
            (3, "effect"),
            (4, "fix"),
        ] {
            let mut c = candidate("x", "Title");
            match field {
                0 => c.title = " ".into(),
                1 => c.finding.clear(),
                2 => c.example.clear(),
                3 => c.effect.clear(),
                _ => c.fix.clear(),
            }
            assert_eq!(valid(&c).unwrap_err(), format!("it has no {name}"));
        }
    }

    #[test]
    fn a_run_adds_new_tasks_and_drops_a_problem_that_a_task_covers() {
        let (_dir, paths) = paths();
        let (added, dropped) = add(
            &paths,
            &[
                candidate("app-error", "Start the app again"),
                candidate("app-error", "The same in other words"),
                candidate("no-title", " "),
                candidate("vpn", "Say that the VPN is off"),
                candidate("third", "One more"),
            ],
            "T1",
            NOW,
            2,
        )
        .unwrap();
        let ids: Vec<&str> = added.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["V-1", "V-2"]);
        assert_eq!(added[0].state, State::Proposed);
        assert_eq!(added[0].turn, "T1");
        let whys: Vec<&str> = dropped.iter().map(|d| d.why.as_str()).collect();
        assert_eq!(
            whys,
            [
                "the task V-1 is about the same problem, and it is proposed",
                "it has no title",
                "a run gives at most 2 task(s)"
            ]
        );
        assert_eq!(list(&paths), added);

        // A rejected task covers its problem for each later run.
        reject(&paths, "V-1", "not worth it", NOW).unwrap();
        let (added, dropped) =
            add(&paths, &[candidate("app-error", "Again")], "T2", NOW, 5).unwrap();
        assert!(added.is_empty());
        assert!(dropped[0].why.contains("V-1"), "{dropped:?}");

        // A done task whose problem came back gets a new task that names it.
        approve(&paths, "V-2", NOW).unwrap();
        done(&paths, "2", "Changed the text.", NOW).unwrap();
        let (added, _) = add(
            &paths,
            &[candidate("vpn", "The VPN stop is back")],
            "T3",
            NOW,
            5,
        )
        .unwrap();
        assert_eq!(added[0].id, "V-3");
        assert_eq!(added[0].again_of.as_deref(), Some("V-2"));
    }

    #[test]
    fn a_task_goes_from_proposed_to_done_and_each_step_tests_the_state() {
        let (_dir, paths) = paths();
        add(&paths, &[candidate("a", "First")], "T1", NOW, 5).unwrap();
        assert!(start(&paths, "V-1", Path::new("/b.md"), NOW).is_err());
        assert!(done(&paths, "V-1", "x", NOW).is_err());
        assert!(reopen(&paths, "V-1", "", NOW).is_err());
        assert!(reject(&paths, "V-1", " ", NOW)
            .unwrap_err()
            .to_string()
            .contains("give the reason"));

        let task = approve(&paths, "V-1", NOW).unwrap();
        assert_eq!(task.state, State::Approved);
        assert!(approve(&paths, "V-1", NOW).is_err());

        let task = start(&paths, "V-1", Path::new("/h/tasks/V-1/brief.md"), NOW).unwrap();
        assert_eq!(task.state, State::Working);
        assert_eq!(task.sessions.len(), 1);
        assert!(reject(&paths, "V-1", "late", NOW).is_err());
        // A second session of a task in work is the same task.
        let task = start(&paths, "V-1", Path::new("/h/tasks/V-1/brief-2.md"), NOW).unwrap();
        assert_eq!(task.sessions.len(), 2);

        assert!(done(&paths, "V-1", " ", NOW).is_err());
        let task = done(&paths, "V-1", "Changed bin/app-start.\n", NOW).unwrap();
        assert_eq!(task.state, State::Done);
        assert_eq!(task.report.as_deref(), Some("Changed bin/app-start."));
        assert_eq!(
            std::fs::read_to_string(task_dir(&paths, "V-1").join(REPORT)).unwrap(),
            "Changed bin/app-start.\n"
        );

        let task = reopen(&paths, "V-1", "the stop came back", NOW).unwrap();
        assert_eq!(task.state, State::Approved);
        assert_eq!(task.why.as_deref(), Some("the stop came back"));
        assert!(read(&paths, "V-9")
            .unwrap_err()
            .to_string()
            .contains("no Vision task has the id V-9"));
    }

    #[test]
    fn the_lists_show_the_work_first_and_a_closed_task_for_a_week() {
        let task = |n: u64, state: State, severity: &str, changed: &str| Task {
            id: format!("V-{n}"),
            state,
            severity: severity.into(),
            created: changed.into(),
            ..Task::default()
        };
        let tasks = vec![
            task(1, State::Rejected, "low", "2026-11-19T10:00:00Z"),
            task(2, State::Proposed, "low", "2026-11-01T10:00:00Z"),
            task(3, State::Proposed, "high", "2026-11-01T10:00:00Z"),
            task(4, State::Working, "low", "2026-11-01T10:00:00Z"),
            task(5, State::Done, "low", "2026-11-01T10:00:00Z"),
            task(6, State::Approved, "low", "2026-11-01T10:00:00Z"),
            task(7, State::Proposed, "high", "2026-11-01T10:00:00Z"),
        ];
        let ids: Vec<String> = shown(tasks.clone(), NOW)
            .into_iter()
            .map(|t| t.id)
            .collect();
        // V-5 ended more than a week ago, so it is gone.
        assert_eq!(ids, ["V-4", "V-6", "V-7", "V-3", "V-2", "V-1"]);
        assert_eq!(working(&tasks).map(|t| t.id.as_str()), Some("V-4"));
    }
}
