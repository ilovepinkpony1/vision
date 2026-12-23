//! The login stops (section 11.10): a ticket that a turn stopped because it failed on the Claude
//! login goes on by itself when a Claude turn works again.
//!
//! A login stop is the flag `needs-you` whose reason is the failure of a turn of the ticket that
//! ran on Claude, when the text of that failure says that the login failed
//! ([`crate::turn::login_problem`]). The flag and its reason stay, so that the person sees what
//! stopped the ticket and can log in. At each tick, Vision looks for a turn on Claude, of any
//! ticket or agent, that started after the stopped turn ended and that ended with a result: the
//! login works again then. A stop at the setup screen of a pane needs a turn in a pane, because
//! a headless turn can work while the panes show the setup. The tick starts the step again, as
//! `vision retry KEY` does, and records the retry. Each stop gets one retry. A ticket gets at
//! most [`RETRIES_PER_DAY`] such retries in 24 hours, so that a login that works for other turns
//! but not for the turns of this ticket stops at the person.
//!
//! The event `retry` of such a retry has `by` = `login` and the external id `login-retry:<turn>`
//! of the stopped turn. A stop that gets no retry, at the limit of the day or after a refusal of
//! the retry, gets the event `login-retry` with that external id and the reason. So a stop never
//! gets a second retry. A problem goes to the log and never fails the tick.

use ::time::{Duration, OffsetDateTime};
use anyhow::Result;
use serde_json::{json, Value};

use crate::config::Runner;
use crate::ctx::Ctx;
use crate::ledger::turns::TurnRow;
use crate::ledger::{Event, Ledger, TicketRow};
use crate::paths::{TicketKey, TurnId};
use crate::pipeline::commands::retry_after_login;
use crate::pipeline::state::{flags_of, Counts, NEEDS_YOU, PAUSED, STOPPED};
use crate::tick::Pass;
use crate::turn::{login_problem, turn_paths, LaunchFile};
use crate::util::time;

/// The mark `by` of the event `retry` after a login stop.
pub const LOGIN: &str = "login";
/// The event of a login stop that got no retry, with the reason. Its external id, which the
/// event `retry` of a stop also has, is `login-retry:<turn>`.
pub const EVENT: &str = "login-retry";
/// The most automatic retries after a login stop for one ticket in 24 hours.
pub const RETRIES_PER_DAY: usize = 3;

/// The start of the detail of a turn whose pane showed the setup of Claude Code
/// ([`crate::turn::pane::LOGGED_OUT`]).
const SETUP_SCREEN: &str = "Claude Code is logged out";

/// A ticket that a turn on Claude stopped because the turn failed on the login.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub ticket: TicketKey,
    /// The step of the ticket.
    pub step: String,
    /// The turn that failed on the login.
    pub turn: String,
    /// When that turn ended.
    pub ended: String,
    /// True when the pane of the turn showed the setup of Claude Code: only a turn in a pane
    /// proves that the panes work again.
    pub setup_screen: bool,
}

/// The hook of the tick: a problem goes to the log.
pub fn tick(pass: &mut Pass) {
    if let Err(e) = run(pass.ctx, &pass.ledger, pass.now) {
        pass.ctx.log(&format!("login: {e:#}"));
    }
}

