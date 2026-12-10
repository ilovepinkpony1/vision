//! What the ticket row keeps for the pipeline: the flags, and the counters in `counts`.
//!
//! `tickets.counts` is a JSON object (see [`Counts`]): the number of entries into each step, the
//! current visit of the step with its progress, the reason of each flag, and the last facts of
//! `observe`. The progress that the ledger already proves (the turns, the operations, the
//! checks, the events) is never copied here, so that a crash cannot make the two disagree.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::adapter::{Step, StepKind, WaitStep};
use crate::executor::{CiFacts, PrFacts, TicketFacts};
use crate::ledger::TicketRow;

/// A rule stopped the ticket. `vision retry` clears it.
pub const NEEDS_YOU: &str = "needs-you";
/// A limit of the subscription refused a turn. The tick clears it by itself.
pub const WAITS_FOR_LIMIT: &str = "waits-for-limit";
/// `vision stop` stopped the ticket. `vision take` starts it again.
pub const STOPPED: &str = "stopped";
/// The person took over the session with `vision open`. `vision retry` clears it.
pub use crate::turn::PAUSED;
/// The ticket needs a slot (a clone of `clones`), and none is free. The tick clears it when the
/// ticket gets one (section 11.3).
pub const WAITS_FOR_SLOT: &str = "waits-for-slot";

/// The counters of a ticket row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    /// The entries into each step, by step id. A step with a `cap` tests this number.
    pub entries: BTreeMap<String, u32>,
    /// The number of visits so far. Each visit has its own number in `visit.seq`.
    pub visits: u32,
    /// The visit of the current step.
    pub visit: Option<Visit>,
    /// Why each flag is set, and since when.
    pub reasons: BTreeMap<String, FlagReason>,
    /// The last facts of `observe` for the status view.
    pub seen: Option<Seen>,
    /// When the end step finished the ticket.
    pub finished: Option<String>,
    /// The kind of the ticket, a kind name of `[kinds]` of the adapter: decided at the first
    /// observe after the take, or set by `vision kind`. `None` with no `[kinds]`.
    pub kind: Option<String>,
    /// The place of the ticket among the slots, when it holds none or held one before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<SlotNote>,
    /// When the pipeline last looked for a merge of the pull request of a ticket that waits at
    /// a step that does not watch it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_look: Option<String>,
}

/// What the ticket row keeps about the slots (section 11.3): the clone that the ticket held
/// last, since when it is in the background or gave its slot while it waited for the person,
/// and a take that waits for its first slot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlotNote {
    /// The clone that the ticket held last. The ticket takes it again when it is free.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// When the ticket gave its slot to another ticket, while it only watched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// When the ticket gave its slot to another ticket, while it waited for the person. It is
    /// first in the queue when it needs a slot again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waited: Option<String>,
    /// A take that waits for its first slot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take: Option<QueuedTake>,
}

/// A take that waits for its first slot: what the take does when the ticket gets one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QueuedTake {
    /// When the take put the ticket in the queue. The queue keeps this order.
    pub at: String,
    /// The step where the ticket starts.
    pub step: String,
    /// True for a ticket that is in progress outside Vision: its branch comes from the remote.
    /// Else the take makes the branch from the base ref of the adapter.
    pub outside: bool,
    /// More keys for the event `take`, such as the facts and the suggestion of an outside take.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub event: Value,
}

