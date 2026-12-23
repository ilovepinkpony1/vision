//! The words of the timeline of a ticket: each line of the ledger (a turn that started or
//! ended, a card and its answer, an operation, a flag, an action or a message of the person)
//! as who did it, a short word, a plain text, and its kind for the tabs of the activity. The
//! activity feed and the log pager both use them. The text is data from the ledger: the view
//! takes each control character out before it reaches a cell.

use serde_json::Value;

use super::feed::{filter_of, Filter, Origin};
use super::model::Hue;
use crate::pipeline::commands::LogEntry;

/// One line of the timeline in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
    /// An agent, `you`, `judge`, `memory`, or `vision`.
    pub who: String,
    /// The word of the activity feed, such as `turn` or `you`.
    pub word: String,
    pub hue: Hue,
    /// The word of the column WHAT of the log, such as `started` or `approve`.
    pub what: String,
    pub text: String,
    /// The turn of the line, for Enter in the log.
    pub turn: Option<String>,
    /// The kind of the line, for the tabs of the activity.
    pub filter: Filter,
}

fn s<'a>(detail: &'a Value, key: &str) -> Option<&'a str> {
    detail.get(key).and_then(Value::as_str)
}

/// The principles that a use of the Judge names, such as `P-001`.
fn principles_of(detail: &Value) -> Vec<String> {
    detail
        .get("principles")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// True for a line of the timeline that the activity shows: each line, except a use of the
/// Judge that names no principle. The log keeps each line.
pub fn in_feed(entry: &LogEntry) -> bool {
    !(entry.source == "event"
        && entry.kind == "judge-uses"
        && principles_of(&entry.detail).is_empty())
}

/// The color of who did it.
pub fn who_hue(who: &str) -> Hue {
    match who {
        "you" | "user" => Hue::Primary,
        "vision" | "tick" | "executor" => Hue::Dim,
        "memory" => Hue::Ok,
        agent => Hue::Agent(agent.to_string()),
    }
}

/// The words of one line of the timeline.
/// True when a line of the ledger names the step `step`: a turn or a visit of the step, a
/// retry of it, or a move from it or to it.
pub fn names_step(entry: &LogEntry, step: &str) -> bool {
    ["step", "from", "to"]
        .iter()
        .any(|key| s(&entry.detail, key) == Some(step))
}

pub fn moment(entry: &LogEntry) -> Moment {
    let mut m = words(entry);
    m.filter = filter_of(Origin::Ledger(entry));
    m
}

fn words(entry: &LogEntry) -> Moment {
    let d = &entry.detail;
    let make = |who: &str, word: &str, hue: Hue, what: &str, text: String| Moment {
        who: who.to_string(),
        word: word.to_string(),
        hue,
        what: what.to_string(),
        text,
        turn: None,
        filter: Filter::All,
    };
    match entry.source.as_str() {
        "turn" => {
            let agent = if entry.who.is_empty() {
                "agent"
            } else {
                entry.who.as_str()
            };
            let step = s(d, "step").unwrap_or("-");
            let mut m = if entry.kind == "started" {
                let model = match (s(d, "model"), s(d, "effort")) {
                    (Some(m), Some(e)) => format!(" · {m} {e}"),
                    (Some(m), None) => format!(" · {m}"),
                    _ => String::new(),
                };
                let resumes = if d.get("resumes").and_then(Value::as_bool) == Some(true) {
                    ", in its last session"
                } else {
                    ""
                };
                make(
                    agent,
                    if agent == "judge" { "judge" } else { "turn" },
                    if agent == "judge" {
                        Hue::Agent("judge".into())
                    } else {
                        Hue::Primary
                    },
                    "started",
                    format!("{agent} starts a turn at the step {step}{resumes}{model}"),
                )
            } else {
                make(
                    agent,
                    if agent == "judge" { "judge" } else { "turn" },
                    if agent == "judge" {
                        Hue::Agent("judge".into())
                    } else {
                        Hue::Primary
                    },
                    "ended",
                    format!("the turn of {agent} ended: {}", turn_end(d)),
                )
            };
            m.turn = entry.id.clone();
            m
        }
        "card" => card(entry, d),
        "operation" => {
            let verb = s(d, "verb").unwrap_or("?");
            let head = s(d, "head").unwrap_or("");
            let outcome = s(d, "outcome").unwrap_or(entry.kind.as_str());
            let detail = s(d, "detail").filter(|t| !t.is_empty());
            let at = if head.is_empty() {
                String::new()
            } else {
                format!(" at {head}")
            };
            make(
                "vision",
                "write",
                Hue::Accent,
                "write",
                match detail {
                    Some(text) => format!("{verb}{at} is {outcome}: {text}"),
                    None => format!("{verb}{at} is {outcome}"),
                },
            )
        }
        _ => event(entry, d),
    }
}

/// The end of a turn in words: its status, its reason, its cost, and its end facts.
fn turn_end(d: &Value) -> String {
    let status = s(d, "status").unwrap_or("?");
    let reason = s(d, "reason").unwrap_or("?");
    let mut text = match (status, reason) {
        ("done", "result") => "it gave its result".to_string(),
        ("retried", r) => format!("it stopped ({r}), so Vision resumes it"),
        ("failed", r) => format!("it failed ({r})"),
        (st, r) => format!("{st} ({r})"),
    };
    if let Some(cost) = d.get("cost").and_then(Value::as_f64) {
        text.push_str(&format!(" · {}", crate::pipeline::money(cost)));
    }
    match s(d, "end_fact") {
        Some("held") => text.push_str(" · its end facts held"),
        Some(fact) => {
            let fact = fact.strip_prefix("failed:").unwrap_or(fact);
            text.push_str(&format!(" · the end fact {fact} did not hold"));
        }
        None => {}
    }
    text
}

fn card(entry: &LogEntry, d: &Value) -> Moment {
    let asked_by = if entry.who.is_empty() {
        "agent".to_string()
    } else {
        entry.who.clone()
    };
    let question = s(d, "question").unwrap_or("").to_string();
    if entry.kind == "asked" {
        return Moment {
            who: asked_by,
            word: "asks".into(),
            hue: Hue::Warn,
            what: "asks".into(),
            text: question,
            turn: None,
            filter: Filter::All,
        };
    }
    let answer = s(d, "answer").unwrap_or("").to_string();
    let (who, word, hue, text) = match (s(d, "outcome"), s(d, "basis"), entry.kind.as_str()) {
        (_, _, "needless") => (
            "you",
            "you",
            Hue::Primary,
            format!("marked a question as needless: {question}"),
        ),
        (Some("answer"), Some("decision" | "principle"), _) => (
            "memory",
            "memo",
            Hue::Ok,
            format!("answered from the memory: {answer}"),
        ),
        (Some("answer"), _, "answered") => (
            "judge",
            "judge",
            Hue::Agent("judge".into()),
            format!("answered alone: {answer}"),
        ),
        (Some("propose" | "ask"), _, "answered") => {
            ("you", "you", Hue::Primary, format!("answered: {answer}"))
        }
        (Some("propose"), _, _) => (
            "judge",
            "judge",
            Hue::Agent("judge".into()),
            format!("is not sure, so it proposes an answer to you: {question}"),
        ),
        (Some("ask"), _, _) => (
            "judge",
            "judge",
            Hue::Agent("judge".into()),
            format!("sends a question to you: {question}"),
        ),
        _ => ("judge", "judge", Hue::Agent("judge".into()), question),
    };
    Moment {
        who: who.into(),
        word: word.into(),
        hue,
        what: entry.kind.clone(),
        text,
        turn: None,
        filter: Filter::All,
    }
}

fn event(entry: &LogEntry, d: &Value) -> Moment {
    let you = entry.who == "user";
    let who = if you { "you" } else { "vision" };
    let kind = entry.kind.as_str();
    let n = |key: &str| d.get(key).and_then(Value::as_u64).unwrap_or(0);
    let (word, hue, text) = match kind {
        "take" => ("you", Hue::Primary, "took the ticket".to_string()),
        "stop" => ("you", Hue::Primary, "stopped the ticket".to_string()),
        "remove" => (
            "you",
            Hue::Primary,
            "removed the ticket from the list".to_string(),
        ),
        // The tick starts a step again after a repair of the Mechanic, or after a login stop
        // when a Claude turn works again.
        "retry" => {
            let step = s(d, "step").unwrap_or("of the ticket");
            match s(d, "by") {
                Some(crate::login::LOGIN) if !you => (
                    "vision",
                    Hue::Info,
                    format!("started the step {step} again, because the Claude login works again"),
                ),
                Some(crate::mechanic::MECHANIC) if !you => (
                    "vision",
                    Hue::Info,
                    format!("started the step {step} again after the Mechanic repaired the tools"),
                ),
                _ => (
                    "you",
                    Hue::Primary,
                    format!("started the step {step} again"),
                ),
            }
        }
        crate::pipeline::commands::MOVE if d.get("corrected").is_some() => (
            "vision",
            Hue::Primary,
            format!(
                "took the ticket back from {} to {} after your correction",
                s(d, "from").unwrap_or("?"),
                s(d, "to").unwrap_or("?")
            ),
        ),
        crate::pipeline::commands::MOVE => (
            "you",
            Hue::Primary,
            format!(
                "moved the ticket from {} to {}",
                s(d, "from").unwrap_or("?"),
                s(d, "to").unwrap_or("?")
            ),
        ),
        "pause" => (
            "you",
            Hue::Primary,
            "took over the session, so the ticket is paused".to_string(),
        ),
        crate::pipeline::resume::RESUMED => (
            "you",
            Hue::Primary,
            crate::pipeline::resume::resumed_words(d),
        ),
        "human" => match s(d, "action") {
            Some("approve-plan") => ("you", Hue::Primary, "approved the plan".to_string()),
            Some(action) => ("you", Hue::Primary, format!("did {action}")),
            None => ("you", Hue::Primary, "acted".to_string()),
        },
        "card-answered" => ("you", Hue::Primary, "answered a question".to_string()),
        "card-needless" => (
            "you",
            Hue::Primary,
            "marked a question as needless".to_string(),
        ),
        "correct" => ("you", Hue::Primary, "corrected an answer".to_string()),
        // A message of the person in its own words, on one line.
        "told" => (
            "you",
            Hue::Primary,
            format!(
                "told {}: {}",
                crate::pipeline::commands::told_to(d),
                s(d, "text")
                    .unwrap_or("")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        ),
        "step" => (
            "step",
            Hue::Info,
            format!(
                "moves from {} to {}",
                s(d, "from").unwrap_or("?"),
                s(d, "to").unwrap_or("?")
            ),
        ),
        "visit" => (
            "step",
            Hue::Info,
            format!("enters the step {}", s(d, "step").unwrap_or("?")),
        ),
        "flag" => {
            let reason = s(d, "reason").unwrap_or("");
            let text = match s(d, "flag") {
                Some("needs-you") => format!("stops and needs you: {reason}"),
                Some("waits-for-limit") => format!("waits for the limit: {reason}"),
                Some(other) => format!("sets the flag {other}: {reason}"),
                None => reason.to_string(),
            };
            ("flag", Hue::Warn, text)
        }
        "flag-cleared" => (
            "flag",
            Hue::Info,
            "the limit allows a turn again".to_string(),
        ),
        // A login stop that got no automatic retry (section 11.10).
        crate::login::EVENT => (
            "flag",
            Hue::Warn,
            format!(
                "did not start the step again after the login stop: {}",
                s(d, "why").unwrap_or("-")
            ),
        ),
        "end-fact" if d.get("held").and_then(Value::as_bool) == Some(true) => (
            "check",
            Hue::Ok,
            "the end facts of the turn held".to_string(),
        ),
        "end-fact" => {
            let fact = s(d, "fact").unwrap_or("of the turn");
            let text = match s(d, "found").filter(|f| !f.is_empty()) {
                Some(found) => format!("the end fact {fact} did not hold: {found}"),
                None => format!("the end fact {fact} did not hold"),
            };
            ("check", Hue::Bad, text)
        }
        "notice" => {
            let issues = n("issues") as usize;
            let what = match s(d, "why") {
                Some(_) => crate::app::text::count(issues, "finding"),
                None => crate::app::text::count(issues, "issue"),
            };
            (
                "gate",
                Hue::Warn,
                format!(
                    "the notice {} waits for you: {what} of {} that do not block",
                    s(d, "notice").unwrap_or("-"),
                    s(d, "doc").unwrap_or("the gate")
                ),
            )
        }
        "documents" => (
            "docs",
            Hue::Dim,
            "kept the documents of the turn".to_string(),
        ),
        "judge-started" => (
            "judge",
            Hue::Agent("judge".into()),
            format!(
                "reads {}",
                crate::app::text::count(
                    d.get("cards").and_then(Value::as_array).map_or(0, Vec::len),
                    "question"
                )
            ),
        ),
        "judge-applied" => (
            "judge",
            Hue::Agent("judge".into()),
            "gave its answers".to_string(),
        ),
        "judge-uses" => (
            "judge",
            Hue::Agent("judge".into()),
            match principles_of(d).as_slice() {
                [] => "the Judge used no principle".to_string(),
                ids => format!("the Judge used {}", crate::app::text::join_and(ids)),
            },
        ),
        "questions-intake" => (
            "asks",
            Hue::Warn,
            format!(
                "the turn asked {}",
                crate::app::text::count(n("cards") as usize, "question")
            ),
        ),
        "questions-resumed" => (
            "turn",
            Hue::Primary,
            "the answers go back to the agent".to_string(),
        ),
        // The word of a tool call `read` stays for the events of a turn: a read of Vision for
        // a turn is a fetch.
        "requests-served" => (
            "fetch",
            Hue::Info,
            format!(
                "served {} for the turn",
                crate::app::text::count(n("requests") as usize, "read")
            ),
        ),
        "read" => (
            "fetch",
            Hue::Info,
            format!("read {}", s(d, "verb").unwrap_or("a fact")),
        ),
        "ended" => {
            let text = match d.get("pr").and_then(Value::as_i64) {
                Some(pr) if d.get("merged").and_then(Value::as_bool) == Some(true) => {
                    format!("the ticket ended with the merged pull request #{pr}")
                }
                _ => "the ticket ended".to_string(),
            };
            ("done", Hue::Ok, text)
        }
        other => (
            if you { "you" } else { "note" },
            if you { Hue::Primary } else { Hue::Dim },
            other.replace('-', " "),
        ),
    };
    let what = match kind {
        "human" => "approve",
        "notice" => "gate",
        "card-answered" => "answer",
        "card-needless" => "needless",
        "told" => "tell",
        "flag-cleared" => "flag",
        "end-fact" => "check",
        "judge-started" | "judge-applied" | "judge-uses" => "judge",
        "questions-intake" => "asks",
        "questions-resumed" => "resume",
        "requests-served" => "read",
        "ended" => "done",
        other => other,
    };
    Moment {
        who: who.into(),
        word: word.into(),
        hue,
        what: what.to_string(),
        text,
        turn: None,
        filter: Filter::All,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(kind: &str, who: &str, detail: Value) -> LogEntry {
        LogEntry {
            at: "2026-11-17T10:00:00Z".into(),
            source: "event".into(),
            kind: kind.into(),
            id: None,
            text: String::new(),
            who: who.into(),
            detail,
        }
    }

    #[test]
    fn a_move_of_the_person_names_both_steps_in_the_tab_you() {
        let m = moment(&event(
            "move",
            "user",
            json!({"from": "review-lanes", "to": "in-review", "cleared": ["needs-you"]}),
        ));
        assert_eq!((m.who.as_str(), m.word.as_str()), ("you", "you"));
        assert_eq!(m.what, "move");
        assert_eq!(m.text, "moved the ticket from review-lanes to in-review");
        assert_eq!(m.filter, Filter::You);
        let retry = moment(&event("retry", "user", json!({"step": "build"})));
        assert_eq!(retry.text, "started the step build again");
        // The tick, not the person, starts the step again after a login stop.
        let login = moment(&event(
            "retry",
            "tick",
            json!({"step": "build", "by": "login", "proof": "20261215T171501Z-explainer-explain-36"}),
        ));
        assert_eq!(
            (login.who.as_str(), login.word.as_str()),
            ("vision", "vision")
        );
        assert_eq!(
            login.text,
            "started the step build again, because the Claude login works again"
        );
        assert_ne!(login.filter, Filter::You);
        // A login stop at the limit of the day keeps its flag, and the feed says why.
        let kept = moment(&event(
            "login-retry",
            "tick",
            json!({"step": "build", "why": "the ticket got 3 automatic retries after a login stop in 24 hours, so the flag needs-you stays for the person"}),
        ));
        assert_eq!(kept.word, "flag");
        assert_eq!(
            kept.text,
            "did not start the step again after the login stop: the ticket got 3 automatic retries after a login stop in 24 hours, so the flag needs-you stays for the person"
        );
        assert_eq!(kept.filter, Filter::Problems);
    }

    #[test]
    fn a_continue_names_the_step_and_the_suggestion_in_the_tab_you() {
        let took = moment(&event(
            "resumed",
            "user",
            json!({"from": "self-review", "step": "in-review", "suggestion": "in-review",
                   "head": {"from": "aaaaaaaaaaaa1", "to": "bbbbbbbbbbbb2"}}),
        ));
        assert_eq!((took.who.as_str(), took.word.as_str()), ("you", "you"));
        assert_eq!(took.what, "resumed");
        assert_eq!(
            took.text,
            "resumed the ticket at in-review, as Vision suggested, and took the head bbbbbbbbbbbb of the pull request"
        );
        assert_eq!(took.filter, Filter::You);
        let other = moment(&event(
            "resumed",
            "user",
            json!({"from": "self-review", "step": "self-review", "suggestion": "in-review"}),
        ));
        assert_eq!(
            other.text,
            "resumed the ticket at self-review; Vision suggested in-review"
        );
        let failed = moment(&event(
            "resumed",
            "user",
            json!({"step": "self-review", "suggestion": null, "failed": true}),
        ));
        assert_eq!(
            failed.text,
            "resumed the ticket at self-review; Vision could not check where it is"
        );
    }
}