/// Starts the step of each login stop again whose login works again. Gives the keys of the
/// tickets that it retried.
pub fn run(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<Vec<String>> {
    let mut retried = Vec::new();
    let since = time::rfc3339(now - Duration::hours(24));
    for row in ledger.tickets()? {
        let stop = match stop_of(ctx, ledger, &row) {
            Ok(Some(stop)) => stop,
            Ok(None) => continue,
            Err(e) => {
                ctx.log(&format!(
                    "login: could not read the stop of {}: {e:#}",
                    row.key
                ));
                continue;
            }
        };
        let mark = format!("{EVENT}:{}", stop.turn);
        if ledger.event_by_external_id(&mark)?.is_some() {
            continue;
        }
        let Some(proof) = proof(ctx, ledger, &stop)? else {
            continue;
        };
        // A turn of the ticket that still runs, such as of another member of a team, or a card
        // that waits for an answer, refuses a retry now. A later tick tries again.
        if ledger.running_turns_of_ticket(stop.ticket.as_str())? > 0
            || ledger.open_cards(stop.ticket.as_str())? > 0
        {
            continue;
        }
        if retries_since(ledger, &stop.ticket, &since)? >= RETRIES_PER_DAY {
            let why = format!(
                "the ticket got {RETRIES_PER_DAY} automatic retries after a login stop in 24 hours, so the flag needs-you stays for the person"
            );
            no_retry(ledger, &stop, &mark, &proof.id, &why)?;
            ctx.log(&format!(
                "login: {} got {RETRIES_PER_DAY} automatic retries after a login stop in 24 hours, so its flag needs-you stays for the person",
                stop.ticket
            ));
            continue;
        }
        match retry_after_login(ctx, ledger, &stop.ticket, &proof.id, &mark) {
            Ok(text) => {
                ctx.log(&format!(
                    "login: the turn {} ended with a result after the login stop of {}, so the step starts again: {text}",
                    proof.id, stop.ticket
                ));
                retried.push(stop.ticket.to_string());
            }
            Err(e) => {
                let why = format!("the retry did not start: {e:#}");
                no_retry(ledger, &stop, &mark, &proof.id, &why)?;
                ctx.log(&format!("login: {}: {why}", stop.ticket));
            }
        }
    }
    Ok(retried)
}

/// The login stop of a ticket, or `None`. A finished, stopped, or paused ticket has none: the
/// person stopped the last two.
pub fn stop_of(ctx: &Ctx, ledger: &Ledger, row: &TicketRow) -> Result<Option<Stop>> {
    let Ok(key) = TicketKey::parse(&row.key) else {
        return Ok(None);
    };
    let flags = flags_of(row);
    if key.is_reserved()
        || !flags.iter().any(|f| f == NEEDS_YOU)
        || flags.iter().any(|f| f == STOPPED || f == PAUSED)
    {
        return Ok(None);
    }
    let counts = Counts::of(row);
    if counts.finished.is_some() {
        return Ok(None);
    }
    let Some(note) = counts.reasons.get(NEEDS_YOU) else {
        return Ok(None);
    };
    for turn in ledger.turns_of_ticket(key.as_str())?.into_iter().rev() {
        let Some(failure) = failure_in(&note.reason, &turn.id) else {
            continue;
        };
        if turn.status.as_deref() != Some("failed")
            || !login_problem(failure)
            || !ran(ctx, ledger, &turn).claude
        {
            return Ok(None);
        }
        return Ok(Some(Stop {
            ticket: key,
            step: row.state.clone().unwrap_or_default(),
            ended: turn.ended.clone().unwrap_or_else(|| note.at.clone()),
            turn: turn.id,
            setup_screen: failure.contains(SETUP_SCREEN),
        }));
    }
    Ok(None)
}

/// What went wrong in the turn `id`, from the reason of a flag that its failure set: the text
/// after `the turn <id> failed: `. A member of a team step has its name before that text. The
/// failure of a turn on Codex reads `on Codex failed`, so it gives `None`.
pub fn failure_in<'a>(reason: &'a str, id: &str) -> Option<&'a str> {
    let named = format!("the turn {id} failed: ");
    reason.find(&named).map(|at| &reason[at + named.len()..])
}

/// The first turn on Claude that started after the stop ended and ended with a result: it proves
/// that the Claude login works. A stop at the setup screen needs a turn in a pane.
fn proof(ctx: &Ctx, ledger: &Ledger, stop: &Stop) -> Result<Option<TurnRow>> {
    let turns = ledger.result_turns_started_after(&stop.ended)?;
    Ok(first_proof(turns, stop, |turn| ran(ctx, ledger, turn)))
}

/// The first of `turns` that proves the login for the stop, by where it ran.
fn first_proof(
    turns: Vec<TurnRow>,
    stop: &Stop,
    ran_of: impl Fn(&TurnRow) -> Ran,
) -> Option<TurnRow> {
    turns.into_iter().find(|turn| {
        let ran = ran_of(turn);
        ran.claude && (ran.pane || !stop.setup_screen)
    })
}

/// Where a turn ran.
#[derive(Clone, Copy)]
struct Ran {
    /// On Claude, not on Codex.
    claude: bool,
    /// In a herdr pane (section 7.7).
    pane: bool,
}

/// Where a turn ran, from its launch file. With no launch file, such as for a turn folder in
/// the archive, the model says whether it ran on Claude, and a pane is not known.
fn ran(ctx: &Ctx, ledger: &Ledger, turn: &TurnRow) -> Ran {
    let file = TurnId::parse(&turn.id)
        .ok()
        .and_then(|id| turn_paths(ctx, ledger, &id).ok())
        .and_then(|paths| LaunchFile::read(&paths.dir).ok());
    match file {
        Some(file) => Ran {
            claude: file.plan.runner == Runner::Claude,
            pane: file.plan.pane.is_some(),
        },
        None => Ran {
            claude: turn
                .model
                .as_deref()
                .is_some_and(|m| m.starts_with("claude-")),
            pane: false,
        },
    }
}