/// One visit of a step: from its entry to the move to the next step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visit {
    /// The number of the visit in the ticket, from 1.
    pub seq: u32,
    pub step: String,
    /// The entry number of this step, from 1. A retry keeps it.
    pub n: u32,
    /// When the visit started.
    pub at: String,
    /// How the ticket entered: `take`, `next`, `on <value>`, `retry`, `restart`, or `move` (the
    /// person moved it with `vision retry --step`).
    pub how: String,
    /// The number of turns of this step before the visit. The turns after it belong to it.
    pub turns: u32,
    /// The last commit at the entry. The end fact `commits` compares with it.
    pub base: Option<String>,
    /// The kind of the step: turn, job, human, wait, ask, check, act, or end.
    pub kind: String,
    /// The agent of a turn step.
    pub agent: Option<String>,
    /// The action of a human step.
    pub action: Option<String>,
    /// True when the person let the ticket go on above the cap of the step.
    pub skip_cap: bool,
    /// The session that the first turn of the visit resumes.
    pub resume: Option<String>,
    /// The message of the first turn of the visit.
    pub message: Option<String>,
    /// More documents of the ticket folder for the later turns of the visit, such as the
    /// answers of read verbs.
    pub extra: Vec<String>,
    /// A wait step: when `observe` last ran, and the watched value then.
    pub observed: Option<String>,
    pub watched: Option<String>,
    /// A wait step with `at_limit`: the value of that path at the last look.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_limit: Option<String>,
    /// A wait step: when the visit began to watch, after its `start` verbs. The `limit` of the
    /// step counts from here.
    pub since: Option<String>,
    /// A wait step: the interrupt that fired at the last look, if one did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interrupt: Option<Interrupt>,
    /// A wait step with `idle`: the idle move that the last look found, if one did. The tick
    /// moves the ticket by it only when Vision has no other work (design section 6, step 7).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle: Option<Interrupt>,
    /// A wait step with `from`: the first moment with that local time after the entry, in
    /// UTC. The visit does nothing before it: no start verb and no look.
    pub opens: Option<String>,
    /// A turn step: the `before` entries that are done in this visit, each as
    /// `<index>:<label>`, so that each one runs one time for a visit, also while a later entry
    /// waits for an approval or a reconcile.
    pub before_done: Vec<String>,
    /// A team step: the members whose end facts held in an earlier visit that `vision retry`
    /// replaced. They do not start again.
    pub team_held: Vec<String>,
    /// A team step: more documents for the later turns of each member, by agent, such as the
    /// answers of its read verbs. A member never gets those of another member.
    pub member_extra: BTreeMap<String, Vec<String>>,
    /// The agents that fell back from Codex to Claude in this visit, each with the number of
    /// its turns of the visit before the fallback. Those turns no longer count.
    pub fallback: BTreeMap<String, u32>,
    /// A turn step: the entry compared the branch of the clone with the head of the open pull
    /// request, one time for the visit, before its first `before` entry.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub synced: bool,
}

impl Visit {
    /// The mark of the `before` entry `index` with this label in [`Visit::before_done`].
    pub fn before_mark(index: usize, label: &str) -> String {
        format!("{index}:{label}")
    }

    /// True when the `before` entry `index` with this label is done in this visit.
    pub fn before_is_done(&self, index: usize, label: &str) -> bool {
        self.before_done
            .iter()
            .any(|m| *m == Visit::before_mark(index, label))
    }
}

/// An interrupt of a wait step that fired: a path of observe, its value, and the step of that
/// value in `interrupt` of the step. An idle move of `idle` has the same form.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Interrupt {
    pub path: String,
    pub value: String,
    pub to: String,
}

impl Interrupt {
    /// The first interrupt of a wait step that fires in an answer of observe: the paths in
    /// their sorted order, and the first value that names a step.
    pub fn first(wait: &WaitStep, facts: &TicketFacts) -> Option<Interrupt> {
        Interrupt::first_of(&wait.interrupt, facts)
    }

    /// The first idle move of a wait step in an answer of observe, in the order of
    /// [`Interrupt::first`].
    pub fn first_idle(wait: &WaitStep, facts: &TicketFacts) -> Option<Interrupt> {
        Interrupt::first_of(&wait.idle, facts)
    }

    fn first_of(
        table: &BTreeMap<String, BTreeMap<String, String>>,
        facts: &TicketFacts,
    ) -> Option<Interrupt> {
        table.iter().find_map(|(path, steps)| {
            let value = facts.watch_text(path)?;
            let to = steps.get(&value)?;
            Some(Interrupt {
                path: path.clone(),
                value,
                to: to.clone(),
            })
        })
    }

    /// The way of the move, for its event and its visit, such as
    /// `interrupt review.state = comments`.
    pub fn how(&self) -> String {
        format!("interrupt {} = {}", self.path, self.value)
    }

    /// The way of an idle move, such as `idle pr.fresh = false`.
    pub fn idle_how(&self) -> String {
        format!("idle {} = {}", self.path, self.value)
    }
}

/// Why a flag is set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FlagReason {
    pub reason: String,
    pub at: String,
    /// What set the flag, when that changes how the flag clears: [`RESUME`] for the test of
    /// the head of a continue, which the next continue clears, and [`LATE`] for the limit of a
    /// wait step with `at_limit`, which the tick clears when the step moves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// The mark of a flag that the test of the head of a continue set (see [`FlagReason::by`]).
pub const RESUME: &str = "resume";

