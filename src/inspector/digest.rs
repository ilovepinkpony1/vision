//! The digest of the Inspector (section 11.9): what the ledger and the log say about the last
//! days of Vision, as one JSON value. A reader session cannot ask the ledger, so Vision reads
//! it and groups what it finds: the stops of tickets by the shape of their reason, the turns
//! and the jobs that failed, the runs of the helper agents, the retries, the waits for a
//! clone, the lines of the log that name a failure, and the cost of each step.
//!
//! Each text that can hold words from outside, from a log, or from an agent is marked as data
//! (`{"untrusted": ...}`). A group with `new: true` got an entry after the last run started.

use std::collections::BTreeMap;

use ::time::OffsetDateTime;
use anyhow::Result;
use serde_json::{json, Value};

use crate::app::needs::reason_shape;
use crate::ctx::Ctx;
use crate::curator::records;
use crate::ledger::{EventRow, Ledger};
use crate::paths::TicketKey;
use crate::pipeline::state::{flags_of, Counts, NEEDS_YOU, PAUSED, STOPPED};
use crate::util::fs::read_optional;
use crate::util::time;

/// The days of the window of a digest.
pub const DAYS: i64 = 7;
/// The kinds of events that are news for the Inspector: a run starts by itself only after one
/// of them came since the last run.
pub const NEWS: [&str; 8] = [
    "flag",
    "retry",
    "mechanic-applied",
    "mechanic-failed",
    "explainer-failed",
    "page-failed",
    "librarian-failed",
    "curator-failed",
];
/// The most events of the window that a digest reads.
const EVENTS: u32 = 20_000;
/// The most groups of each part.
const GROUPS: usize = 30;
/// The most tickets that a group names.
const TICKETS: usize = 8;
/// The most characters of an example.
const EXAMPLE_CHARS: usize = 600;
/// The words that mark a line of the log as a failure.
const LOG_WORDS: [&str; 5] = ["failed", "could not", "refused", "error", "timed out"];
/// The flag of a ticket that waits for a clone.
const WAITS_FOR_SLOT: &str = "waits-for-slot";
/// The helper agents, with the kinds of the events of a failed run and of a started run.
const HELPERS: [(&str, &str, &str); 5] = [
    ("explainer", "explainer-started", "explainer-failed"),
    ("explainer", "page-started", "page-failed"),
    ("mechanic", "mechanic-started", "mechanic-failed"),
    ("librarian", "librarian-started", "librarian-failed"),
    ("curator", "curator-started", "curator-failed"),
];

/// A text of outside as data, cut to its length.
fn untrusted(text: &str) -> Value {
    let text = text.trim();
    let cut: String = if text.chars().count() > EXAMPLE_CHARS {
        let mut cut: String = text.chars().take(EXAMPLE_CHARS - 1).collect();
        cut.push('…');
        cut
    } else {
        text.to_string()
    };
    json!({ "untrusted": cut })
}

/// One group of entries with the same shape.
#[derive(Clone, Debug, Default)]
struct Group {
    count: usize,
    tickets: Vec<String>,
    steps: Vec<String>,
    first: String,
    last: String,
    example: String,
    /// More values of the group, such as its agent or its job.
    more: BTreeMap<&'static str, Value>,
}

impl Group {
    fn add(&mut self, at: &str, ticket: Option<&str>, step: Option<&str>, example: &str) {
        self.count += 1;
        if self.first.is_empty() || at < self.first.as_str() {
            self.first = at.to_string();
        }
        if at >= self.last.as_str() {
            self.last = at.to_string();
            self.example = example.to_string();
        }
        for (list, value) in [(&mut self.tickets, ticket), (&mut self.steps, step)] {
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                if !list.iter().any(|v| v == value) && list.len() < TICKETS {
                    list.push(value.to_string());
                }
            }
        }
    }

    fn json(&self, last_run: Option<&str>) -> Value {
        let mut out = json!({
            "count": self.count,
            "tickets": self.tickets,
            "steps": self.steps,
            "first": self.first,
            "last": self.last,
            "new": last_run.is_none_or(|run| self.last.as_str() > run),
            "example": untrusted(&self.example),
        });
        for (key, value) in &self.more {
            out[*key] = value.clone();
        }
        out
    }
}

