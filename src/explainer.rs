//! The Explainer (section 11.7): a short reader turn that says in plain words why a rule stopped
//! a ticket, what that means, and what the person can do.
//!
//! A run starts one turn of the agent `explainer` for the step `explain` under the reserved key
//! `explainer`, for each ticket with the flag `needs-you` whose reason has no explanation yet.
//! Its run folder `tickets/explainer/explain/<stamp>/` holds `items.json`: for each ticket the
//! step, the reason, what a retry does, the last lines of its timeline, and its folder, which the
//! session can read. When the turn ends, [`apply_pending`] writes each explanation to
//! `tickets/<KEY>/explain.json`, with the hash of the step and the reason that it explains. The
//! app shows it only while the flag has that step and that reason. A reason that got no valid
//! explanation in [`MAX_FAILURES`] runs gets no further run, and the app shows the rule alone.
//!
//! Only one run is open at a time. The same agent also writes the text of the page of a question,
//! in turns of a different step ([`crate::page`]), and those turns never hold back a run. A problem goes to the log and never fails the tick.

use std::path::Path;

use ::time::OffsetDateTime;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ctx::Ctx;
use crate::curator::records;
use crate::curator::runs::{chain, open_runs, Chain, RunEvents};
use crate::ledger::Ledger;
use crate::paths::{Paths, TicketKey};
use crate::pipeline::commands::timeline;
use crate::pipeline::facts::{state_facts_of, StateFacts};
use crate::pipeline::state::{flags_of, Counts, NEEDS_YOU, PAUSED, STOPPED};
use crate::questions;
use crate::tick::Pass;
use crate::turn::{LaunchRequest, Refusal, TurnKind, ViewFile};
use crate::util::fs::{atomic_write, ensure_dir, read_optional};
use crate::util::{ids, time};

/// The agent of the Explainer, and the reserved key of its turns.
pub const EXPLAINER: &str = "explainer";
/// The step of an Explainer turn.
pub const STEP: &str = "explain";
/// The file of the explanation in the folder of a ticket.
pub const FILE: &str = "explain.json";
pub const EVENT_STARTED: &str = "explainer-started";
pub const EVENT_APPLIED: &str = "explainer-applied";
pub const EVENT_FAILED: &str = "explainer-failed";
/// The events of the runs of the Explainer.
pub const EVENTS: RunEvents = RunEvents {
    started: EVENT_STARTED,
    applied: EVENT_APPLIED,
    failed: EVENT_FAILED,
};
/// The runs that gave no valid explanation for one reason of a ticket, after which no run takes
/// that reason again.
pub const MAX_FAILURES: u32 = 2;
/// The most tickets of one run.
const BATCH: usize = 6;
/// The lines of the timeline of a ticket that a run gets, newest last.
const EVENTS_PER_TICKET: usize = 20;
/// The most minutes of one turn.
const MINUTES: u64 = 10;
/// The most characters of each text of an explanation.
const HEADLINE_CHARS: usize = 100;
const WHAT_CHARS: usize = 500;
const OPTION_CHARS: usize = 200;
/// The most options of an explanation.
const OPTIONS: usize = 3;

/// The reserved key of the turns of the Explainer.
pub fn key() -> Result<TicketKey> {
    TicketKey::parse(EXPLAINER)
}

/// What the Explainer wrote about the reason why a rule stopped a ticket.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Explained {
    /// One short line: what stops the ticket.
    pub headline: String,
    /// Two or three short sentences: what happened, and why it matters.
    pub what: String,
    /// What the person can do, best first.
    pub options: Vec<String>,
}

/// `tickets/<KEY>/explain.json`: the explanation of one reason, or the runs that failed for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    /// The hash of the step and the reason: [`hash_of`].
    hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    explained: Option<Explained>,
    /// The runs that gave no valid explanation for this hash.
    failures: u32,
    /// The last turn of the run that wrote the file.
    turn: String,
    at: String,
}