/// The mark of the flag needs-you that the limit of a wait step with `at_limit` set (see
/// [`FlagReason::by`]). The step keeps watching under the flag: a look whose value `on` names
/// clears the flag and moves the ticket.
pub const LATE: &str = "late";

/// The last facts of `observe`, as the status view shows them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub at: String,
    pub tracker_status: Option<String>,
    /// The web page of the ticket in the tracker: `url` of the issue, when the adapter gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue_url: Option<String>,
    pub pr: Option<PrFacts>,
    pub ci: Option<CiFacts>,
    pub envs: Map<String, Value>,
}

impl Seen {
    pub fn of(facts: &TicketFacts, at: &str) -> Seen {
        Seen {
            at: at.to_string(),
            tracker_status: facts.tracker_status.clone(),
            issue_url: facts
                .issue
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_string),
            pr: facts.pr.clone(),
            ci: facts.ci.clone(),
            envs: facts.envs.clone(),
        }
    }
}

impl Counts {
    /// The counters of a row. A missing or broken value is empty, so that the next tick
    /// repairs the visit.
    pub fn of(row: &TicketRow) -> Counts {
        row.counts
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default()
    }

    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Starts a new visit of `step`. A visit that counts as an entry adds one to the entries of
    /// the step; a retry, a restart, or a move of the person does not.
    pub fn enter(
        &mut self,
        step: &Step,
        how: &str,
        at: &str,
        turns: u32,
        base: Option<String>,
        counts_entry: bool,
    ) -> Visit {
        self.visits += 1;
        let entries = self.entries.entry(step.id.clone()).or_insert(0);
        if counts_entry || *entries == 0 {
            *entries += 1;
        }
        let (agent, action) = match &step.kind {
            StepKind::Turn(turn) if !turn.team.is_empty() => (None, None),
            StepKind::Turn(turn) => (Some(turn.agent.clone()), None),
            StepKind::Human(human) => (None, Some(human.action.clone())),
            _ => (None, None),
        };
        // A wait step with `from` opens at the first moment with that local time after the
        // entry. A visit that is no new entry (a retry, a restart, or a repair) keeps the
        // moment of the visit of the same step that it replaces, so that a retry never waits
        // for the next day. A move of the person from another step gets a new moment.
        let opens = match &step.kind {
            StepKind::Wait(WaitStep {
                from: Some(from), ..
            }) => self
                .visit
                .as_ref()
                .filter(|v| !counts_entry && v.step == step.id)
                .and_then(|v| v.opens.clone())
                .or_else(|| {
                    let entry = crate::util::time::parse_rfc3339(at).ok()?;
                    Some(crate::util::time::rfc3339(crate::util::time::next_local(
                        entry,
                        from.hour,
                        from.minute,
                    )))
                }),
            _ => None,
        };
        let visit = Visit {
            seq: self.visits,
            step: step.id.clone(),
            n: *entries,
            at: at.to_string(),
            how: how.to_string(),
            turns,
            base,
            kind: step.kind.name().to_string(),
            agent,
            action,
            skip_cap: !counts_entry,
            opens,
            ..Visit::default()
        };
        self.visit = Some(visit.clone());
        visit
    }
}

/// The flags of a row, as the JSON list of `tickets.flags`.
pub fn flags_of(row: &TicketRow) -> Vec<String> {
    row.flags
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default()
}

pub fn flags_text(flags: &[String]) -> String {
    serde_json::to_string(flags).unwrap_or_else(|_| "[]".to_string())
}

/// What a step waits on, for the `spans` row.
pub fn waits_on(step: &Step) -> String {
    match &step.kind {
        StepKind::Turn(turn) if !turn.team.is_empty() => {
            format!("team:{}", turn.agents().join(","))
        }
        StepKind::Turn(turn) => format!("agent:{}", turn.agent),
        StepKind::Ask(_) => "cards".to_string(),
        StepKind::Check(check) => format!("check:{}", check.doc),
        StepKind::Job(job) => format!("job:{}", job.job),
        StepKind::Human(human) => format!("person:{}", human.action),
        StepKind::Wait(wait) => format!("watch:{}", wait.watch),
        StepKind::Act(act) => {
            let verbs: Vec<String> = act.run.iter().map(|e| e.label()).collect();
            format!("verbs:{}", verbs.join(","))
        }
        StepKind::End => "end".to_string(),
    }
}

