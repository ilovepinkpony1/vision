//! The decisions of the pipeline (section 11.3) as pure functions. The tick hooks gather the
//! facts of a ticket, call [`decide`], and apply its answer; they decide nothing themselves.
//!
//! - [`decide`]: the next thing that one ticket needs, from the facts of its step.
//! - [`check_end_facts`]: the end facts of a turn result, the gates too. [`gate_blocks`] says
//!   whether a failed gate found a blocking item, which a `fail` route of the step needs.
//! - [`wait_target`] and [`ci_result`]: where a wait step moves, and the CI check it records.
//! - [`late_move`]: where a late wait moves under its flag (see [`Next::Late`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::adapter::{Expect, Step};
use crate::executor::Outcome;
use crate::turn::TurnStatus;

use super::gates;
use super::state::{NEEDS_YOU, PAUSED, STOPPED, WAITS_FOR_LIMIT};

/// The last turn of the visit of a turn step.
#[derive(Clone, Debug, PartialEq)]
pub struct LastTurn {
    pub id: String,
    pub status: TurnStatus,
    /// What went wrong, for a failed turn: the reason and its detail.
    pub reason: String,
    /// The `kind` of its result object: `result`, `questions`, or `requests`.
    pub kind: Option<String>,
    pub session: Option<String>,
    /// `turns.end_fact`: `held`, `failed:<fact>`, or `None` before the test.
    pub end_fact: Option<String>,
}

/// The state of one entry of `after`, `start`, or `run`.
#[derive(Clone, Debug, PartialEq)]
pub enum OpFact {
    /// The executor has no operation of it at the commit of now.
    NotAsked,
    /// Its arguments cannot be built, such as a `{doc:NAME}` with no document.
    BadArgs(String),
    /// The stored operation.
    Known { outcome: Outcome, detail: String },
}

/// A rule of the turn module that refuses a new turn now.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// A rule such as a budget: the flag `needs-you`.
    Other(String),
}

/// An entry of `after` whose operation failed on a merge that an agent can do (an answer with
/// `conflict`), at the commit of now, and after the last turn of the visit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merge {
    /// The label of the entry, such as `git.push`.
    pub entry: String,
    /// The detail of the failed operation.
    pub detail: String,
    /// The documents of its answer in the ticket folder, such as `push-merge.md`.
    pub documents: Vec<String>,
}

/// Which list of entries an operation belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    After,
    Start,
    /// `run` of an act step.
    Run,
}

/// The facts of the step of one ticket.
#[derive(Clone, Debug, PartialEq)]
pub enum KindFacts {
    Turn {
        /// The last turn of the visit, or `None` before the first one.
        last: Option<LastTurn>,
        /// The turns of the visit whose end fact failed.
        failures: u32,
        /// The message of the resume after a failed end fact: the fact and what was found.
        failure: Option<String>,
        /// The step of `fail` for the gate that failed in the last turn, when the gate found a
        /// blocking item in its document. It wins over a resume and over `rounds`.
        route: Option<String>,
        /// Why the loop converges: the gate that failed in the last turn failed on fewer items
        /// than in the turn before, and none is critical. `None` when it does not converge, or
        /// when the failed end fact is no gate.
        converge: Option<String>,
        /// The entries of `after`, in order, with their label.
        after: Vec<(String, OpFact)>,
        /// An entry of `after` that failed after the last turn on commits that the agent must
        /// merge first, such as a push by hand that the remote holds and the clone lacks.
        merge: Option<Merge>,
        /// The session and the message of the first turn of the visit.
        resume: Option<String>,
        message: Option<String>,
    },
    Job {
        /// The result of the job of the step at the commit of now: `None` before it ran.
        passed: Option<bool>,
        /// A run of the job waits or runs in the background: what it does, for the person.
        running: Option<String>,
        detail: String,
        /// The move by `fail` of the step when the job did not pass. `None`: a flag.
        fail: Option<Branch>,
        after: Vec<(String, OpFact)>,
    },
    Human {
        action: String,
        done: bool,
    },
    Wait {
        start: Vec<(String, OpFact)>,
        watch: String,
        /// The value of `watch` at the last observe.
        watched: Option<String>,
        /// An interrupt of the step that fired at the last observe: its step, and the way of
        /// the move. It wins over `on`.
        interrupt: Option<(String, String)>,
        /// `conflict` of the step when a start verb failed on a merge conflict: its step, and
        /// the way of the move. It wins over the flag of the failed verb.
        conflict: Option<(String, String)>,
        /// The step of `on` for that value.
        target: Option<String>,
        /// `wait` of the step: the values that mean "not yet". `None`: each value waits.
        waits: Option<Vec<String>>,
        /// `limit` of the step in seconds.
        limit: Option<u64>,
        /// `at_limit` of the step: what a visit that passed its limit reads before the flag.
        at_limit: Option<AtLimit>,
        /// The seconds since the visit began to watch, or `None` before its first look.
        waited: Option<i64>,
        /// The local time (such as `09:00`) of `from` while it is still to come: the step
        /// does nothing before it.
        until: Option<String>,
    },
    /// An act step: the entries of `run`, in order, with their label.
    Act {
        run: Vec<(String, OpFact)>,
    },
    End {
        finished: bool,
    },
}

/// What [`decide`] reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub step: String,
    pub kind: KindFacts,
    /// The step after this one: `next` of the step.
    pub next: Option<String>,
    /// A turn step with `on`: the step of `on` for the findings of its held turn. It wins over
    /// `next`.
    pub branch: Option<Branch>,
    /// `moved` of a turn step or an act step when a verb of `after` or `run` failed because the
    /// branch of its push moved: its step, and the way of the move, such as `moved deploy.fix`.
    /// It wins over the flag of the failed verb.
    pub moved: Option<Branch>,
    pub flags: Vec<String>,
    /// A turn of the ticket runs, such as a work turn or a Judge turn.
    pub running: bool,
    /// The cards of the ticket that have no final answer.
    pub open_cards: i64,
    /// The rule that refuses a turn of this step now.
    pub refusal: Option<Refused>,
    /// The cap of the step: its name and its value.
    pub cap: Option<(String, u32)>,
    /// `rounds` of the step: the turns of one visit for failed end facts.
    pub rounds: u32,
    /// `extra_rounds` of the step: the turns that a converging loop adds after `rounds`.
    pub extra_rounds: u32,
    /// The entry number of the visit.
    pub n: u32,
    /// The entry at which the count of the cap of the step started again, or `None`.
    pub cap_start: Option<u32>,
    /// The person let the ticket go on above the cap.
    pub skip_cap: bool,
    /// What is open, for the message of a cap: such as the open findings of `review.md`.
    pub open: Vec<String>,
    /// The last turn ran on Codex: `Some(true)` when its agent has a fallback on Claude,
    /// `Some(false)` when it has none. `None` for a turn on Claude.
    pub codex_fallback: Option<bool>,
}

/// Where a turn step with `on` moves: the step, and how, such as `on findings`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub to: String,
    pub how: String,
    /// More fields for the event of the move, such as the way and the two heads of a move by
    /// commits.
    pub detail: Option<serde_json::Value>,
}

/// The step of `on` of a turn step for the number of kept findings of its turn: `findings`
/// for one or more, `none` for none.
pub fn findings_branch(on: &BTreeMap<String, String>, kept: usize) -> Option<Branch> {
    let key = if kept > 0 {
        crate::adapter::FINDINGS
    } else {
        crate::adapter::NONE
    };
    on.get(key).map(|to| Branch {
        to: to.clone(),
        how: format!("on {key}"),
        detail: None,
    })
}

/// The next thing that one ticket needs.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// Nothing now. The text says why, for the log.
    Nothing(String),
    /// Clear the flag `waits-for-limit` that an older Vision set at a full window.
    ClearLimit,
    /// Set a flag with its reason.
    Flag { flag: &'static str, reason: String },
    /// A wait step with `at_limit` passed its limit, and no value of `on` came: set the flag
    /// needs-you with the reason, marked late ([`super::state::LATE`]). The step keeps watching
    /// under the flag, and [`late_move`] reads each later look.
    Late { reason: String },
    /// The entry of a turn step: the `before` jobs, `observe`, and the first turn of the visit.
    Start {
        resume: Option<String>,
        message: Option<String>,
    },
    /// Resume the session of the last turn with a message, after a failed end fact. `extra`
    /// says why an extra round of `extra_rounds` was granted, for its event.
    Resume {
        session: String,
        message: String,
        extra: Option<String>,
    },
    /// Serve the read verbs of a turn that ended with requests, then resume its session.
    Serve { turn: String, session: String },
    /// Resume the session of the last turn, so that its agent merges what an entry of `after`
    /// found, such as the commits of a push by hand. Its documents go to the visit.
    Merge { session: String, merge: Merge },
    /// Request the entry `index` of `after`, `start`, or `run` through the executor.
    Request { list: List, index: usize },
    /// Run the job of a job step.
    RunJob,
    /// Move to the step `to`.
    Move { to: String, how: String },
    /// The turn on Codex failed, or its end facts did not hold after its rounds: the same
    /// agent runs again on its fallback model with Claude, in a fresh session.
    Fallback { why: String },
    /// The end step: free the clone, close the span, and record a merged pull request.
    Finish,
}

fn flag(reason: impl Into<String>) -> Next {
    Next::Flag {
        flag: NEEDS_YOU,
        reason: reason.into(),
    }
}

/// The last sentence of the reason of a late flag (see [`Next::Late`]). The texts for people
/// read it, because they get only the reason.
pub const LATE_SENTENCE: &str =
    "The step keeps watching under the flag, and a value that on names moves the ticket on by itself";

/// True when the reason of a flag is that of a late wait, which clears by itself.
pub fn is_late(reason: &str) -> bool {
    reason.contains(LATE_SENTENCE)
}

/// True when the visit is one entry above the cap of its step. `n` is the count of the cap
/// (see [`cap_count`]).
pub fn cap_exceeded(n: u32, cap: Option<u32>, skip: bool) -> bool {
    !skip && cap.is_some_and(|cap| n > cap)
}