/// The detail of `explainer-started`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Started {
    /// The first turn of the run.
    pub turn: String,
    /// The run folder, with `items.json`.
    pub dir: String,
    pub items: Vec<StartedItem>,
}

/// One ticket of a run, with the hash of the reason that the run explains.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartedItem {
    pub ticket: String,
    pub hash: String,
}

/// The detail of `explainer-applied`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Applied {
    pub turn: String,
    pub last_turn: String,
    pub explained: Vec<String>,
    /// The tickets that got no valid explanation.
    pub missing: Vec<String>,
}

/// The detail of `explainer-failed`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Failed {
    pub turn: String,
    pub last_turn: String,
    pub reason: String,
}

/// One entry of the result of a turn (`agents/explainer.schema.json`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Entry {
    item: String,
    headline: String,
    what: String,
    options: Vec<String>,
}

/// One ticket that waits for an explanation.
#[derive(Clone, Debug)]
struct Item {
    key: TicketKey,
    title: Option<String>,
    step: String,
    reason: String,
    hash: String,
    since: String,
    facts: StateFacts,
}

/// The hash of the step and the reason of a flag: an explanation holds only for both.
pub fn hash_of(step: &str, reason: &str) -> String {
    ids::sha256_hex(format!("{step}\n{}", reason.trim()).as_bytes())[..16].to_string()
}

/// The explanation of the reason why a rule stopped the ticket `key` at `step`, when the
/// Explainer wrote one for this step and this reason.
pub fn current(paths: &Paths, key: &TicketKey, step: &str, reason: &str) -> Option<Explained> {
    let stored = read(paths, key)?;
    if stored.hash != hash_of(step, reason) {
        return None;
    }
    stored.explained
}

fn read(paths: &Paths, key: &TicketKey) -> Option<Stored> {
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

/// The hook of the tick: applies the run whose turn ended, and starts a run when a stopped
/// ticket waits for an explanation. A problem goes to the log, and the next tick tries again.
pub fn tick(pass: &mut Pass) {
    let ctx = pass.ctx;
    if let Err(e) = apply_pending(ctx, &pass.ledger, pass.now) {
        ctx.log(&format!("explainer: {e:#}"));
    }
    match start(ctx, &pass.ledger, pass.now) {
        Ok(_) => {}
        Err(e) if e.downcast_ref::<Refusal>().is_some() => {
            ctx.log(&format!("explainer: the Explainer turn waits: {e:#}"));
        }
        Err(e) => ctx.log(&format!("explainer: could not start the Explainer: {e:#}")),
    }
}

/// The tickets that wait for an explanation, the longest stopped first: each ticket in progress
/// with the flag `needs-you` that a rule set, whose step and reason have no explanation and did
/// not fail [`MAX_FAILURES`] times. A stopped ticket, a paused one, the first write of a verb,
/// and a login stop need none: the person stopped the first two, the card of a first write shows
/// the write, and a login stop clears by itself.
fn waiting(ctx: &Ctx, ledger: &Ledger) -> Result<Vec<Item>> {
    let mut out = Vec::new();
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
        if reason.is_empty() {
            continue;
        }
        let step = row.state.clone().unwrap_or_default();
        let hash = hash_of(&step, reason);
        if read(&ctx.paths, &key).is_some_and(|s| {
            s.hash == hash && (s.explained.is_some() || s.failures >= MAX_FAILURES)
        }) {
            continue;
        }
        let facts = state_facts_of(ctx, ledger, key.as_str())?.unwrap_or_default();
        if facts.first_write.is_some() {
            continue;
        }
        // A login stop clears by itself when a Claude turn works again (section 11.10), and a
        // turn of the Explainer fails the same way while the login is out.
        if crate::login::stop_of(ctx, ledger, &row)?.is_some() {
            continue;
        }
        out.push(Item {
            key,
            title: row.title.clone(),
            step,
            reason: reason.to_string(),
            hash,
            since: note.at.clone(),
            facts,
        });
    }
    out.sort_by(|a, b| a.since.cmp(&b.since));
    out.truncate(BATCH);
    Ok(out)
}