/// The command that clears a flag, for people.
pub fn clear_command(flag: &str, key: &str) -> String {
    match flag {
        NEEDS_YOU | PAUSED => format!("vision retry {key}"),
        STOPPED => format!("vision take {key}"),
        WAITS_FOR_LIMIT => "none: the next tick clears it".into(),
        WAITS_FOR_SLOT => "none: the tick clears it when the ticket gets a slot".into(),
        _ => format!("vision retry {key}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn facts(answer: serde_json::Value) -> TicketFacts {
        TicketFacts {
            answer,
            issue: serde_json::Value::Null,
            tracker_status: None,
            pr: None,
            ci: None,
            envs: Default::default(),
        }
    }

    fn wait(interrupt: &[(&str, &[(&str, &str)])]) -> WaitStep {
        WaitStep {
            watch: "envs.staging.deployed".into(),
            every: 60,
            wait: None,
            limit: None,
            at_limit: None,
            from: None,
            interrupt: table(interrupt),
            idle: BTreeMap::new(),
            conflict: None,
        }
    }

    fn table(paths: &[(&str, &[(&str, &str)])]) -> BTreeMap<String, BTreeMap<String, String>> {
        paths
            .iter()
            .map(|(path, steps)| {
                let steps = steps
                    .iter()
                    .map(|(v, s)| (v.to_string(), s.to_string()))
                    .collect();
                (path.to_string(), steps)
            })
            .collect()
    }

    #[test]
    fn the_first_interrupt_that_fires_takes_the_paths_in_their_sorted_order() {
        let step = wait(&[
            (
                "review.state",
                &[("comments", "comments"), ("changes", "comments")],
            ),
            ("ci.state", &[("red", "fix-ci")]),
        ]);
        let late = facts(json!({"review": {"state": "comments"}, "ci": {"state": "green"}}));
        assert_eq!(
            Interrupt::first(&step, &late),
            Some(Interrupt {
                path: "review.state".into(),
                value: "comments".into(),
                to: "comments".into()
            })
        );
        assert_eq!(
            Interrupt::first(&step, &late).unwrap().how(),
            "interrupt review.state = comments"
        );
        // Both fire: ci.state comes first in the sorted order of the paths.
        let both = facts(json!({"review": {"state": "changes"}, "ci": {"state": "red"}}));
        assert_eq!(Interrupt::first(&step, &both).unwrap().to, "fix-ci");
        // No value names a step, or the answer has no such path: nothing fires.
        let calm = facts(json!({"review": {"state": "waiting"}, "ci": {"state": "green"}}));
        assert_eq!(Interrupt::first(&step, &calm), None);
        assert_eq!(Interrupt::first(&step, &facts(json!({}))), None);
        assert_eq!(Interrupt::first(&wait(&[]), &late), None);
    }

    #[test]
    fn an_idle_move_reads_idle_of_the_step_and_never_its_interrupts() {
        let mut step = wait(&[("pr.fresh", &[("false", "comments")])]);
        let stale = facts(json!({"pr": {"fresh": false}}));
        assert_eq!(
            Interrupt::first_idle(&step, &stale),
            None,
            "an interrupt is no idle move"
        );
        step.idle = table(&[("pr.fresh", &[("false", "merge-base")])]);
        step.interrupt = BTreeMap::new();
        let hit = Interrupt::first_idle(&step, &stale).unwrap();
        assert_eq!(
            hit,
            Interrupt {
                path: "pr.fresh".into(),
                value: "false".into(),
                to: "merge-base".into()
            }
        );
        assert_eq!(hit.idle_how(), "idle pr.fresh = false");
        assert_eq!(
            Interrupt::first(&step, &stale),
            None,
            "idle is no interrupt"
        );
        // A fresh branch, and a fact that observe could not read (null gives `none`), move
        // nothing.
        let fresh = facts(json!({"pr": {"fresh": true}}));
        assert_eq!(Interrupt::first_idle(&step, &fresh), None);
        let unknown = facts(json!({"pr": {"fresh": null}}));
        assert_eq!(Interrupt::first_idle(&step, &unknown), None);
    }

    #[test]
    fn a_look_keeps_the_page_of_the_issue() {
        let page = "https://jira.example/browse/DEMO-12";
        let mut look = facts(json!({}));
        look.issue = json!({"key": "DEMO-12", "url": page});
        assert_eq!(
            Seen::of(&look, "2026-11-25T12:00:00Z").issue_url.as_deref(),
            Some(page)
        );
        // An issue with no page keeps none.
        assert_eq!(
            Seen::of(&facts(json!({})), "2026-11-25T12:00:00Z").issue_url,
            None
        );
    }
}