/// The automatic retries after a login stop of a ticket since `since`: its events `retry` with
/// `by` = `login`.
fn retries_since(ledger: &Ledger, key: &TicketKey, since: &str) -> Result<usize> {
    Ok(ledger
        .events_of_ticket(key.as_str())?
        .iter()
        .filter(|e| e.kind == "retry" && e.at.as_str() >= since)
        .filter(|e| {
            e.detail
                .as_deref()
                .and_then(|d| serde_json::from_str::<Value>(d).ok())
                .is_some_and(|d| d.get("by").and_then(Value::as_str) == Some(LOGIN))
        })
        .count())
}

/// Records a stop that gets no retry, with the reason.
fn no_retry(ledger: &Ledger, stop: &Stop, mark: &str, proof: &str, why: &str) -> Result<()> {
    ledger.add_event(
        &Event::now("tick", EVENT)
            .ticket(stop.ticket.as_str())
            .external_id(mark)
            .detail(json!({"turn": stop.turn, "step": stop.step, "proof": proof, "why": why})),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_failure_of_a_turn_comes_from_the_reason_of_its_flag() {
        let id = "20261219T182447Z-PR-1-review-6";
        let failure =
            "error: Claude stopped with the API error `authentication_failed`: Please run /login";
        assert_eq!(
            failure_in(&format!("the turn {id} failed: {failure}"), id),
            Some(failure)
        );
        assert_eq!(
            failure_in(
                &format!("the member critic of the step review: the turn {id} failed: {failure}"),
                id
            ),
            Some(failure)
        );
        // A turn on Codex falls back to Claude, and the reason of its flag says so.
        assert_eq!(
            failure_in(
                &format!("the turn {id} on Codex failed, and its agent has no fallback: {failure}"),
                id
            ),
            None
        );
        assert_eq!(
            failure_in(&format!("the turn {id} failed: {failure}"), "other"),
            None
        );
    }

    #[test]
    fn a_stop_at_the_setup_screen_needs_a_turn_in_a_pane_as_its_proof() {
        let turn = |id: &str| TurnRow {
            id: id.into(),
            ..TurnRow::default()
        };
        let turns = vec![turn("codex"), turn("headless"), turn("pane")];
        let ran_of = |t: &TurnRow| match t.id.as_str() {
            "codex" => Ran {
                claude: false,
                pane: false,
            },
            "headless" => Ran {
                claude: true,
                pane: false,
            },
            _ => Ran {
                claude: true,
                pane: true,
            },
        };
        let stop = |setup_screen| Stop {
            ticket: TicketKey::parse("DEMO-12").unwrap(),
            step: "work".into(),
            turn: "t1".into(),
            ended: "2026-12-16T11:20:21Z".into(),
            setup_screen,
        };
        // An expired token: each turn on Claude proves the login, and a turn on Codex does not.
        let found = first_proof(turns.clone(), &stop(false), ran_of);
        assert_eq!(found.map(|t| t.id).as_deref(), Some("headless"));
        // The setup screen of a pane: a headless turn can work while the panes show the setup.
        let found = first_proof(turns.clone(), &stop(true), ran_of);
        assert_eq!(found.map(|t| t.id).as_deref(), Some("pane"));
        assert_eq!(first_proof(turns[..2].to_vec(), &stop(true), ran_of), None);
    }

    #[test]
    fn the_retries_of_a_day_count_only_the_retries_after_a_login_stop() {
        let ledger = Ledger::open_in_memory().unwrap();
        let key = TicketKey::parse("DEMO-12").unwrap();
        let retry = |by: Option<&str>| {
            let mut detail = json!({"step": "work"});
            if let Some(by) = by {
                detail["by"] = json!(by);
            }
            ledger
                .add_event(&Event::now("tick", "retry").ticket("DEMO-12").detail(detail))
                .unwrap();
        };
        retry(Some(LOGIN));
        retry(Some(crate::mechanic::MECHANIC));
        retry(None);
        retry(Some(LOGIN));
        let stop = Stop {
            ticket: key.clone(),
            step: "work".into(),
            turn: "t1".into(),
            ended: "2026-12-19T18:25:03Z".into(),
            setup_screen: false,
        };
        no_retry(&ledger, &stop, "login-retry:t1", "proof", "the limit").unwrap();
        assert_eq!(
            retries_since(&ledger, &key, "2000-01-01T00:00:00Z").unwrap(),
            2
        );
        assert_eq!(
            retries_since(&ledger, &key, "2999-01-01T00:00:00Z").unwrap(),
            0
        );
        // A second record of the same stop adds nothing.
        no_retry(&ledger, &stop, "login-retry:t1", "proof", "the limit").unwrap();
        let marks = ledger
            .events_of_ticket("DEMO-12")
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == EVENT)
            .count();
        assert_eq!(marks, 1);
    }
}