/// The groups as JSON, the biggest first, at most [`GROUPS`] of them.
fn groups_json(groups: BTreeMap<String, Group>, last_run: Option<&str>) -> Vec<Value> {
    let mut groups: Vec<Group> = groups.into_values().collect();
    groups.sort_by(|a, b| b.count.cmp(&a.count).then(b.last.cmp(&a.last)));
    groups
        .iter()
        .take(GROUPS)
        .map(|g| g.json(last_run))
        .collect()
}

fn text_of<'a>(detail: &'a Value, key: &str) -> &'a str {
    detail.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The digest of the [`DAYS`] days before `now`. `last_run` is the start of the last run of
/// the Inspector.
pub fn build(
    ctx: &Ctx,
    ledger: &Ledger,
    now: OffsetDateTime,
    last_run: Option<&str>,
) -> Result<Value> {
    let since = time::rfc3339(now - ::time::Duration::days(DAYS));
    let mut kinds = vec!["flag", "turn-ended", "job-run", "retry", "mechanic-applied"];
    for (_, started, failed) in HELPERS {
        kinds.extend([started, failed]);
    }
    let events = ledger.events_since(&kinds, &since, EVENTS)?;
    let of = |kind: &str| -> Vec<(&EventRow, Value)> {
        events
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| (e, records::detail_of::<Value>(e).unwrap_or(Value::Null)))
            .collect()
    };

    // The stops, and the waits for a clone.
    let mut stops: BTreeMap<String, Group> = BTreeMap::new();
    let (mut waits, mut waiting) = (0usize, Vec::<String>::new());
    for (event, detail) in of("flag") {
        let ticket = event.ticket.as_deref().unwrap_or("");
        match text_of(&detail, "flag") {
            NEEDS_YOU => {
                let reason = text_of(&detail, "reason");
                stops.entry(reason_shape(reason, ticket)).or_default().add(
                    &event.at,
                    Some(ticket),
                    Some(text_of(&detail, "step")),
                    reason,
                );
            }
            WAITS_FOR_SLOT => {
                waits += 1;
                if !waiting.iter().any(|t| t == ticket) {
                    waiting.push(ticket.to_string());
                }
            }
            _ => {}
        }
    }

    // The turns that failed, by agent, step, and shape of what they said.
    let mut failed_turns: BTreeMap<String, Group> = BTreeMap::new();
    for (event, detail) in of("turn-ended") {
        if text_of(&detail, "status") != "failed" {
            continue;
        }
        let id = text_of(&detail, "turn");
        let row = ledger.turn(id)?;
        let agent = row
            .as_ref()
            .and_then(|r| r.agent.clone())
            .unwrap_or_default();
        let step = row
            .as_ref()
            .and_then(|r| r.step.clone())
            .unwrap_or_default();
        let ticket = event.ticket.as_deref().unwrap_or("");
        let reason = text_of(&detail, "reason");
        let said = text_of(&detail, "detail");
        let example = if said.is_empty() {
            format!("{id}: {reason}")
        } else {
            format!("{id}: {reason}: {said}")
        };
        let shape = format!("{agent}\n{step}\n{reason}\n{}", reason_shape(said, ticket));
        let group = failed_turns.entry(shape).or_default();
        group.add(&event.at, Some(ticket), Some(&step), &example);
        group.more.insert("agent", json!(agent));
        group.more.insert("reason", json!(reason));
    }

    // The jobs that did not pass, by name, with the runs of each job.
    let mut jobs: BTreeMap<String, Group> = BTreeMap::new();
    let mut runs: BTreeMap<String, usize> = BTreeMap::new();
    for (event, detail) in of("job-run") {
        let job = text_of(&detail, "job").to_string();
        *runs.entry(job.clone()).or_default() += 1;
        if detail.get("ok").and_then(Value::as_bool) != Some(false) {
            continue;
        }
        let failure = match text_of(&detail, "failure") {
            "" => text_of(&detail, "detail"),
            failure => failure,
        };
        jobs.entry(job.clone())
            .or_default()
            .add(&event.at, event.ticket.as_deref(), None, failure);
    }
    for (job, group) in &mut jobs {
        group.more.insert("job", json!(job));
        group
            .more
            .insert("runs", json!(runs.get(job).copied().unwrap_or(0)));
    }

    // The helper agents: the runs that started and failed, and what the Mechanic found.
    let mut helpers = serde_json::Map::new();
    for (name, started, failed) in HELPERS {
        let failures = of(failed);
        let last = failures.last().map(|(event, detail)| {
            json!({"at": event.at, "reason": untrusted(text_of(detail, "reason"))})
        });
        helpers.insert(
            name.to_string(),
            json!({
                "runs": of(started).len(),
                "failed": failures.len(),
                "last_failure": last,
            }),
        );
    }
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let mut findings = Vec::new();
    for (event, detail) in of("mechanic-applied") {
        *outcomes
            .entry(text_of(&detail, "outcome").to_string())
            .or_default() += 1;
        findings.push(json!({
            "at": event.at,
            "ticket": text_of(&detail, "ticket"),
            "outcome": text_of(&detail, "outcome"),
            "why": untrusted(text_of(&detail, "why")),
        }));
    }
    let keep = findings.len().saturating_sub(8);
    helpers.insert(
        "mechanic_found".into(),
        json!({"outcomes": outcomes, "last": findings.split_off(keep)}),
    );

    // The retries: a step of a ticket that started again two times or more.
    let mut again: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
    let mut total = 0usize;
    for (event, detail) in of("retry") {
        total += 1;
        let key = (
            event.ticket.clone().unwrap_or_default(),
            text_of(&detail, "step").to_string(),
        );
        let entry = again.entry(key).or_default();
        entry.0 += 1;
        if event.actor == "user" {
            entry.1 += 1;
        }
    }
    let mut repeated: Vec<Value> = again
        .into_iter()
        .filter(|(_, (count, _))| *count >= 2)
        .map(|((ticket, step), (count, by_person))| {
            json!({"ticket": ticket, "step": step, "count": count, "by_person": by_person})
        })
        .collect();
    repeated.sort_by_key(|v| std::cmp::Reverse(v["count"].as_u64().unwrap_or(0)));
    repeated.truncate(GROUPS);

    Ok(json!({
        "at": time::rfc3339(now),
        "since": since,
        "last_run": last_run,
        "setup": setup(ctx)?,
        "blocked_now": blocked_now(ledger)?,
        "stops": groups_json(stops, last_run),
        "failed_turns": groups_json(failed_turns, last_run),
        "jobs": groups_json(jobs, last_run),
        "helpers": helpers,
        "retries": {"total": total, "repeated": repeated},
        "waits": {"for_a_clone": waits, "tickets": waiting.len()},
        "log": log_groups(ctx, &since, last_run),
        "steps": ledger.step_costs_since(&since, GROUPS as u32)?,
    }))
}