/// Starts an Explainer turn for the tickets that wait for an explanation, unless a run is open
/// or none waits. Gives the turn. A refusal of the budget is a [`Refusal`] in the error.
pub fn start(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<Option<String>> {
    if !open_runs(ledger, EVENTS)?.is_empty() || ledger.running_turns_of_step(EXPLAINER, STEP)? > 0
    {
        return Ok(None);
    }
    let items = waiting(ctx, ledger)?;
    if items.is_empty() {
        return Ok(None);
    }
    let config = ctx.config()?;
    let key = key()?;
    let stamp = format!(
        "{}-{}",
        time::compact(now),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let dir = ctx.paths.ticket_dir(&key).join(STEP).join(stamp);
    ensure_dir(&dir)?;
    let inputs = items
        .iter()
        .map(|item| input(ctx, ledger, item))
        .collect::<Result<Vec<_>>>()?;
    let file = dir.join("items.json");
    atomic_write(
        &file,
        format!("{}\n", serde_json::to_string_pretty(&inputs)?).as_bytes(),
    )?;
    let mut request = LaunchRequest::new(key, EXPLAINER, STEP, TurnKind::Reader, &dir);
    request.facts = json!({
        "items": ".vision/turns/{turn}/items.json",
        "person": config.user,
    });
    request.view = vec![ViewFile {
        from: file,
        to: "turns/{turn}/items.json".into(),
    }];
    request.add_dirs = items
        .iter()
        .map(|item| ctx.paths.ticket_dir(&item.key))
        .collect();
    request.time_limit_secs = Some(MINUTES * 60);
    let started_items: Vec<StartedItem> = items
        .iter()
        .map(|item| StartedItem {
            ticket: item.key.to_string(),
            hash: item.hash.clone(),
        })
        .collect();
    let run_dir = dir.display().to_string();
    let launched = questions::launch_claimed(ctx, ledger, &request, |ledger, launched| {
        if ledger.running_turns_of_step(EXPLAINER, STEP)? > 1 {
            bail!("a different Explainer turn started meanwhile");
        }
        if !open_runs(ledger, EVENTS)?.is_empty() {
            bail!("a different Explainer run started meanwhile");
        }
        records::add(
            ledger,
            "tick",
            EVENT_STARTED,
            &launched.id.to_string(),
            &Started {
                turn: launched.id.to_string(),
                dir: run_dir.clone(),
                items: started_items.clone(),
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
    let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    ctx.log(&format!(
        "explainer: started the turn {} for {}",
        launched.id,
        keys.join(", ")
    ));
    Ok(Some(launched.id.to_string()))
}

/// What the turn gets about one ticket. Each text that can hold words from outside, or from an
/// agent, is marked as data.
fn input(ctx: &Ctx, ledger: &Ledger, item: &Item) -> Result<Value> {
    let friendly = crate::friendly::explain(&item.reason);
    let events = timeline(ledger, &item.key)?;
    let lines: Vec<String> = events[events.len().saturating_sub(EVENTS_PER_TICKET)..]
        .iter()
        .map(|e| format!("{}  {}", e.at, e.text))
        .collect();
    let dir = ctx.paths.ticket_dir(&item.key);
    let counts_kind = ledger
        .ticket(item.key.as_str())?
        .map(|row| Counts::of(&row).visit.unwrap_or_default().kind)
        .unwrap_or_default();
    Ok(json!({
        "item": item.key.as_str(),
        "title": item.title.as_ref().map(|t| json!({"untrusted": t})),
        "step": item.step,
        "kind": counts_kind,
        "agent": item.facts.agent,
        "since": item.since,
        "reason": {"untrusted": item.reason},
        "friendly": {"headline": friendly.headline, "action": friendly.action},
        "retry": retry_text(&item.step, &item.facts),
        "folder": dir.display().to_string(),
        "documents": documents(&dir),
        "events": {"untrusted": lines.join("\n")},
    }))
}

/// What a retry does at the step, in the words of the person.
fn retry_text(step: &str, facts: &StateFacts) -> String {
    if facts.act {
        format!(
            "Retry runs the writes of the step {step} again that are not done. No agent starts."
        )
    } else if facts.held {
        format!("The turn of the step {step} already gave a result that held. Retry runs the writes of the step again. No agent starts.")
    } else if let Some(to) = &facts.retry_to {
        format!("Retry moves the ticket from the step {step} to the step {to}.")
    } else if let Some(doc) = &facts.check {
        format!("Retry reads {doc} again. No agent starts, so the same stop comes back unless {doc} changed.")
    } else if let Some(agent) = &facts.agent {
        format!("Retry starts the step {step} again with a new turn of {agent}. Its message says why the step stopped.")
    } else {
        format!("Retry starts the step {step} again.")
    }
}

/// The documents of the folder of a ticket: each file, by name, but the hidden ones.
pub(crate) fn documents(dir: &Path) -> Vec<String> {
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

/// Applies each run whose turn ended: each valid explanation goes to the folder of its ticket,
/// and each ticket with none counts a failure. A run that cannot be read is recorded as failed,
/// so that it never blocks the next run.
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

fn apply(
    ctx: &Ctx,
    ledger: &Ledger,
    started: &Started,
    last: &str,
    result: Option<&Value>,
    now: OffsetDateTime,
) -> Result<()> {
    let entries: Vec<Entry> = result
        .and_then(|r| r.get("explanations"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let at = time::rfc3339(now);
    let mut applied = Applied {
        turn: started.turn.clone(),
        last_turn: last.to_string(),
        ..Applied::default()
    };
    for item in &started.items {
        let key = TicketKey::parse(&item.ticket)?;
        let found = entries
            .iter()
            .find(|e| e.item.trim() == item.ticket)
            .and_then(valid);
        match found {
            Some(explained) => {
                write(
                    &ctx.paths,
                    &key,
                    &Stored {
                        hash: item.hash.clone(),
                        explained: Some(explained),
                        failures: 0,
                        turn: last.to_string(),
                        at: at.clone(),
                    },
                )?;
                applied.explained.push(item.ticket.clone());
            }
            None => {
                count_failure(&ctx.paths, &key, &item.hash, last, &at)?;
                applied.missing.push(item.ticket.clone());
            }
        }
    }
    records::add(ledger, "tick", EVENT_APPLIED, &started.turn, &applied)?;
    ctx.log(&format!(
        "explainer: the turn {last} explained {}{}",
        if applied.explained.is_empty() {
            "no ticket".to_string()
        } else {
            applied.explained.join(", ")
        },
        if applied.missing.is_empty() {
            String::new()
        } else {
            format!(
                ", and gave no valid text for {}",
                applied.missing.join(", ")
            )
        }
    ));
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
    let at = time::rfc3339(now);
    for item in &started.items {
        if let Ok(key) = TicketKey::parse(&item.ticket) {
            count_failure(&ctx.paths, &key, &item.hash, last, &at)?;
        }
    }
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
        "explainer: the turn {last} failed with the reason {reason}"
    ));
    Ok(())
}

/// Counts one run with no valid explanation for the reason `hash` of a ticket.
fn count_failure(paths: &Paths, key: &TicketKey, hash: &str, turn: &str, at: &str) -> Result<()> {
    let failures = read(paths, key)
        .filter(|s| s.hash == hash)
        .map_or(0, |s| s.failures);
    write(
        paths,
        key,
        &Stored {
            hash: hash.to_string(),
            explained: None,
            failures: failures + 1,
            turn: turn.to_string(),
            at: at.to_string(),
        },
    )
}

/// The explanation of an entry, with each text on one line and in its length, or `None` when
/// its headline or its text is empty.
fn valid(entry: &Entry) -> Option<Explained> {
    let headline = one_line(&entry.headline, HEADLINE_CHARS);
    let what = one_line(&entry.what, WHAT_CHARS);
    if headline.is_empty() || what.is_empty() {
        return None;
    }
    let options = entry
        .options
        .iter()
        .map(|o| one_line(o, OPTION_CHARS))
        .filter(|o| !o.is_empty())
        .take(OPTIONS)
        .collect();
    Some(Explained {
        headline,
        what,
        options,
    })
}

/// The text on one line, with at most `max` characters: a longer text ends with `…`.
pub(crate) fn one_line(text: &str, max: usize) -> String {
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

    fn paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("vision"));
        (dir, paths)
    }

    fn entry(headline: &str, what: &str, options: &[&str]) -> Entry {
        Entry {
            item: "DEMO-12".into(),
            headline: headline.into(),
            what: what.into(),
            options: options.iter().map(|o| o.to_string()).collect(),
        }
    }

    #[test]
    fn an_explanation_holds_only_for_its_step_and_its_reason() {
        let (_dir, paths) = paths();
        let key = TicketKey::parse("DEMO-12").unwrap();
        let explained = Explained {
            headline: "CI still fails".into(),
            what: "Two fixes did not help.".into(),
            options: vec!["Retry (r)".into()],
        };
        write(
            &paths,
            &key,
            &Stored {
                hash: hash_of("fix-ci", "the job ci failed"),
                explained: Some(explained.clone()),
                ..Stored::default()
            },
        )
        .unwrap();
        assert_eq!(
            current(&paths, &key, "fix-ci", "  the job ci failed\n"),
            Some(explained)
        );
        assert_eq!(current(&paths, &key, "fix-ci", "the job lint failed"), None);
        assert_eq!(current(&paths, &key, "build", "the job ci failed"), None);
    }

    #[test]
    fn a_failure_counts_for_its_reason_and_starts_again_for_a_new_reason() {
        let (_dir, paths) = paths();
        let key = TicketKey::parse("DEMO-12").unwrap();
        let first = hash_of("build", "one");
        count_failure(&paths, &key, &first, "T1", "now").unwrap();
        count_failure(&paths, &key, &first, "T2", "now").unwrap();
        assert_eq!(read(&paths, &key).unwrap().failures, 2);
        let second = hash_of("build", "two");
        count_failure(&paths, &key, &second, "T3", "now").unwrap();
        let stored = read(&paths, &key).unwrap();
        assert_eq!((stored.hash, stored.failures), (second, 1));
        assert_eq!(current(&paths, &key, "build", "two"), None);
    }

    #[test]
    fn an_entry_is_valid_with_a_headline_and_a_text_on_one_line_each() {
        assert_eq!(valid(&entry("", "text", &[])), None);
        assert_eq!(valid(&entry("head", "  ", &[])), None);
        let long = "word ".repeat(200);
        let explained = valid(&entry(
            "CI fails\non void",
            &long,
            &["a", "", "b", "c", "d"],
        ))
        .unwrap();
        assert_eq!(explained.headline, "CI fails on void");
        assert_eq!(explained.what.chars().count(), WHAT_CHARS);
        assert!(explained.what.ends_with('…'));
        assert_eq!(explained.options, ["a", "b", "c"]);
    }

    #[test]
    fn a_retry_text_says_whether_an_agent_starts() {
        let check = StateFacts {
            check: Some("ci-fix.md".into()),
            ..StateFacts::default()
        };
        assert!(retry_text("fixed-void", &check).contains("unless ci-fix.md changed"));
        let moves = StateFacts {
            retry_to: Some("deployed-void".into()),
            ..check
        };
        assert_eq!(
            retry_text("fixed-void", &moves),
            "Retry moves the ticket from the step fixed-void to the step deployed-void."
        );
        let turn = StateFacts {
            agent: Some("builder".into()),
            ..StateFacts::default()
        };
        assert!(retry_text("build", &turn).contains("a new turn of builder"));
        let act = StateFacts {
            act: true,
            ..StateFacts::default()
        };
        assert!(retry_text("open-pr", &act).contains("No agent starts"));
    }
}
