//! The Inspector (section 11.9): a reader turn that reviews how Vision itself worked, and
//! proposes tasks that change Vision. The person approves or rejects each task, and a session
//! in a tab of Herdr.app makes the change of an approved task ([`session`]).
//!
//! A run starts one turn of the agent `inspector` for the step `inspect` under the reserved
//! key `inspector`. Its run folder `tickets/inspector/inspect/<stamp>/` holds `digest.json`,
//! what the ledger and the log say about the last days ([`digest`]), and `tasks.json`, each
//! task of an earlier run. The session can read the log, the folders of the tickets, the wiki,
//! the memory, the adapter, and the source of Vision. When the turn ends, [`apply_pending`]
//! makes a task of each valid proposal ([`tasks`]).
//!
//! The tick starts a run when `inspector.every_hours` passed since the last run, and only
//! when the ledger got a stop or a failure since then, so a quiet Vision costs no turn. No run
//! starts by itself while [`OPEN_MAX`] proposals wait for the person. `vision inspect` starts
//! a run at any time. Only one run is open at a time. A problem goes to the log and never
//! fails the tick.

pub mod commands;
pub mod digest;
pub mod session;
pub mod tasks;

use std::path::PathBuf;

use ::time::OffsetDateTime;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ctx::Ctx;
use crate::curator::records;
use crate::curator::runs::{chain, open_runs, Chain, RunEvents};
use crate::ledger::Ledger;
use crate::paths::TicketKey;
use crate::questions;
use crate::tick::Pass;
use crate::turn::{LaunchRequest, Refusal, TurnKind, ViewFile};
use crate::util::fs::{atomic_write, ensure_dir};
use crate::util::time;
use tasks::{Candidate, Dropped, State, Task};

/// The agent of the Inspector, and the reserved key of its turns.
pub const INSPECTOR: &str = "inspector";
/// The step of an Inspector turn.
pub const STEP: &str = "inspect";
pub const EVENT_STARTED: &str = "inspector-started";
pub const EVENT_APPLIED: &str = "inspector-applied";
pub const EVENT_FAILED: &str = "inspector-failed";
/// The events of the runs of the Inspector.
pub const EVENTS: RunEvents = RunEvents {
    started: EVENT_STARTED,
    applied: EVENT_APPLIED,
    failed: EVENT_FAILED,
};
/// The event of each change of a task by the person or by the session of its fix. Its detail
/// names the task and what changed.
pub const EVENT_TASK: &str = "vision-task";
/// The most tasks of one run.
pub const PER_RUN: usize = 5;
/// The proposals that wait for the person at which no run starts by itself.
pub const OPEN_MAX: usize = 10;
/// The most minutes of one turn.
const MINUTES: u64 = 30;
/// The most characters of the summary of a run.
const SUMMARY_CHARS: usize = 600;

/// The reserved key of the turns of the Inspector.
pub fn key() -> Result<TicketKey> {
    TicketKey::parse(INSPECTOR)
}

/// The detail of `inspector-started`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Started {
    /// The first turn of the run.
    pub turn: String,
    /// The run folder, with `digest.json` and `tasks.json`.
    pub dir: String,
    /// Why the run started, such as `the person asked`.
    pub why: String,
}

/// The detail of `inspector-applied`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Applied {
    pub turn: String,
    pub last_turn: String,
    /// What the Inspector read, and the state of Vision, in its words.
    pub summary: String,
    /// The ids of the new tasks.
    pub added: Vec<String>,
    /// The proposals that became no task, each with the reason.
    pub dropped: Vec<Dropped>,
}

/// The detail of `inspector-failed`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Failed {
    pub turn: String,
    pub last_turn: String,
    pub reason: String,
}

/// The hook of the tick: applies the run whose turn ended, and starts a run when one is due.
/// A problem goes to the log, and a later tick tries again.
pub fn tick(pass: &mut Pass) {
    let ctx = pass.ctx;
    if let Err(e) = apply_pending(ctx, &pass.ledger, pass.now) {
        ctx.log(&format!("inspector: {e:#}"));
    }
    let why = match due(ctx, &pass.ledger, pass.now) {
        Ok(Some(why)) => why,
        Ok(None) => return,
        Err(e) => {
            ctx.log(&format!(
                "inspector: could not test whether a run is due: {e:#}"
            ));
            return;
        }
    };
    match start(ctx, &pass.ledger, &why, pass.now) {
        Ok(_) => {}
        Err(e) if e.downcast_ref::<Refusal>().is_some() => {
            ctx.log(&format!("inspector: the Inspector turn waits: {e:#}"));
        }
        Err(e) => ctx.log(&format!("inspector: could not start the Inspector: {e:#}")),
    }
}