/// The entries that the cap of a step counts at its entry `n`: the entries from `start`, the
/// entry at which the count started again (`cap_restart` of the step), or each entry.
pub fn cap_count(n: u32, start: Option<u32>) -> u32 {
    match start {
        Some(start) if (1..=n).contains(&start) => n - start + 1,
        _ => n,
    }
}

/// The next thing that one ticket needs, from the facts of its step.
pub fn decide(facts: &Facts) -> Next {
    for (name, why) in [
        (STOPPED, "it is stopped"),
        (PAUSED, "the person took over the session"),
        (NEEDS_YOU, "it needs the person"),
    ] {
        if facts.flags.iter().any(|f| f == name) {
            return Next::Nothing(format!("nothing starts, because {why}"));
        }
    }
    // An older Vision set this flag when a subscription window was full. Vision has no limit of
    // its own now, so the tick clears the flag.
    if facts.flags.iter().any(|f| f == WAITS_FOR_LIMIT) {
        return Next::ClearLimit;
    }
    if let Some(other) = facts.flags.first() {
        return Next::Nothing(format!("nothing starts, because of the flag {other}"));
    }
    if facts.running {
        return Next::Nothing("a turn of the ticket runs".into());
    }
    match &facts.kind {
        KindFacts::Turn {
            last,
            failures,
            failure,
            route,
            converge,
            after,
            merge,
            resume,
            message,
        } => match last {
            None => {
                let cap = facts.cap.as_ref().map(|(_, v)| *v);
                if cap_exceeded(cap_count(facts.n, facts.cap_start), cap, facts.skip_cap) {
                    let (name, value) = facts.cap.clone().unwrap_or_default();
                    return flag(cap_text(
                        &facts.step,
                        &name,
                        value,
                        facts.n,
                        facts.cap_start,
                        &facts.open,
                    ));
                }
                if let Some(refused) = refusal_flag(&facts.refusal) {
                    return refused;
                }
                Next::Start {
                    resume: resume.clone(),
                    message: message.clone(),
                }
            }
            Some(turn) => turn_next(
                facts,
                turn,
                *failures,
                failure.as_deref(),
                route.as_deref(),
                converge.as_deref(),
                after,
                merge.as_ref(),
            ),
        },
        KindFacts::Job {
            passed,
            running,
            detail,
            fail,
            after,
        } => match (passed, fail) {
            (None, _) if running.is_some() => Next::Nothing(running.clone().unwrap_or_default()),
            (None, _) => Next::RunJob,
            (Some(false), Some(branch)) => Next::Move {
                to: branch.to.clone(),
                how: branch.how.clone(),
            },
            (Some(false), None) => flag(format!(
                "the job of the step {} did not pass: {detail}",
                facts.step
            )),
            (Some(true), _) => after_next(facts, List::After, after),
        },
        KindFacts::Human { action, done } => {
            if *done {
                move_next(facts)
            } else {
                Next::Nothing(format!("it waits for the person: vision {action}"))
            }
        }
        KindFacts::Wait {
            start,
            watch,
            watched,
            interrupt,
            conflict,
            target,
            waits,
            limit,
            at_limit,
            waited,
            until,
        } => {
            if let Some(until) = until {
                return Next::Nothing(format!(
                    "it waits until {until}, and then it starts to watch {watch}"
                ));
            }
            if let Some((to, how)) = conflict {
                return Next::Move {
                    to: to.clone(),
                    how: how.clone(),
                };
            }
            if let Some(stop) = ops_next(List::Start, start) {
                return stop;
            }
            if let Some((to, how)) = interrupt {
                return Next::Move {
                    to: to.clone(),
                    how: how.clone(),
                };
            }
            if let Some(to) = target {
                return Next::Move {
                    to: to.clone(),
                    how: format!("on {}", watched.as_deref().unwrap_or("-")),
                };
            }
            if let (Some(waits), Some(value)) = (waits, watched) {
                if !waits.contains(value) {
                    return flag(format!(
                        "the step {} watches {watch}, and its value `{value}` is in neither on nor wait, so nothing moves the ticket. Fix the outside state or adapter.toml, then run vision retry",
                        facts.step
                    ));
                }
            }
            if let (Some(limit), Some(waited)) = (limit, waited) {
                if *waited > i64::try_from(*limit).unwrap_or(i64::MAX) {
                    // A second path that `on` names moves the ticket before the flag, such as
                    // an env that runs the head while its deployments stopped.
                    if let Some(at) = at_limit {
                        if let Some(to) = &at.target {
                            return Next::Move {
                                to: to.clone(),
                                how: at.how(),
                            };
                        }
                    }
                    let mut reason = format!(
                        "the step {} watched {watch} for {waited} s, above its limit of {limit} s. The last value: {}",
                        facts.step,
                        watched.as_deref().unwrap_or("not observed yet")
                    );
                    // With a second path, the flag is late: the step keeps watching under it,
                    // because the outside work can still come, such as a deploy after its
                    // usual time.
                    if let Some(at) = at_limit {
                        reason.push_str(&format!(
                            ". At the limit, {} was {}. {LATE_SENTENCE}",
                            at.path,
                            at.value.as_deref().unwrap_or("not observed yet")
                        ));
                        return Next::Late { reason };
                    }
                    return flag(reason);
                }
            }
            Next::Nothing(format!(
                "it waits for {watch}, which is {}",
                watched.as_deref().unwrap_or("not observed yet")
            ))
        }
        KindFacts::Act { run } => {
            // The cap counts the entries into the step: an entry above it runs no verb. The
            // entry number does not change in a visit, so the test holds at each tick.
            let cap = facts.cap.as_ref().map(|(_, v)| *v);
            if cap_exceeded(cap_count(facts.n, facts.cap_start), cap, facts.skip_cap) {
                let (name, value) = facts.cap.clone().unwrap_or_default();
                return flag(cap_text(
                    &facts.step,
                    &name,
                    value,
                    facts.n,
                    facts.cap_start,
                    &facts.open,
                ));
            }
            after_next(facts, List::Run, run)
        }
        KindFacts::End { finished } => {
            if *finished {
                Next::Nothing("the ticket is done".into())
            } else {
                Next::Finish
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn turn_next(
    facts: &Facts,
    turn: &LastTurn,
    failures: u32,
    failure: Option<&str>,
    route: Option<&str>,
    converge: Option<&str>,
    after: &[(String, OpFact)],
    merge: Option<&Merge>,
) -> Next {
    match turn.status {
        TurnStatus::Running => Next::Nothing(format!("the turn {} runs", turn.id)),
        TurnStatus::Retried => Next::Nothing(format!(
            "the turn {} failed, and its automatic resume runs",
            turn.id
        )),
        TurnStatus::Failed => match facts.codex_fallback {
            Some(true) => Next::Fallback {
                why: format!("the turn {} on Codex failed: {}", turn.id, turn.reason),
            },
            Some(false) => flag(format!(
                "the turn {} on Codex failed, and its agent has no fallback: {}",
                turn.id, turn.reason
            )),
            None => flag(format!("the turn {} failed: {}", turn.id, turn.reason)),
        },
        TurnStatus::Done => match turn.kind.as_deref() {
            Some("questions") => {
                if facts.open_cards > 0 {
                    Next::Nothing(format!(
                        "it waits for the answers to {} card(s)",
                        facts.open_cards
                    ))
                } else {
                    Next::Nothing(
                        "the cards are answered, and the session resumes with them".into(),
                    )
                }
            }
            Some("requests") => {
                if let Some(refused) = refusal_flag(&facts.refusal) {
                    return refused;
                }
                match &turn.session {
                    Some(session) => Next::Serve {
                        turn: turn.id.clone(),
                        session: session.clone(),
                    },
                    None => flag(format!(
                        "the turn {} asked for facts, but it has no session to resume",
                        turn.id
                    )),
                }
            }
            Some("result") => match turn.end_fact.as_deref() {
                None => Next::Nothing(format!("the end facts of {} are tested", turn.id)),
                // The agent of the turn merges what the entry found, such as the commits of a
                // push by hand, and then the entries run again at the new commit. A merge that
                // fails again after that turn is not new, so it flags the ticket.
                Some("held") => match merge {
                    Some(merge) => {
                        if let Some(refused) = refusal_flag(&facts.refusal) {
                            return refused;
                        }
                        match &turn.session {
                            Some(session) => Next::Merge {
                                session: session.clone(),
                                merge: merge.clone(),
                            },
                            None => flag(format!(
                                "{} failed, and the turn {} has no session to resume for the merge: {}",
                                merge.entry, turn.id, merge.detail
                            )),
                        }
                    }
                    None => after_next(facts, List::After, after),
                },
                Some(failed) => {
                    let fact = failed.strip_prefix("failed:").unwrap_or(failed);
                    let found = failure.unwrap_or("");
                    if let Some(to) = route {
                        return Next::Move {
                            to: to.to_string(),
                            how: format!("fail {fact}"),
                        };
                    }
                    let rounds = facts.rounds.max(1);
                    let mut extra = None;
                    if failures >= rounds {
                        if facts.codex_fallback == Some(true) {
                            return Next::Fallback {
                                why: format!(
                                    "the turns on Codex gave no result that holds its end facts: {}",
                                    rounds_text(fact, facts.rounds, failures, found)
                                ),
                            };
                        }
                        // After `rounds`, a loop that converges gets one more turn at a time,
                        // up to `extra_rounds`.
                        let used = failures - rounds;
                        match converge {
                            Some(why) if used < facts.extra_rounds => {
                                extra = Some(format!(
                                    "extra round {} of {} (extra_rounds) after {failures} failed turn(s): {why}",
                                    used + 1,
                                    facts.extra_rounds
                                ));
                            }
                            _ => {
                                let mut text = rounds_text(fact, facts.rounds, failures, found);
                                if facts.extra_rounds > 0 {
                                    text.push_str(&if used >= facts.extra_rounds {
                                        format!(
                                            ". Each of the {} extra round(s) of extra_rounds is used",
                                            facts.extra_rounds
                                        )
                                    } else {
                                        ". The loop does not converge, so extra_rounds gives no more turn: the failing items of the gate are not fewer than in the turn before, or one is critical".to_string()
                                    });
                                }
                                return flag(text);
                            }
                        }
                    }
                    if let Some(refused) = refusal_flag(&facts.refusal) {
                        return refused;
                    }
                    match &turn.session {
                        Some(session) => Next::Resume {
                            session: session.clone(),
                            message: resume_message(fact, found),
                            extra,
                        },
                        None => flag(format!(
                            "the end fact {fact} did not hold, and the turn {} has no session to resume: {found}",
                            turn.id
                        )),
                    }
                }
            },
            other => flag(format!(
                "the turn {} ended with the kind {}, which the pipeline does not know",
                turn.id,
                other.unwrap_or("none")
            )),
        },
    }
}

/// The reason of the flag after the last round of a visit failed: the fact, the resumes that
/// the visit had (the failed turns less the first one), the `rounds` of the step, and what was
/// found.
fn rounds_text(fact: &str, rounds: u32, failures: u32, found: &str) -> String {
    match failures.max(1) - 1 {
        0 => format!(
            "the end fact {fact} did not hold, and rounds = 1 of the step allows no resume: {found}"
        ),
        1 => format!("the end fact {fact} did not hold after a resume: {found}"),
        n => format!(
            "the end fact {fact} did not hold after {n} resumes (rounds = {rounds}): {found}"
        ),
    }
}

/// The message of the resume after a failed end fact. For a fact about commits, it names the
/// plain form of a commit: a real session stopped after one denied commit command, and it
/// did not try this form.
pub fn resume_message(fact: &str, found: &str) -> String {
    let how = match fact {
        "clean" | "commits" => {
            " Commit with `git add` and `git commit -m`. If a command is denied, run a plain form of it."
        }
        _ => "",
    };
    format!(
        "The end fact {fact} does not hold: {found}.{how} Make it hold, then end the turn with the kind result again, with each document of the step."
    )
}

/// The message of the first turn after the job of a job step with `fail` did not pass: the step,
/// the job, the reason, and the documents of the job.
pub fn repair_message(step: &str, job: &str, why: &str, documents: &[String]) -> String {
    let read = if documents.is_empty() {
        String::new()
    } else {
        let shown: Vec<String> = documents.iter().map(|d| format!(".vision/{d}")).collect();
        format!(" Read its documents: {}.", shown.join(", "))
    };
    format!(
        "Vision did the work of this step with no turn, and it is in the clone already: do not start it again. Then the job {job} of the step {step} did not pass on it: {why}.{read} Fix the cause and commit the fix. Then end the turn with the kind result, with each document of the step."
    )
}

/// The message of the resume after an entry of `after` failed on a merge for the agent, such
/// as a push that the remote refused because of a push by hand.
pub fn merge_message(merge: &Merge) -> String {
    let read = if merge.documents.is_empty() {
        String::new()
    } else {
        let shown: Vec<String> = merge
            .documents
            .iter()
            .map(|d| format!(".vision/{d}"))
            .collect();
        format!(
            " Read {}: it names what to merge and how.",
            shown.join(", ")
        )
    };
    format!(
        "Your turn held its end facts, but {} failed after it: {}.{read} Merge it into the branch, resolve each conflict, run the checks of the files that the merge touches, and commit the merge. Do not push, rebase, reset, or force: Vision runs {} again after this turn. Then end the turn with the kind result again, with each document of the step.",
        merge.entry, merge.detail, merge.entry
    )
}

fn refusal_flag(refusal: &Option<Refused>) -> Option<Next> {
    refusal
        .as_ref()
        .map(|Refused::Other(text)| flag(text.clone()))
}

fn move_next(facts: &Facts) -> Next {
    if let Some(branch) = &facts.branch {
        return Next::Move {
            to: branch.to.clone(),
            how: branch.how.clone(),
        };
    }
    match &facts.next {
        Some(to) => Next::Move {
            to: to.clone(),
            how: "next".into(),
        },
        None => flag(format!(
            "the step {} has no next step. Fix adapter.toml",
            facts.step
        )),
    }
}

fn after_next(facts: &Facts, list: List, entries: &[(String, OpFact)]) -> Next {
    // A verb whose branch moved has no work left to retry: the step of `moved` starts it again.
    if let Some(moved) = &facts.moved {
        return Next::Move {
            to: moved.to.clone(),
            how: moved.how.clone(),
        };
    }
    ops_next(list, entries).unwrap_or_else(|| move_next(facts))
}

/// The first entry that is not confirmed decides; `None` when each one is confirmed.
pub(crate) fn ops_next(list: List, entries: &[(String, OpFact)]) -> Option<Next> {
    for (index, (label, fact)) in entries.iter().enumerate() {
        let detail = |d: &str| {
            if d.is_empty() {
                String::new()
            } else {
                format!(": {d}")
            }
        };
        let next = match fact {
            OpFact::NotAsked => Next::Request { list, index },
            OpFact::BadArgs(text) => flag(text.clone()),
            OpFact::Known { outcome, detail: d } => match outcome {
                Outcome::Confirmed => continue,
                Outcome::Pending => Next::Request { list, index },
                Outcome::Executing => Next::Nothing(format!("{label} runs")),
                Outcome::Uncertain => Next::Nothing(format!(
                    "{label} is uncertain, and the reconcile asks again at each tick{}",
                    detail(d)
                )),
                Outcome::Waiting { command } => {
                    Next::Nothing(format!("{label} waits for the approval: {command}"))
                }
                // The detail of the executor already names the entry and its mode: the reason
                // does not say it two times.
                Outcome::Held | Outcome::Shadowed if d.starts_with(label.as_str()) => {
                    flag(d.clone())
                }
                Outcome::Held => flag(format!("{label} is held{}", detail(d))),
                Outcome::Shadowed => flag(format!("{label} is in the mode shadow{}", detail(d))),
                Outcome::Refused { gate } => flag(format!(
                    "{label} was refused by the {gate} gate{}",
                    detail(d)
                )),
                Outcome::Failed => flag(format!("{label} failed{}", detail(d))),
            },
        };
        return Some(next);
    }
    None
}

/// The reason of the flag of a cap at the entry `n`. When the count of the cap started again
/// at an entry after the first, the reason gives the count first, then that entry and `n`. The
/// first number after `this is entry` is always the count that the cap tests.
pub(crate) fn cap_text(
    step: &str,
    name: &str,
    value: u32,
    n: u32,
    start: Option<u32>,
    open: &[String],
) -> String {
    let mut text = match start.filter(|s| (2..=n).contains(s)) {
        Some(start) => format!(
            "the step {step} reached its cap {name} = {value}: this is entry {} since the count started again at entry {start}, and entry {n} in all",
            cap_count(n, Some(start))
        ),
        None => format!("the step {step} reached its cap {name} = {value}: this is entry {n}"),
    };
    if open.is_empty() {
        text.push_str(". Nothing open is listed");
    } else {
        text.push_str(&format!(". Open: {}", open.join("; ")));
    }
    text
}

// ----- End facts -------------------------------------------------------------------------

/// The result of a job at the commit of now, for an end fact `job:<name>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobFact {
    NotRun,
    /// A run of the job waits or runs in the background.
    Running,
    Passed,
    Failed(String),
}

/// What [`check_end_facts`] reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FactInputs {
    /// The documents of the result: name -> text.
    pub docs: BTreeMap<String, String>,
    /// The documents of the result whose text only pointed to a file. They are not in `docs`.
    pub pointers: BTreeSet<String>,
    /// The last commit of the clone, and the one at the start of the visit.
    pub head: Option<String>,
    pub base: Option<String>,
    /// The lines of `git status --porcelain` of the clone.
    pub dirty: Vec<String>,
    pub jobs: BTreeMap<String, JobFact>,
    /// The human actions that the person did.
    pub human: BTreeSet<String>,
}

/// The verdict on the end facts of a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    Held,
    /// The first fact that does not hold, and what was found, for the agent.
    Failed {
        fact: String,
        found: String,
    },
    /// A job of an end fact has no run at the commit of now: run it, then test again.
    RunJob(String),
    /// A job of an end fact runs in the background: test again when it ended.
    Waits(String),
}

/// What is wrong with the document `name` of a result: missing, empty, or only a pointer to a
/// file. `None` when the result has its text.
fn doc_problem(name: &str, inputs: &FactInputs) -> Option<String> {
    match inputs.docs.get(name) {
        None if inputs.pointers.contains(name) => Some(format!(
            "the document {name} of the result only points to a file. A turn cannot write a file for a document. Put the full text of {name} in `content` of `documents`"
        )),
        None => Some(format!("the result has no document {name}")),
        Some(text) if text.trim().is_empty() => {
            Some(format!("the document {name} of the result is empty"))
        }
        Some(_) => None,
    }
}

/// True when the failed end fact `fact` is a gate of the step whose document of the result
/// names a blocking item: a finding that fails the gate cr, or an issue of a blocking severity
/// for the gate qa. A gate that failed only on a document that it cannot read, or on a missing
/// document, finds none: the turn then goes around again to fix the report.
pub fn gate_blocks(step: &Step, fact: &str, docs: &BTreeMap<String, String>) -> bool {
    step.expects.iter().any(|expect| match expect {
        Expect::Gate(gate) if gate.fact() == fact => docs
            .get(&gate.doc)
            .filter(|text| !text.trim().is_empty())
            .is_some_and(|text| gates::blocks(gate, text)),
        _ => false,
    })
}

/// Tests the end facts in their order, the jobs last, because a job costs the most. A gate
/// reads its document of the result, as the code of [`gates`] decides.
pub fn check_end_facts(expects: &[Expect], inputs: &FactInputs) -> Check {
    let short = |c: &Option<String>| {
        c.as_deref()
            .map(|c| c.get(..12).unwrap_or(c).to_string())
            .unwrap_or_else(|| "-".into())
    };
    for expect in expects {
        let found = match expect {
            Expect::Doc(name) => doc_problem(name, inputs),
            Expect::Gate(gate) => doc_problem(&gate.doc, inputs).or_else(|| {
                let text = inputs.docs.get(&gate.doc).map_or("", String::as_str);
                gates::judge(gate, text).err()
            }),
            Expect::Commits => match (&inputs.head, &inputs.base) {
                (None, _) => Some("the clone has no commit".into()),
                (Some(head), Some(base)) if head == base => Some(format!(
                    "the branch is still at {}: it has no commit since the start of the step",
                    short(&inputs.head)
                )),
                _ => None,
            },
            Expect::Clean => (!inputs.dirty.is_empty()).then(|| {
                let mut lines: Vec<&str> =
                    inputs.dirty.iter().map(String::as_str).take(10).collect();
                if inputs.dirty.len() > 10 {
                    lines.push("...");
                }
                format!(
                    "the work tree of the clone has changes that no commit holds: {}",
                    lines.join(", ")
                )
            }),
            Expect::Human(action) => (!inputs.human.contains(action))
                .then(|| format!("the person did not run vision {action}")),
            Expect::Job(_) => None,
        };
        if let Some(found) = found {
            return Check::Failed {
                fact: expect.to_string(),
                found,
            };
        }
    }
    for expect in expects {
        let Expect::Job(name) = expect else { continue };
        match inputs.jobs.get(name).unwrap_or(&JobFact::NotRun) {
            JobFact::NotRun => return Check::RunJob(name.clone()),
            JobFact::Running => return Check::Waits(name.clone()),
            JobFact::Passed => {}
            JobFact::Failed(detail) => {
                return Check::Failed {
                    fact: expect.to_string(),
                    found: format!(
                        "the job {name} did not pass at {}: {detail}",
                        short(&inputs.head)
                    ),
                }
            }
        }
    }
    Check::Held
}

// ----- Wait steps ------------------------------------------------------------------------

/// The step of `on` for the watched value.
pub fn wait_target(on: &BTreeMap<String, String>, watched: Option<&str>) -> Option<String> {
    watched.and_then(|value| on.get(value).cloned())
}

/// Where a late wait moves (see [`Next::Late`]): the step of `on` for the value of `watch` at
/// the last look, else the step of `on` for the value of `at_limit`, each with the way of the
/// move for its event. `None` while neither value has a step, and for each other step. No
/// interrupt and no other flag counts under the flag: the person decides those.
pub fn late_move(facts: &Facts) -> Option<(String, String)> {
    let KindFacts::Wait {
        watched,
        target,
        at_limit,
        ..
    } = &facts.kind
    else {
        return None;
    };
    if let Some(to) = target {
        return Some((
            to.clone(),
            format!("on {}", watched.as_deref().unwrap_or("-")),
        ));
    }
    let at = at_limit.as_ref()?;
    at.target.clone().map(|to| (to, at.how()))
}

/// `at_limit` of a wait step at the last look: the path, its value, and the step of `on` for
/// that value. A visit that passed its limit moves to that step instead of the flag.
#[derive(Clone, Debug, PartialEq)]
pub struct AtLimit {
    pub path: String,
    /// The value at the last look, or `None` before the first look.
    pub value: Option<String>,
    pub target: Option<String>,
}

impl AtLimit {
    /// The way of the move, for its event and its visit, such as
    /// `at_limit envs.void.running = true`.
    pub fn how(&self) -> String {
        format!(
            "at_limit {} = {}",
            self.path,
            self.value.as_deref().unwrap_or("-")
        )
    }
}

/// The result of the CI check that the `ci` facts of an observe answer give, or `None`.
///
/// `green` and `red` are the two end states of a CI run in the contract of `observe`
/// (section 11.1). Each other state, such as `pending` or `none`, is a run that did not end,
/// and it records nothing.
pub fn ci_result(state: &str) -> Option<&'static str> {
    match state {
        "green" => Some("green"),
        "red" => Some("red"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resume_after_a_fact_about_commits_names_the_form_of_a_commit() {
        for fact in ["clean", "commits"] {
            let message = resume_message(fact, "the work tree has changes");
            assert!(
                message.contains("Commit with `git add` and `git commit -m`")
                    && message.contains("run a plain form of it"),
                "{message}"
            );
            assert!(message.contains("Make it hold"), "{message}");
        }
        let other = resume_message("doc:plan.md", "the result has no document plan.md");
        assert!(!other.contains("git"), "{other}");
    }

    fn turn(status: TurnStatus, kind: Option<&str>, end_fact: Option<&str>) -> LastTurn {
        LastTurn {
            id: "T1".into(),
            status,
            reason: "error: the session crashed".into(),
            kind: kind.map(str::to_string),
            session: Some("s-1".into()),
            end_fact: end_fact.map(str::to_string),
        }
    }

    fn turn_facts(last: Option<LastTurn>, after: Vec<(String, OpFact)>) -> Facts {
        Facts {
            step: "build".into(),
            kind: KindFacts::Turn {
                last,
                failures: 0,
                failure: None,
                route: None,
                converge: None,
                after,
                merge: None,
                resume: None,
                message: None,
            },
            next: Some("review".into()),
            branch: None,
            moved: None,
            flags: Vec::new(),
            running: false,
            open_cards: 0,
            refusal: None,
            cap: None,
            rounds: crate::adapter::DEFAULT_ROUNDS,
            extra_rounds: 0,
            n: 1,
            cap_start: None,
            skip_cap: false,
            open: Vec::new(),
            codex_fallback: None,
        }
    }

    fn known(outcome: Outcome) -> OpFact {
        OpFact::Known {
            outcome,
            detail: "the detail".into(),
        }
    }

    fn is_flag(next: &Next, name: &str, part: &str) -> bool {
        matches!(next, Next::Flag { flag, reason } if *flag == name && reason.contains(part))
    }

    #[test]
    fn the_entry_of_a_turn_step_starts_its_first_turn() {
        let facts = turn_facts(None, Vec::new());
        assert_eq!(
            decide(&facts),
            Next::Start {
                resume: None,
                message: None
            }
        );
        let mut paused = facts.clone();
        if let KindFacts::Turn {
            resume, message, ..
        } = &mut paused.kind
        {
            *resume = Some("s-9".into());
            *message = Some("the person worked here".into());
        }
        assert_eq!(
            decide(&paused),
            Next::Start {
                resume: Some("s-9".into()),
                message: Some("the person worked here".into())
            }
        );
    }

    #[test]
    fn a_refusal_needs_you() {
        let mut facts = turn_facts(None, Vec::new());
        facts.refusal = Some(Refused::Other("refused by budget.ticket".into()));
        assert!(is_flag(&decide(&facts), NEEDS_YOU, "budget.ticket"));
    }

    #[test]
    fn the_flag_of_an_older_limit_clears_at_once() {
        let mut facts = turn_facts(None, Vec::new());
        facts.flags = vec![WAITS_FOR_LIMIT.into()];
        assert_eq!(decide(&facts), Next::ClearLimit);
        facts.refusal = Some(Refused::Other("refused by budget.week".into()));
        assert_eq!(
            decide(&facts),
            Next::ClearLimit,
            "the next decision flags it"
        );
    }

    #[test]
    fn each_other_flag_and_a_running_turn_start_nothing() {
        for name in [NEEDS_YOU, PAUSED, STOPPED, "unknown"] {
            let mut facts = turn_facts(None, Vec::new());
            facts.flags = vec![name.into()];
            assert!(matches!(decide(&facts), Next::Nothing(_)), "{name}");
        }
        let mut facts = turn_facts(None, Vec::new());
        facts.running = true;
        assert!(matches!(decide(&facts), Next::Nothing(t) if t.contains("runs")));
    }

    #[test]
    fn questions_wait_for_the_cards_and_their_resume() {
        let mut facts = turn_facts(
            Some(turn(TurnStatus::Done, Some("questions"), None)),
            vec![],
        );
        facts.open_cards = 2;
        assert!(matches!(decide(&facts), Next::Nothing(t) if t.contains("2 card")));
        facts.open_cards = 0;
        assert!(matches!(decide(&facts), Next::Nothing(t) if t.contains("resumes")));
        let running = turn_facts(Some(turn(TurnStatus::Running, None, None)), vec![]);
        assert!(matches!(decide(&running), Next::Nothing(_)));
    }

    #[test]
    fn requests_are_served_and_the_session_resumes() {
        let facts = turn_facts(Some(turn(TurnStatus::Done, Some("requests"), None)), vec![]);
        assert_eq!(
            decide(&facts),
            Next::Serve {
                turn: "T1".into(),
                session: "s-1".into()
            }
        );
        let mut refused = facts.clone();
        refused.refusal = Some(Refused::Other("x".into()));
        assert!(is_flag(&decide(&refused), NEEDS_YOU, "x"));
    }

    #[test]
    fn a_result_waits_for_its_end_facts() {
        let facts = turn_facts(Some(turn(TurnStatus::Done, Some("result"), None)), vec![]);
        assert!(matches!(decide(&facts), Next::Nothing(t) if t.contains("end facts")));
    }

    #[test]
    fn a_failed_end_fact_resumes_once_then_needs_you() {
        let mut facts = turn_facts(
            Some(turn(
                TurnStatus::Done,
                Some("result"),
                Some("failed:doc:plan.md"),
            )),
            vec![],
        );
        if let KindFacts::Turn {
            failures, failure, ..
        } = &mut facts.kind
        {
            *failures = 1;
            *failure = Some("the result has no document plan.md".into());
        }
        match decide(&facts) {
            Next::Resume {
                session,
                message,
                extra,
            } => {
                assert_eq!(extra, None);
                assert_eq!(session, "s-1");
                assert!(message.contains("The end fact doc:plan.md does not hold: the result has no document plan.md"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        if let KindFacts::Turn { failures, .. } = &mut facts.kind {
            *failures = 2;
        }
        assert!(is_flag(
            &decide(&facts),
            NEEDS_YOU,
            "doc:plan.md did not hold after a resume"
        ));
    }

    fn set_failures(facts: &mut Facts, n: u32, route: Option<&str>) {
        if let KindFacts::Turn {
            failures,
            failure,
            route: r,
            ..
        } = &mut facts.kind
        {
            *failures = n;
            *failure = Some("what was found".into());
            *r = route.map(str::to_string);
        }
    }

    #[test]
    fn rounds_gives_a_visit_more_turns_for_failed_end_facts() {
        let mut facts = turn_facts(
            Some(turn(
                TurnStatus::Done,
                Some("result"),
                Some("failed:gate:cr:cr.md"),
            )),
            vec![],
        );
        facts.rounds = 3;
        // Two resumes, then needs-you.
        for n in [1, 2] {
            set_failures(&mut facts, n, None);
            assert!(matches!(decide(&facts), Next::Resume { .. }), "failure {n}");
        }
        set_failures(&mut facts, 3, None);
        assert!(is_flag(
            &decide(&facts),
            NEEDS_YOU,
            "the end fact gate:cr:cr.md did not hold after 2 resumes (rounds = 3): what was found"
        ));
        // rounds = 1 allows no resume.
        facts.rounds = 1;
        set_failures(&mut facts, 1, None);
        assert!(is_flag(
            &decide(&facts),
            NEEDS_YOU,
            "rounds = 1 of the step allows no resume"
        ));
        // The default keeps one resume.
        facts.rounds = crate::adapter::DEFAULT_ROUNDS;
        assert!(matches!(decide(&facts), Next::Resume { .. }));
        set_failures(&mut facts, 2, None);
        assert!(is_flag(&decide(&facts), NEEDS_YOU, "after a resume"));
    }

    #[test]
    fn extra_rounds_go_on_while_the_loop_converges() {
        let mut facts = turn_facts(
            Some(turn(
                TurnStatus::Done,
                Some("result"),
                Some("failed:gate:cr:cr.md"),
            )),
            vec![],
        );
        facts.rounds = 2;
        facts.extra_rounds = 2;
        let set_converge = |facts: &mut Facts, why: Option<&str>| {
            if let KindFacts::Turn { converge, .. } = &mut facts.kind {
                *converge = why.map(str::to_string);
            }
        };
        // Within rounds, a plain resume.
        set_failures(&mut facts, 1, None);
        assert!(matches!(decide(&facts), Next::Resume { extra: None, .. }));
        // After rounds, a converging loop gets an extra round with its reason.
        set_failures(&mut facts, 2, None);
        set_converge(
            &mut facts,
            Some("the gate cr failed on 1 item(s), fewer than the 3"),
        );
        match decide(&facts) {
            Next::Resume {
                extra: Some(why), ..
            } => {
                assert!(why.starts_with("extra round 1 of 2 (extra_rounds) after 2 failed turn(s): the gate cr failed on 1"), "{why}");
            }
            other => panic!("{other:?}"),
        }
        set_failures(&mut facts, 3, None);
        assert!(matches!(
            decide(&facts),
            Next::Resume { extra: Some(why), .. } if why.starts_with("extra round 2 of 2")
        ));
        // Each extra round is used.
        set_failures(&mut facts, 4, None);
        assert!(is_flag(
            &decide(&facts),
            NEEDS_YOU,
            "Each of the 2 extra round(s) of extra_rounds is used"
        ));
        // A loop that does not converge gets needs-you as before.
        set_failures(&mut facts, 2, None);
        set_converge(&mut facts, None);
        assert!(is_flag(
            &decide(&facts),
            NEEDS_YOU,
            "The loop does not converge"
        ));
        // With no extra_rounds, the text stays as it was.
        facts.extra_rounds = 0;
        set_converge(&mut facts, Some("fewer"));
        match decide(&facts) {
            Next::Flag { reason, .. } => assert!(!reason.contains("extra_rounds"), "{reason}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_failed_gate_with_a_route_moves_at_once() {
        let mut facts = turn_facts(
            Some(turn(
                TurnStatus::Done,
                Some("result"),
                Some("failed:gate:qa:qa.md"),
            )),
            vec![("git.push".to_string(), OpFact::NotAsked)],
        );
        // The route wins over a resume, over rounds, and over the after verbs.
        for n in [1, 2, 5] {
            set_failures(&mut facts, n, Some("fix-qa"));
            assert_eq!(
                decide(&facts),
                Next::Move {
                    to: "fix-qa".into(),
                    how: "fail gate:qa:qa.md".into()
                },
                "failure {n}"
            );
        }
        set_failures(&mut facts, 1, None);
        assert!(matches!(decide(&facts), Next::Resume { .. }));
    }

    #[test]
    fn a_gate_blocks_only_on_a_blocking_item_of_its_document() {
        let adapter = crate::adapter::Adapter::parse(
            r#"
[[step]]
id = "qa"
kind = "turn"
agent = "tester"
turn = "reader"
expects = ["doc:notes.md", { gate = "qa", doc = "qa.md" }, { gate = "cr" }]
fail = { qa = "fix" }
next = "done"

[[step]]
id = "fix"
kind = "human"
action = "approve-plan"
next = "done"

[[step]]
id = "done"
kind = "end"
"#,
            std::path::Path::new("/a/toy"),
        )
        .unwrap();
        let step = adapter.step("qa").unwrap();
        let issue = |severity: &str| {
            format!("## Issues\n\n### ISSUE-001: The total\n\n- Severity: {severity}\n")
        };
        let docs =
            |text: String| -> BTreeMap<String, String> { [("qa.md".to_string(), text)].into() };
        assert!(gate_blocks(step, "gate:qa:qa.md", &docs(issue("high"))));
        assert!(!gate_blocks(step, "gate:qa:qa.md", &docs(issue("low"))));
        assert!(!gate_blocks(step, "gate:qa:qa.md", &docs(issue("none"))));
        assert!(!gate_blocks(step, "gate:qa:qa.md", &BTreeMap::new()));
        assert!(!gate_blocks(step, "doc:notes.md", &docs(issue("high"))));
        assert!(!gate_blocks(step, "gate:cr:cr.md", &docs(issue("high"))));
        assert_eq!(step.fail["gate:qa:qa.md"], "fix");
    }

    #[test]
    fn a_held_result_requests_each_after_verb_in_order_then_moves() {
        let after = vec![
            ("git.push".to_string(), known(Outcome::Confirmed)),
            ("pr.open".to_string(), OpFact::NotAsked),
        ];
        let facts = turn_facts(
            Some(turn(TurnStatus::Done, Some("result"), Some("held"))),
            after,
        );
        assert_eq!(
            decide(&facts),
            Next::Request {
                list: List::After,
                index: 1
            }
        );
        let done = turn_facts(
            Some(turn(TurnStatus::Done, Some("result"), Some("held"))),
            vec![("git.push".to_string(), known(Outcome::Confirmed))],
        );
        assert_eq!(
            decide(&done),
            Next::Move {
                to: "review".into(),
                how: "next".into()
            }
        );
    }

    #[test]
    fn an_operation_that_cannot_go_on_stops_the_ticket() {
        let held = |outcome: Outcome| {
            decide(&turn_facts(
                Some(turn(TurnStatus::Done, Some("result"), Some("held"))),
                vec![("git.push".to_string(), known(outcome))],
            ))
        };
        assert!(
            matches!(held(Outcome::Waiting { command: "vision approve DEMO-12 git.push abc".into() }), Next::Nothing(t) if t.contains("vision approve"))
        );
        assert!(matches!(held(Outcome::Uncertain), Next::Nothing(t) if t.contains("uncertain")));
        assert!(matches!(held(Outcome::Executing), Next::Nothing(_)));
        assert_eq!(
            held(Outcome::Pending),
            Next::Request {
                list: List::After,
                index: 0
            }
        );
        assert!(is_flag(&held(Outcome::Held), NEEDS_YOU, "held"));
        assert!(is_flag(&held(Outcome::Shadowed), NEEDS_YOU, "shadow"));
        assert!(is_flag(
            &held(Outcome::Refused {
                gate: "secrets".into()
            }),
            NEEDS_YOU,
            "secrets gate: the detail"
        ));
        assert!(is_flag(
            &held(Outcome::Failed),
            NEEDS_YOU,
            "failed: the detail"
        ));
        let bad = decide(&turn_facts(
            Some(turn(TurnStatus::Done, Some("result"), Some("held"))),
            vec![(
                "pr.open".to_string(),
                OpFact::BadArgs("no document pr.md".into()),
            )],
        ));
        assert!(is_flag(&bad, NEEDS_YOU, "no document pr.md"));
    }

    #[test]
    fn a_failed_turn_needs_you_with_its_reason() {
        let facts = turn_facts(Some(turn(TurnStatus::Failed, None, None)), vec![]);
        assert!(is_flag(&decide(&facts), NEEDS_YOU, "the session crashed"));
        let retried = turn_facts(Some(turn(TurnStatus::Retried, None, None)), vec![]);
        assert!(matches!(decide(&retried), Next::Nothing(_)));
    }

    #[test]
    fn one_entry_above_the_cap_needs_you_with_what_is_open() {
        let mut facts = turn_facts(None, Vec::new());
        facts.cap = Some(("review_rounds".into(), 3));
        facts.n = 3;
        assert!(matches!(decide(&facts), Next::Start { .. }));
        facts.n = 4;
        facts.open = vec!["F2: the export loses the header".into()];
        assert!(is_flag(
            &decide(&facts),
            NEEDS_YOU,
            "reached its cap review_rounds = 3: this is entry 4. Open: F2: the export loses the header"
        ));
        facts.skip_cap = true;
        assert!(matches!(decide(&facts), Next::Start { .. }));
    }

    #[test]
    fn the_cap_counts_the_entries_from_the_entry_at_which_its_count_started_again() {
        assert_eq!(cap_count(4, None), 4);
        assert_eq!(cap_count(4, Some(3)), 2);
        assert_eq!(cap_count(4, Some(4)), 1);
        // A start that no entry of the visit reached counts each entry.
        assert_eq!(cap_count(4, Some(5)), 4);
        assert_eq!(cap_count(4, Some(0)), 4);

        // A QA fix sent the ticket back at entry 3: entry 5 is the third of the new count.
        let mut facts = turn_facts(None, Vec::new());
        facts.cap = Some(("review_rounds".into(), 3));
        facts.cap_start = Some(3);
        facts.n = 5;
        assert!(matches!(decide(&facts), Next::Start { .. }));
        facts.n = 6;
        assert!(is_flag(
            &decide(&facts),
            NEEDS_YOU,
            "reached its cap review_rounds = 3: this is entry 4 since the count started again at entry 3, and entry 6 in all. Nothing open is listed"
        ));
        // The text names a start only when it differs from the first entry.
        assert_eq!(
            cap_text("review-lanes", "review_rounds", 3, 4, Some(1), &[]),
            "the step review-lanes reached its cap review_rounds = 3: this is entry 4. Nothing open is listed"
        );
    }

    #[test]
    fn a_wait_step_runs_its_start_verbs_then_moves_on_the_watched_value() {
        let wait = |start: Vec<(String, OpFact)>, watched: Option<&str>, target: Option<&str>| {
            let mut facts = turn_facts(None, Vec::new());
            facts.step = "ci".into();
            facts.next = None;
            facts.kind = KindFacts::Wait {
                start,
                watch: "ci.state".into(),
                watched: watched.map(str::to_string),
                interrupt: None,
                conflict: None,
                target: target.map(str::to_string),
                waits: None,
                limit: None,
                at_limit: None,
                waited: Some(10_000),
                until: None,
            };
            decide(&facts)
        };
        assert_eq!(
            wait(vec![("ci.run".into(), OpFact::NotAsked)], None, None),
            Next::Request {
                list: List::Start,
                index: 0
            }
        );
        let started = vec![("ci.run".to_string(), known(Outcome::Confirmed))];
        assert!(
            matches!(wait(started.clone(), Some("pending"), None), Next::Nothing(t) if t.contains("pending"))
        );
        assert_eq!(
            wait(started, Some("red"), Some("fix-ci")),
            Next::Move {
                to: "fix-ci".into(),
                how: "on red".into()
            }
        );
    }

    #[test]
    fn a_merge_conflict_of_a_start_verb_moves_the_ticket_to_the_conflict_step_and_no_flag_is_set() {
        let wait = |conflict: Option<(&str, &str)>| {
            let mut facts = turn_facts(None, Vec::new());
            facts.step = "deploy-staging".into();
            facts.next = None;
            facts.kind = KindFacts::Wait {
                start: vec![("deploy".to_string(), known(Outcome::Failed))],
                watch: "envs.staging.holds".into(),
                watched: None,
                interrupt: None,
                conflict: conflict.map(|(to, how)| (to.to_string(), how.to_string())),
                target: None,
                waits: Some(vec!["false".into(), "none".into()]),
                limit: Some(60),
                at_limit: None,
                waited: None,
                until: None,
            };
            decide(&facts)
        };
        assert_eq!(
            wait(Some(("merge-staging", "conflict deploy"))),
            Next::Move {
                to: "merge-staging".into(),
                how: "conflict deploy".into()
            }
        );
        // With no conflict route, the failed verb sets the flag as before.
        assert!(
            matches!(wait(None), Next::Flag { reason, .. } if reason.starts_with("deploy failed")),
            "{:?}",
            wait(None)
        );
    }

    #[test]
    fn an_interrupt_of_a_wait_step_moves_the_ticket_before_its_watched_value_counts() {
        let wait = |interrupt: Option<(&str, &str)>, watched: &str, target: Option<&str>| {
            let mut facts = turn_facts(None, Vec::new());
            facts.step = "deployed-staging".into();
            facts.next = None;
            facts.kind = KindFacts::Wait {
                start: vec![("deploy".to_string(), known(Outcome::Confirmed))],
                watch: "envs.staging.deployed".into(),
                watched: Some(watched.into()),
                interrupt: interrupt.map(|(to, how)| (to.to_string(), how.to_string())),
                conflict: None,
                target: target.map(str::to_string),
                waits: Some(vec!["false".into()]),
                limit: Some(60),
                at_limit: None,
                waited: Some(10_000),
                until: None,
            };
            decide(&facts)
        };
        let late = Some(("comments", "interrupt review.state = comments"));
        // A late comment wins over the watched value, over a value that nothing names, and over
        // the limit.
        for (watched, target) in [("true", Some("qa-staging")), ("odd", None), ("false", None)] {
            assert_eq!(
                wait(late, watched, target),
                Next::Move {
                    to: "comments".into(),
                    how: "interrupt review.state = comments".into()
                },
                "{watched}"
            );
        }
        // No interrupt fired: the watch decides as before.
        assert_eq!(
            wait(None, "true", Some("qa-staging")),
            Next::Move {
                to: "qa-staging".into(),
                how: "on true".into()
            }
        );
        assert!(matches!(wait(None, "false", None), Next::Flag { .. }));
    }

    #[test]
    fn a_wait_step_before_its_time_runs_no_start_verb_and_no_watch() {
        let mut facts = turn_facts(None, Vec::new());
        facts.step = "regression".into();
        facts.next = None;
        let wait =
            |until: Option<&str>, watched: Option<&str>, target: Option<&str>| KindFacts::Wait {
                start: vec![("ci.run".to_string(), OpFact::NotAsked)],
                watch: "tracker_status".into(),
                watched: watched.map(str::to_string),
                interrupt: None,
                conflict: None,
                target: target.map(str::to_string),
                waits: Some(vec!["none".into()]),
                limit: Some(60),
                at_limit: None,
                waited: Some(10_000),
                until: until.map(str::to_string),
            };
        facts.kind = wait(Some("09:00"), Some("odd"), Some("done"));
        assert!(
            matches!(decide(&facts), Next::Nothing(t) if t.contains("waits until 09:00")),
            "nothing runs before the time, whatever the facts say"
        );
        facts.kind = wait(None, None, None);
        assert_eq!(
            decide(&facts),
            Next::Request {
                list: List::Start,
                index: 0
            },
            "from the time on, the start verbs run"
        );
    }

    #[test]
    fn a_wait_step_flags_a_value_that_nothing_names_and_a_visit_above_its_limit() {
        let wait = |watched: Option<&str>,
                    waits: Option<&[&str]>,
                    limit: Option<u64>,
                    waited: Option<i64>| {
            let mut facts = turn_facts(None, Vec::new());
            facts.step = "ci".into();
            facts.next = None;
            facts.kind = KindFacts::Wait {
                start: vec![("ci.run".to_string(), known(Outcome::Confirmed))],
                watch: "ci.state".into(),
                watched: watched.map(str::to_string),
                interrupt: None,
                conflict: None,
                target: None,
                waits: waits.map(|w| w.iter().map(|v| v.to_string()).collect()),
                limit,
                at_limit: None,
                waited,
                until: None,
            };
            decide(&facts)
        };
        let pending: &[&str] = &["pending", "none"];
        assert!(matches!(
            wait(Some("pending"), Some(pending), None, Some(5)),
            Next::Nothing(_)
        ));
        assert!(is_flag(
            &wait(Some("skipped"), Some(pending), None, Some(5)),
            NEEDS_YOU,
            "its value `skipped` is in neither on nor wait"
        ));
        assert!(
            matches!(wait(Some("skipped"), None, None, Some(5)), Next::Nothing(_)),
            "with no wait key, each value waits, as before"
        );
        assert!(
            matches!(wait(None, Some(pending), None, None), Next::Nothing(_)),
            "not observed yet"
        );
        assert!(matches!(
            wait(Some("pending"), Some(pending), Some(60), Some(60)),
            Next::Nothing(_)
        ));
        assert!(is_flag(
            &wait(Some("pending"), Some(pending), Some(60), Some(61)),
            NEEDS_YOU,
            "watched ci.state for 61 s, above its limit of 60 s. The last value: pending"
        ));
        assert!(is_flag(
            &wait(None, None, Some(60), Some(61)),
            NEEDS_YOU,
            "The last value: not observed yet"
        ));
        assert!(
            matches!(wait(None, None, Some(60), None), Next::Nothing(_)),
            "the clock has not started"
        );
    }

    #[test]
    fn a_wait_step_past_its_limit_reads_its_at_limit_path_before_the_flag() {
        let wait = |at_limit: Option<AtLimit>, waited: i64| {
            let mut facts = turn_facts(None, Vec::new());
            facts.step = "deployed-staging".into();
            facts.next = None;
            facts.kind = KindFacts::Wait {
                start: Vec::new(),
                watch: "envs.staging.deployed".into(),
                watched: Some("false".into()),
                interrupt: None,
                conflict: None,
                target: None,
                waits: Some(vec!["false".into()]),
                limit: Some(60),
                at_limit,
                waited: Some(waited),
                until: None,
            };
            decide(&facts)
        };
        let running = |value: Option<&str>, target: Option<&str>| {
            Some(AtLimit {
                path: "envs.staging.running".into(),
                value: value.map(str::to_string),
                target: target.map(str::to_string),
            })
        };
        // Before the limit, the second path does not count, also when `on` names its value.
        assert!(matches!(
            wait(running(Some("true"), Some("qa-staging")), 60),
            Next::Nothing(_)
        ));
        // Past the limit, a value that `on` names moves the ticket instead of the flag.
        assert_eq!(
            wait(running(Some("true"), Some("qa-staging")), 61),
            Next::Move {
                to: "qa-staging".into(),
                how: "at_limit envs.staging.running = true".into()
            }
        );
        // Another value sets the late flag, and the reason names it and says that the step
        // keeps watching.
        let late = |next: Next| match next {
            Next::Late { reason } => reason,
            other => panic!("a late flag: {other:?}"),
        };
        let reason = late(wait(running(Some("false"), None), 61));
        assert_eq!(
            reason,
            format!("the step deployed-staging watched envs.staging.deployed for 61 s, above its limit of 60 s. The last value: false. At the limit, envs.staging.running was false. {LATE_SENTENCE}")
        );
        assert!(is_late(&reason));
        assert!(late(wait(running(None, None), 61)).contains(
            "At the limit, envs.staging.running was not observed yet. The step keeps watching"
        ));
        // With no at_limit, the flag is the usual one, and its reason stays as it was.
        let Next::Flag { reason, .. } = wait(None, 61) else {
            panic!("a flag")
        };
        assert!(reason.ends_with("The last value: false"), "{reason}");
        assert!(!is_late(&reason));
    }

    #[test]
    fn a_late_wait_moves_on_a_value_of_watch_or_of_at_limit_and_on_nothing_else() {
        let late = |watched: &str, target: Option<&str>, running: &str, at: Option<&str>| {
            let mut facts = turn_facts(None, Vec::new());
            facts.step = "deployed-staging".into();
            facts.flags = vec![NEEDS_YOU.into()];
            facts.kind = KindFacts::Wait {
                start: Vec::new(),
                watch: "envs.staging.deployed".into(),
                watched: Some(watched.into()),
                interrupt: Some((
                    "comments".into(),
                    "interrupt review.state = comments".into(),
                )),
                conflict: None,
                target: target.map(str::to_string),
                waits: Some(vec!["false".into()]),
                limit: Some(60),
                at_limit: Some(AtLimit {
                    path: "envs.staging.running".into(),
                    value: Some(running.into()),
                    target: at.map(str::to_string),
                }),
                waited: Some(7200),
                until: None,
            };
            facts
        };
        // The flag still stops `decide`: only the tick of a late flag reads `late_move`.
        let facts = late("true", Some("qa-staging"), "false", None);
        assert!(matches!(decide(&facts), Next::Nothing(_)));
        assert_eq!(
            late_move(&facts),
            Some(("qa-staging".into(), "on true".into()))
        );
        assert_eq!(
            late_move(&late("false", None, "true", Some("qa-staging"))),
            Some((
                "qa-staging".into(),
                "at_limit envs.staging.running = true".into()
            ))
        );
        // The interrupt of the look and the long wait change nothing.
        assert_eq!(late_move(&late("false", None, "false", None)), None);
        // Another kind of step never moves this way.
        assert_eq!(late_move(&turn_facts(None, Vec::new())), None);
    }

    #[test]
    fn a_turn_step_with_on_moves_by_the_kept_findings_of_its_turn() {
        let on: BTreeMap<String, String> = [
            ("findings".to_string(), "fix-qa".to_string()),
            ("none".to_string(), "ready".to_string()),
        ]
        .into();
        let found = findings_branch(&on, 2).unwrap();
        assert_eq!(
            (found.to.as_str(), found.how.as_str()),
            ("fix-qa", "on findings")
        );
        let none = findings_branch(&on, 0).unwrap();
        assert_eq!((none.to.as_str(), none.how.as_str()), ("ready", "on none"));
        assert_eq!(findings_branch(&BTreeMap::new(), 1), None);
        let mut facts = turn_facts(
            Some(turn(TurnStatus::Done, Some("result"), Some("held"))),
            vec![("git.push".to_string(), known(Outcome::Confirmed))],
        );
        facts.next = None;
        facts.branch = Some(found);
        assert_eq!(
            decide(&facts),
            Next::Move {
                to: "fix-qa".into(),
                how: "on findings".into()
            }
        );
        // The after verbs run first.
        if let KindFacts::Turn { after, .. } = &mut facts.kind {
            after[0].1 = OpFact::NotAsked;
        }
        assert_eq!(
            decide(&facts),
            Next::Request {
                list: List::After,
                index: 0
            }
        );
    }

    /// The facts of the act step `open-pr` with these entries of `run`, and `ci` as its next.
    fn act_facts(run: Vec<(String, OpFact)>) -> Facts {
        let mut facts = turn_facts(None, Vec::new());
        facts.step = "open-pr".into();
        facts.next = Some("ci".into());
        facts.kind = KindFacts::Act { run };
        facts
    }

    #[test]
    fn an_act_step_requests_each_verb_of_run_in_order_then_moves() {
        let run = |push: OpFact, open: OpFact| {
            decide(&act_facts(vec![
                ("git.push".to_string(), push),
                ("pr.open".to_string(), open),
            ]))
        };
        let confirmed = || known(Outcome::Confirmed);
        assert_eq!(
            run(OpFact::NotAsked, OpFact::NotAsked),
            Next::Request {
                list: List::Run,
                index: 0
            }
        );
        assert_eq!(
            run(known(Outcome::Pending), OpFact::NotAsked),
            Next::Request {
                list: List::Run,
                index: 0
            },
            "a pending verb is judged again in the mode of now"
        );
        assert_eq!(
            run(confirmed(), OpFact::NotAsked),
            Next::Request {
                list: List::Run,
                index: 1
            }
        );
        assert_eq!(
            run(confirmed(), confirmed()),
            Next::Move {
                to: "ci".into(),
                how: "next".into()
            }
        );
        // A verb that waits for the person, runs, or is uncertain holds the ticket.
        assert!(matches!(
            run(confirmed(), known(Outcome::Waiting { command: "vision approve DEMO-12 pr.open abc".into() })),
            Next::Nothing(t) if t.contains("pr.open waits for the approval: vision approve DEMO-12 pr.open abc")
        ));
        assert!(
            matches!(run(known(Outcome::Executing), OpFact::NotAsked), Next::Nothing(t) if t == "git.push runs")
        );
        assert!(
            matches!(run(known(Outcome::Uncertain), OpFact::NotAsked), Next::Nothing(t) if t.contains("uncertain"))
        );
        // A mode, a gate, a failure, or a missing document stops the ticket with the reason of
        // an `after` verb.
        assert!(is_flag(
            &run(confirmed(), known(Outcome::Held)),
            NEEDS_YOU,
            "pr.open is held: the detail"
        ));
        assert!(is_flag(
            &run(confirmed(), known(Outcome::Shadowed)),
            NEEDS_YOU,
            "pr.open is in the mode shadow: the detail"
        ));
        assert!(is_flag(
            &run(
                known(Outcome::Refused {
                    gate: "secrets".into()
                }),
                OpFact::NotAsked
            ),
            NEEDS_YOU,
            "git.push was refused by the secrets gate: the detail"
        ));
        assert!(is_flag(
            &run(confirmed(), known(Outcome::Failed)),
            NEEDS_YOU,
            "pr.open failed: the detail"
        ));
        assert!(is_flag(
            &run(
                confirmed(),
                OpFact::BadArgs(
                    "pr.open: an argument names the document pr.md, which the ticket folder does not have".into()
                )
            ),
            NEEDS_YOU,
            "the document pr.md"
        ));
        // The same facts in the `after` list of a turn that held give the same answers.
        let after = decide(&turn_facts(
            Some(turn(TurnStatus::Done, Some("result"), Some("held"))),
            vec![
                ("git.push".to_string(), confirmed()),
                ("pr.open".to_string(), known(Outcome::Failed)),
            ],
        ));
        assert_eq!(after, run(confirmed(), known(Outcome::Failed)));
        // A step whose next is missing cannot move.
        let mut facts = act_facts(vec![("git.push".to_string(), confirmed())]);
        facts.next = None;
        assert!(is_flag(&decide(&facts), NEEDS_YOU, "has no next step"));
    }

    #[test]
    fn an_act_step_above_its_cap_runs_no_verb() {
        let mut facts = act_facts(vec![("git.push".to_string(), OpFact::NotAsked)]);
        facts.cap = Some(("2".into(), 2));
        facts.n = 2;
        assert!(matches!(decide(&facts), Next::Request { .. }));
        facts.n = 3;
        assert!(is_flag(
            &decide(&facts),
            NEEDS_YOU,
            "the step open-pr reached its cap 2 = 2: this is entry 3. Nothing open is listed"
        ));
        // Each verb of an earlier visit at the same commit is confirmed: the cap still holds.
        facts.kind = KindFacts::Act {
            run: vec![("git.push".to_string(), known(Outcome::Confirmed))],
        };
        assert!(is_flag(&decide(&facts), NEEDS_YOU, "reached its cap"));
        // The person lets it go on with vision retry, which does not count as an entry.
        facts.skip_cap = true;
        assert!(matches!(decide(&facts), Next::Move { .. }));
        // A flag or a running turn starts nothing, as for each kind of step.
        let mut flagged = act_facts(vec![("git.push".to_string(), OpFact::NotAsked)]);
        flagged.flags = vec![NEEDS_YOU.into()];
        assert!(matches!(decide(&flagged), Next::Nothing(_)));
    }

    #[test]
    fn a_verb_whose_branch_moved_moves_the_ticket_to_the_moved_step_and_no_flag_is_set() {
        let moved = || {
            Some(Branch {
                to: "deployed".into(),
                how: "moved deploy.fix".into(),
                detail: None,
            })
        };
        let to_deployed = Next::Move {
            to: "deployed".into(),
            how: "moved deploy.fix".into(),
        };
        // An act step: the failed verb of `run` moves the ticket.
        let mut act = act_facts(vec![("deploy.fix".to_string(), known(Outcome::Failed))]);
        act.moved = moved();
        assert_eq!(decide(&act), to_deployed);
        // With no moved route, the failed verb sets the flag as before.
        act.moved = None;
        assert!(is_flag(
            &decide(&act),
            NEEDS_YOU,
            "deploy.fix failed: the detail"
        ));
        // A turn step whose turn held: the failed verb of `after` moves the ticket.
        let held = turn(TurnStatus::Done, Some("result"), Some("held"));
        let mut turn_step = turn_facts(
            Some(held),
            vec![("deploy.merge".to_string(), known(Outcome::Failed))],
        );
        turn_step.moved = moved();
        assert_eq!(decide(&turn_step), to_deployed);
        // The cap of an act step and a flag still win: the move comes only from a visit that
        // may run its verbs.
        act.moved = moved();
        act.cap = Some(("2".into(), 2));
        act.n = 3;
        assert!(is_flag(&decide(&act), NEEDS_YOU, "reached its cap"));
        let mut flagged = act_facts(vec![("deploy.fix".to_string(), known(Outcome::Failed))]);
        flagged.moved = moved();
        flagged.flags = vec![NEEDS_YOU.into()];
        assert!(matches!(decide(&flagged), Next::Nothing(_)));
    }

    #[test]
    fn a_human_step_waits_for_its_command() {
        let mut facts = turn_facts(None, Vec::new());
        facts.step = "plan-ready".into();
        facts.next = Some("build".into());
        facts.kind = KindFacts::Human {
            action: "approve-plan".into(),
            done: false,
        };
        assert!(matches!(decide(&facts), Next::Nothing(t) if t.contains("vision approve-plan")));
        facts.kind = KindFacts::Human {
            action: "approve-plan".into(),
            done: true,
        };
        assert_eq!(
            decide(&facts),
            Next::Move {
                to: "build".into(),
                how: "next".into()
            }
        );
    }

    #[test]
    fn the_end_step_finishes_once() {
        let mut facts = turn_facts(None, Vec::new());
        facts.kind = KindFacts::End { finished: false };
        assert_eq!(decide(&facts), Next::Finish);
        facts.kind = KindFacts::End { finished: true };
        assert!(matches!(decide(&facts), Next::Nothing(_)));
    }

    #[test]
    fn a_job_step_runs_its_job_and_moves_when_it_passes() {
        let mut facts = turn_facts(None, Vec::new());
        facts.kind = KindFacts::Job {
            passed: None,
            running: None,
            detail: String::new(),
            fail: None,
            after: vec![],
        };
        assert_eq!(decide(&facts), Next::RunJob);
        // While its run is in the background, the step waits and asks for no second run.
        facts.kind = KindFacts::Job {
            passed: None,
            running: Some("the job proof runs".into()),
            detail: String::new(),
            fail: None,
            after: vec![],
        };
        assert_eq!(decide(&facts), Next::Nothing("the job proof runs".into()));
        facts.kind = KindFacts::Job {
            passed: Some(false),
            running: None,
            detail: "two tests fail".into(),
            fail: None,
            after: vec![],
        };
        assert!(is_flag(&decide(&facts), NEEDS_YOU, "two tests fail"));
        // With `fail`, the failed job sends the ticket to the turn that repairs the work.
        facts.kind = KindFacts::Job {
            passed: Some(false),
            running: None,
            detail: "two tests fail".into(),
            fail: Some(Branch {
                to: "merge".into(),
                how: "fail job:lint".into(),
                detail: None,
            }),
            after: vec![],
        };
        assert_eq!(
            decide(&facts),
            Next::Move {
                to: "merge".into(),
                how: "fail job:lint".into()
            }
        );
        let message = repair_message("push", "lint", "two tests fail", &["lint.txt".to_string()]);
        for part in [
            "do not start it again",
            "the job lint of the step push did not pass on it: two tests fail. Read its documents: .vision/lint.txt. Fix the cause",
        ] {
            assert!(message.contains(part), "{message}");
        }
        facts.kind = KindFacts::Job {
            passed: Some(true),
            running: None,
            detail: String::new(),
            fail: None,
            after: vec![],
        };
        assert!(matches!(decide(&facts), Next::Move { .. }));
    }

    fn inputs() -> FactInputs {
        FactInputs {
            docs: [("pr.md".to_string(), "Add subtract\n\nBody".to_string())].into(),
            head: Some("b".repeat(40)),
            base: Some("a".repeat(40)),
            ..FactInputs::default()
        }
    }

    #[test]
    fn each_end_fact_is_tested_and_the_jobs_come_last() {
        let expects: Vec<Expect> = ["commits", "clean", "doc:pr.md", "job:proof"]
            .iter()
            .map(|t| Expect::parse(t).unwrap())
            .collect();
        let mut i = inputs();
        assert_eq!(check_end_facts(&expects, &i), Check::RunJob("proof".into()));
        i.jobs.insert("proof".into(), JobFact::Running);
        assert_eq!(check_end_facts(&expects, &i), Check::Waits("proof".into()));
        i.jobs.insert("proof".into(), JobFact::Passed);
        assert_eq!(check_end_facts(&expects, &i), Check::Held);
        i.jobs
            .insert("proof".into(), JobFact::Failed("the tests fail".into()));
        assert!(
            matches!(check_end_facts(&expects, &i), Check::Failed { fact, found } if fact == "job:proof" && found.contains("the tests fail"))
        );
        i.dirty = vec![" M calc.py".into()];
        assert!(
            matches!(check_end_facts(&expects, &i), Check::Failed { fact, found } if fact == "clean" && found.contains("M calc.py"))
        );
        i.base = i.head.clone();
        assert!(
            matches!(check_end_facts(&expects, &i), Check::Failed { fact, .. } if fact == "commits")
        );
        let mut docs = inputs();
        docs.docs.insert("pr.md".into(), "  \n".into());
        assert!(
            matches!(check_end_facts(&[Expect::Doc("pr.md".into())], &docs), Check::Failed { found, .. } if found.contains("empty"))
        );
        docs.docs.clear();
        assert!(
            matches!(check_end_facts(&[Expect::Doc("pr.md".into())], &docs), Check::Failed { found, .. } if found.contains("no document pr.md"))
        );
        // A document that only pointed to a file gets its own text, so that the agent knows
        // what to change.
        docs.pointers.insert("pr.md".into());
        assert!(
            matches!(check_end_facts(&[Expect::Doc("pr.md".into())], &docs), Check::Failed { found, .. } if found.contains("only points to a file") && found.contains("full text of pr.md"))
        );
        let human = Expect::Human("approve-plan".into());
        assert!(matches!(
            check_end_facts(std::slice::from_ref(&human), &docs),
            Check::Failed { .. }
        ));
        docs.human.insert("approve-plan".into());
        assert_eq!(check_end_facts(&[human], &docs), Check::Held);
    }

    #[test]
    fn a_gate_is_an_end_fact_that_reads_its_document() {
        let gate = Expect::Gate(crate::adapter::Gate {
            doc: "cr.md".into(),
            rule: crate::adapter::GateRule::Cr { net_max: 4.0 },
        });
        let expects = [gate, Expect::Job("proof".into())];
        let mut i = inputs();
        assert!(
            matches!(check_end_facts(&expects, &i), Check::Failed { fact, found } if fact == "gate:cr:cr.md" && found == "the result has no document cr.md")
        );
        i.docs.insert("cr.md".into(), " \n".into());
        assert!(
            matches!(check_end_facts(&expects, &i), Check::Failed { found, .. } if found.contains("cr.md of the result is empty"))
        );
        i.docs.insert(
            "cr.md".into(),
            "1. [MAJOR][BLOCKING] app/a.rb:3\n   A text.\n   Net: +12\n".into(),
        );
        let check = check_end_facts(&expects, &i);
        assert!(
            matches!(&check, Check::Failed { fact, found } if fact == "gate:cr:cr.md" && found.contains("finding 1 `1. [MAJOR][BLOCKING] app/a.rb:3` with Net +12")),
            "{check:?}"
        );
        // The message of the resume lists what failed.
        if let Check::Failed { fact, found } = &check {
            let message = resume_message(fact, found);
            assert!(
                message.contains("Net +12 (tagged BLOCKING, Net above +4)"),
                "{message}"
            );
        }
        i.docs.insert(
            "cr.md".into(),
            "1. [NIT][FOLLOW-UP] app/a.rb:3\n   A text.\n   Net: +1\n".into(),
        );
        assert_eq!(check_end_facts(&expects, &i), Check::RunJob("proof".into()));
    }

    const ADAPTER: &str = r#"
[[step]]
id = "ci"
kind = "wait"
watch = "ci.state"
on = { green = "ready", red = "fix" }

[[step]]
id = "fix"
kind = "human"
action = "approve-plan"
next = "ci"

[[step]]
id = "ready"
kind = "wait"
watch = "pr.draft"
on = { "false" = "done" }

[[step]]
id = "done"
kind = "end"
"#;

    #[test]
    fn the_ci_check_comes_from_the_two_end_states_of_the_ci_facts() {
        let adapter =
            crate::adapter::Adapter::parse(ADAPTER, std::path::Path::new("/a/toy")).unwrap();
        let ci = adapter.step("ci").unwrap();
        assert_eq!(ci_result("red"), Some("red"));
        assert_eq!(ci_result("green"), Some("green"));
        assert_eq!(ci_result("pending"), None, "it still runs");
        assert_eq!(ci_result("none"), None, "no run at this commit");
        assert_eq!(wait_target(&ci.on, Some("red")).as_deref(), Some("fix"));
        assert_eq!(wait_target(&ci.on, Some("pending")), None);
        assert_eq!(wait_target(&ci.on, None), None);
    }

    fn merge() -> Merge {
        Merge {
            entry: "git.push".into(),
            detail: "the remote has 1 commit that the clone does not have".into(),
            documents: vec!["push-merge.md".into()],
        }
    }

    /// The facts of a held turn whose push failed on commits of the remote for the agent.
    fn merge_facts() -> Facts {
        let held = turn(TurnStatus::Done, Some("result"), Some("held"));
        let mut facts = turn_facts(
            Some(held),
            vec![("git.push".to_string(), known(Outcome::Failed))],
        );
        if let KindFacts::Turn { merge: m, .. } = &mut facts.kind {
            *m = Some(merge());
        }
        facts
    }

    #[test]
    fn a_push_that_found_commits_of_the_remote_resumes_the_agent_to_merge_them() {
        assert_eq!(
            decide(&merge_facts()),
            Next::Merge {
                session: "s-1".into(),
                merge: merge(),
            }
        );
        let text = merge_message(&merge());
        for part in [
            "git.push failed after it: the remote has 1 commit",
            "Read .vision/push-merge.md",
            "commit the merge",
            "Do not push, rebase, reset, or force",
            "end the turn with the kind result again",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        // With no merge fact, the same failure flags the ticket, as before.
        let mut plain = merge_facts();
        if let KindFacts::Turn { merge: m, .. } = &mut plain.kind {
            *m = None;
        }
        assert!(is_flag(&decide(&plain), NEEDS_YOU, "git.push failed"));
    }

    #[test]
    fn a_merge_with_no_session_or_a_refusal_does_not_resume() {
        let mut refused = merge_facts();
        refused.refusal = Some(Refused::Other("refused by budget.week".into()));
        assert!(is_flag(&decide(&refused), NEEDS_YOU, "budget.week"));
        let mut lost = merge_facts();
        if let KindFacts::Turn { last: Some(t), .. } = &mut lost.kind {
            t.session = None;
        }
        assert!(is_flag(
            &decide(&lost),
            NEEDS_YOU,
            "has no session to resume for the merge"
        ));
    }
}