/// What the configuration says about the setup, with no secret and no value of the adapter.
fn setup(ctx: &Ctx) -> Result<Value> {
    let config = ctx.config()?;
    Ok(json!({
        "project": config.project,
        "clones": config.clones.iter().map(|c| c.path.clone()).collect::<Vec<_>>(),
        "caps": config.caps,
        "time": config.time,
        "plan_auto_approve": config.plan.auto_approve,
        "judge_answers_when_sure": config.judge.answer_when_sure,
        "mechanic_jobs": config.mechanic.jobs,
        "herdr": config.herdr.enabled,
        "modes": config.modes,
    }))
}

/// Each ticket in progress that waits for the person now. A ticket that the person removed from
/// the list keeps its flags, but nothing of it waits.
fn blocked_now(ledger: &Ledger) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for row in ledger.tickets()? {
        let Ok(key) = TicketKey::parse(&row.key) else {
            continue;
        };
        let flags = flags_of(&row);
        let counts = Counts::of(&row);
        if key.is_reserved()
            || counts.finished.is_some()
            || counts.removed()
            || !flags
                .iter()
                .any(|f| f == NEEDS_YOU || f == PAUSED || f == STOPPED)
        {
            continue;
        }
        let note = counts.reasons.get(NEEDS_YOU);
        out.push(json!({
            "ticket": row.key,
            "title": row.title.as_ref().map(|t| untrusted(t)),
            "step": row.state,
            "flags": flags,
            "since": note.map(|n| n.at.clone()),
            "reason": note.map(|n| untrusted(&n.reason)),
        }));
    }
    Ok(out)
}