/// Why a run is due now, or `None`. A run is due when `inspector.every_hours` is above 0 and
/// that time passed since the start of the last run. After the first run, the ledger must
/// also hold a stop or a failure that is newer than that start ([`digest::NEWS`]). No run is
/// due while one is open, or while [`OPEN_MAX`] proposals wait for the person.
pub fn due(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<Option<String>> {
    let hours = ctx.config()?.inspector.every_hours;
    if hours == 0 {
        return Ok(None);
    }
    if !open_runs(ledger, EVENTS)?.is_empty() || ledger.running_turns_of_agent(INSPECTOR)? > 0 {
        return Ok(None);
    }
    let last = ledger.latest_event(EVENT_STARTED)?;
    if let Some(last) = &last {
        let next = time::parse_rfc3339(&last.at)? + ::time::Duration::hours(i64::from(hours));
        if now < next || ledger.count_events_after(&digest::NEWS, &last.at)? == 0 {
            return Ok(None);
        }
    }
    let waiting = tasks::list(&ctx.paths)
        .iter()
        .filter(|t| t.state == State::Proposed)
        .count();
    if waiting >= OPEN_MAX {
        return Ok(None);
    }
    Ok(Some(match last {
        Some(_) => format!("{hours} hour(s) passed since the last run, and Vision has news"),
        None => "the first run".to_string(),
    }))
}

/// How a start ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// The turn of the new run.
    Started { turn: String },
    /// A run is open already, with this first turn.
    Busy { turn: String },
}

/// The folders that a turn of the Inspector can read, with the name of each one for the
/// facts: only the folders that exist.
fn places(ctx: &Ctx) -> Vec<(&'static str, PathBuf)> {
    let paths = &ctx.paths;
    let mut places = vec![
        ("log", paths.log_dir()),
        ("tickets", paths.tickets_dir()),
        ("wiki", paths.wiki_dir()),
        ("memory", paths.memory_dir()),
        ("adapters", paths.adapters_dir()),
        ("agents", paths.home().join("agents")),
        ("unblock", paths.home().join(crate::app::unblock::DIR)),
        ("tasks", paths.tasks_dir()),
    ];
    if let Some(source) = crate::app::unblock::source() {
        places.push(("source", source));
    }
    places.retain(|(_, dir)| dir.is_dir());
    places
}