/// The lines of the log from `since` that name a failure, in groups of one shape.
fn log_groups(ctx: &Ctx, since: &str, last_run: Option<&str>) -> Vec<Value> {
    let Some(text) = read_optional(&ctx.paths.log_file()).ok().flatten() else {
        return Vec::new();
    };
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for line in text.lines() {
        // A line is `<time> [<process id>] <message>`.
        let Some((at, rest)) = line.split_once(' ') else {
            continue;
        };
        if at < since || !at.ends_with('Z') {
            continue;
        }
        let message = rest
            .strip_prefix('[')
            .and_then(|r| r.split_once("] "))
            .map_or(rest, |(_, message)| message);
        let lower = message.to_ascii_lowercase();
        if !LOG_WORDS.iter().any(|word| lower.contains(word)) {
            continue;
        }
        groups
            .entry(reason_shape(message, ""))
            .or_default()
            .add(at, None, None, message);
    }
    groups_json(groups, last_run)
        .into_iter()
        .map(|mut group| {
            // A line of the log names no ticket and no step of its own.
            if let Some(map) = group.as_object_mut() {
                map.remove("tickets");
                map.remove("steps");
            }
            group
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_keeps_its_count_its_times_and_its_newest_example() {
        let mut group = Group::default();
        group.add("2026-11-02T10:00:00Z", Some("DEMO-1"), Some("qa"), "second");
        group.add("2026-11-01T10:00:00Z", Some("DEMO-2"), Some("qa"), "first");
        group.add("2026-11-03T10:00:00Z", Some("DEMO-1"), Some(""), "third");
        let value = group.json(Some("2026-11-02T12:00:00Z"));
        assert_eq!(value["count"], 3);
        assert_eq!(value["tickets"], json!(["DEMO-1", "DEMO-2"]));
        assert_eq!(value["steps"], json!(["qa"]));
        assert_eq!(value["first"], "2026-11-01T10:00:00Z");
        assert_eq!(value["last"], "2026-11-03T10:00:00Z");
        assert_eq!(value["example"]["untrusted"], "third");
        assert_eq!(value["new"], true);
        assert_eq!(group.json(Some("2026-11-04T00:00:00Z"))["new"], false);
        assert_eq!(group.json(None)["new"], true);
    }

    #[test]
    fn the_groups_come_biggest_first_and_a_long_example_is_cut() {
        let mut groups: BTreeMap<String, Group> = BTreeMap::new();
        groups.entry("a".into()).or_default().add(
            "2026-11-01T10:00:00Z",
            None,
            None,
            &"x".repeat(900),
        );
        for at in ["2026-11-01T10:00:00Z", "2026-11-01T11:00:00Z"] {
            groups
                .entry("b".into())
                .or_default()
                .add(at, None, None, "b");
        }
        let out = groups_json(groups, None);
        assert_eq!(out[0]["count"], 2);
        let cut = out[1]["example"]["untrusted"].as_str().unwrap();
        assert_eq!(cut.chars().count(), EXAMPLE_CHARS);
        assert!(cut.ends_with('…'));
    }
}