/// Starts a run of the Inspector, unless one is open. A refusal of the budget is a
/// [`Refusal`] in the error.
pub fn start(ctx: &Ctx, ledger: &Ledger, why: &str, now: OffsetDateTime) -> Result<Start> {
    if let Some(open) = open_runs(ledger, EVENTS)?.first() {
        let turn = records::detail_of::<Started>(open)
            .map(|s| s.turn)
            .unwrap_or_default();
        return Ok(Start::Busy { turn });
    }
    if ledger.running_turns_of_agent(INSPECTOR)? > 0 {
        return Ok(Start::Busy {
            turn: String::new(),
        });
    }
    let key = key()?;
    let stamp = format!(
        "{}-{}",
        time::compact(now),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let dir = ctx.paths.ticket_dir(&key).join(STEP).join(stamp);
    ensure_dir(&dir)?;
    let last = ledger.latest_event(EVENT_STARTED)?.map(|e| e.at);
    let digest = digest::build(ctx, ledger, now, last.as_deref())?;
    let known: Vec<Value> = tasks::list(&ctx.paths).iter().map(known_task).collect();
    let files = [("digest.json", &digest), ("tasks.json", &json!(known))];
    let mut view = Vec::new();
    for (name, value) in files {
        let file = dir.join(name);
        atomic_write(
            &file,
            format!("{}\n", serde_json::to_string_pretty(value)?).as_bytes(),
        )?;
        view.push(ViewFile {
            from: file,
            to: format!("turns/{{turn}}/{name}"),
        });
    }
    let places = places(ctx);
    let mut request = LaunchRequest::new(key, INSPECTOR, STEP, TurnKind::Reader, &dir);
    request.facts = json!({
        "digest": ".vision/turns/{turn}/digest.json",
        "tasks": ".vision/turns/{turn}/tasks.json",
        "places": places
            .iter()
            .map(|(name, dir)| (name.to_string(), json!(dir.display().to_string())))
            .collect::<serde_json::Map<_, _>>(),
        "limit": PER_RUN,
    });
    request.view = view;
    request.add_dirs = places.into_iter().map(|(_, dir)| dir).collect();
    request.time_limit_secs = Some(MINUTES * 60);
    let run_dir = dir.display().to_string();
    let launched = questions::launch_claimed(ctx, ledger, &request, |ledger, launched| {
        if ledger.running_turns_of_agent(INSPECTOR)? > 1 {
            bail!("a different Inspector turn started meanwhile");
        }
        if !open_runs(ledger, EVENTS)?.is_empty() {
            bail!("a different Inspector run started meanwhile");
        }
        records::add(
            ledger,
            "tick",
            EVENT_STARTED,
            &launched.id.to_string(),
            &Started {
                turn: launched.id.to_string(),
                dir: run_dir.clone(),
                why: why.to_string(),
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
        "inspector: started the turn {} ({why})",
        launched.id
    ));
    Ok(Start::Started {
        turn: launched.id.to_string(),
    })
}

/// What a turn gets about a task of an earlier run.
fn known_task(task: &Task) -> Value {
    json!({
        "id": task.id,
        "fingerprint": task.fingerprint,
        "title": task.title,
        "state": task.state.as_str(),
        "area": task.area,
        "created": task.created,
        "ended": task.ended,
        "why": task.why,
    })
}

/// Applies each run whose turn ended: each valid proposal becomes a task. A run that cannot
/// be read is recorded as failed, so that it never blocks the next run.
pub fn apply_pending(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<()> {
    for row in open_runs(ledger, EVENTS)? {
        let Some(started) = records::detail_of::<Started>(&row) else {
            continue;
        };
        match chain(ctx, ledger, &started.turn) {
            Ok(Chain::Running(_)) => {}
            Ok(Chain::Done(last, outcome)) => {
                apply(ctx, ledger, &started, &last, outcome.result.as_ref(), now)?;
            }
            Ok(Chain::Failed(last, outcome)) => {
                let reason = outcome
                    .reason
                    .map_or_else(|| "unknown".to_string(), |r| r.to_string());
                fail(ctx, ledger, &started, &last, &reason)?;
            }
            Err(e) => {
                let first = started.turn.clone();
                fail(ctx, ledger, &started, &first, &format!("{e:#}"))?;
            }
        }
    }
    Ok(())
}

fn apply(
    ctx: &Ctx,
    ledger: &Ledger,
    started: &Started,
    last: &str,
    result: Option<&Value>,
    now: OffsetDateTime,
) -> Result<()> {
    let candidates: Vec<Candidate> = result
        .and_then(|r| r.get("tasks"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let summary = result
        .and_then(|r| r.get("summary"))
        .and_then(Value::as_str)
        .map(|s| crate::explainer::one_line(s, SUMMARY_CHARS))
        .unwrap_or_default();
    let (added, dropped) = tasks::add(&ctx.paths, &candidates, last, now, PER_RUN)?;
    let ids: Vec<String> = added.iter().map(|t| t.id.clone()).collect();
    records::add(
        ledger,
        "tick",
        EVENT_APPLIED,
        &started.turn,
        &Applied {
            turn: started.turn.clone(),
            last_turn: last.to_string(),
            summary,
            added: ids.clone(),
            dropped: dropped.clone(),
        },
    )?;
    ctx.log(&format!(
        "inspector: the turn {last} proposed {}{}",
        if ids.is_empty() {
            "no task".to_string()
        } else {
            ids.join(", ")
        },
        if dropped.is_empty() {
            String::new()
        } else {
            format!(", and {} proposal(s) became no task", dropped.len())
        }
    ));
    Ok(())
}

fn fail(ctx: &Ctx, ledger: &Ledger, started: &Started, last: &str, reason: &str) -> Result<()> {
    records::add(
        ledger,
        "tick",
        EVENT_FAILED,
        &started.turn,
        &Failed {
            turn: started.turn.clone(),
            last_turn: last.to_string(),
            reason: reason.to_string(),
        },
    )?;
    ctx.log(&format!(
        "inspector: the turn {last} failed with the reason {reason}"
    ));
    Ok(())
}

/// What the app shows of the Inspector: its state and its tasks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// `inspector.every_hours`: 0 when no run starts by itself.
    pub every_hours: u32,
    /// True while a run is open.
    pub runs: bool,
    /// The start of the last run, RFC 3339 UTC.
    pub last: Option<String>,
    /// The tasks that show: the open ones, and the ones that ended in the last days.
    pub tasks: Vec<Task>,
}

/// The state of the Inspector and its tasks, for the app.
pub fn status(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<Status> {
    Ok(Status {
        every_hours: ctx.config()?.inspector.every_hours,
        runs: !open_runs(ledger, EVENTS)?.is_empty(),
        last: ledger.latest_event(EVENT_STARTED)?.map(|e| e.at),
        tasks: tasks::shown(tasks::list(&ctx.paths), now),
    })
}
