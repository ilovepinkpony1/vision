//! The cards of the live view: the stop, the retry, the open of the session and the card after
//! it, and the keys of the live view. Each card says what happens before Enter does it. The
//! open card of a running turn also offers to stop the turn and open its session; while that
//! chain runs, the card shows its steps.

use super::canvas::{ink, Canvas};
use super::cards::{action_rows, action_rows_with, show, Rows};
use super::chain_rows;
use super::need_card::DISCUSS;
use super::theme::T;
use crate::app::chain::Owner;
use crate::app::model::{App, OpenCard, OpenedCard, RetryCard, StopCard};
use crate::app::msg::Key;

pub fn stop(app: &App, card: &StopCard, c: &mut Canvas) {
    let mut rows = Rows::default();
    rows.text(3, format!("Stop {}?", card.key), ink(T.fg).bold());
    rows.blank();
    let turn = match &card.agent {
        Some(agent) => format!("The running turn of {agent} ends now. "),
        None => String::new(),
    };
    let branch = match &card.branch {
        Some(branch) => format!("the branch {branch}"),
        None => "its branch".to_string(),
    };
    rows.para(
        3,
        &format!(
            "{turn}The ticket keeps its step {} and {branch}, and its clone is free for another ticket. No new turn starts until you resume it.",
            card.step
        ),
        68,
        ink(T.dim),
    );
    rows.blank();
    rows.text(
        3,
        "Later, Enter on the stopped ticket opens the card that continues it.",
        ink(T.faint),
    );
    rows.blank();
    action_rows(
        app,
        &mut rows,
        &card.run,
        "stop",
        &format!("stops {}", card.key),
    );
    show(c, 76, &format!("Stop {}", card.key), T.bad, rows);
}

/// The card of `x` on Home: the removal of a ticket from the list.
pub fn remove(app: &App, card: &StopCard, c: &mut Canvas) {
    let mut rows = Rows::default();
    rows.text(
        3,
        format!("Remove {} from the list?", card.key),
        ink(T.fg).bold(),
    );
    rows.blank();
    let turn = match &card.agent {
        Some(agent) => format!("The running turn of {agent} ends now. "),
        None => String::new(),
    };
    let branch = match &card.branch {
        Some(branch) => format!("The branch {branch}"),
        None => "Its branch".to_string(),
    };
    rows.para(
        3,
        &format!(
            "{turn}Vision stops its work on the ticket, and nothing of it waits for you. {branch}, its pull request, and the ticket in the tracker stay as they are."
        ),
        68,
        ink(T.dim),
    );
    rows.blank();
    rows.para(
        3,
        &format!(
            "To bring it back, press Enter on it in \"To take\", or run vision take {}. It goes on from the step {}.",
            card.key, card.step
        ),
        68,
        ink(T.faint),
    );
    rows.blank();
    action_rows(
        app,
        &mut rows,
        &card.run,
        "remove",
        &format!("removes {}", card.key),
    );
    show(c, 76, &format!("Remove {}", card.key), T.bad, rows);
}

pub fn retry(app: &App, card: &RetryCard, c: &mut Canvas) {
    let mut rows = Rows::default();
    let head = if card.paused {
        format!("Continue {}?", card.key)
    } else if let Some(to) = &card.retry_to {
        format!("Move {} to the step {to}?", card.key)
    } else {
        format!("Start the step {} of {} again?", card.step, card.key)
    };
    rows.text(3, head, ink(T.fg).bold());
    rows.blank();
    // The plain text of the Explainer first, and the rule last; with no such text, the rule in
    // friendly words.
    let explained = card.reason.as_ref().and(card.explained.as_ref());
    match (&card.reason, explained) {
        (Some(_), Some(explained)) => {
            rows.explained(3, explained, 68);
            rows.blank();
        }
        (Some(reason), None) => {
            let friendly = crate::friendly::explain(reason);
            rows.para(
                3,
                &format!("A rule stopped it: {}.", friendly.inline()),
                68,
                ink(T.warn),
            );
            if let Some(action) = &friendly.action {
                rows.para(3, action, 68, ink(T.dim));
            }
            rows.blank();
        }
        (None, _) => {}
    }
    let agent = card.agent.as_deref().unwrap_or("the agent");
    let what = if card.paused {
        format!(
            "Vision clears the pause. The next turn of {agent} resumes the session that you worked in, and it gets a note that you worked there."
        )
    } else if card.act {
        "Vision runs the writes of the step again that are not done. No agent starts.".to_string()
    } else if card.held {
        "Vision runs the writes of the step again that waited. Its turn already gave a result, so no agent starts.".to_string()
    } else if let Some(to) = &card.retry_to {
        format!(
            "The ticket leaves the step {} and goes on at the step {to}.",
            card.step
        )
    } else if let Some(doc) = &card.check {
        format!(
            "Vision reads {doc} again. No agent starts, so the ticket stops again unless {doc} changed."
        )
    } else {
        format!(
            "The step {} starts again with a new turn of {agent}. Its message says why the step stopped.",
            card.step
        )
    };
    rows.para(3, &what, 68, ink(T.dim));
    rows.para(
        3,
        &format!(
            "C opens Claude Code in a new Herdr tab, with a brief about {}. The ticket stays as it is.",
            card.key
        ),
        68,
        ink(T.dim),
    );
    if let (Some(reason), Some(_)) = (&card.reason, explained) {
        rows.blank();
        rows.rule(3, reason, 68);
    }
    rows.blank();
    let go = if card.paused { "continue" } else { "retry" };
    action_rows_with(
        app,
        &mut rows,
        &card.run,
        go,
        &format!("retries {}", card.key),
        &[DISCUSS],
    );
    show(c, 76, &format!("Retry {}", card.key), T.primary, rows);
}

pub fn open(app: &App, card: &OpenCard, c: &mut Canvas) {
    let mut rows = Rows::default();
    // `o` stops a running turn, and Enter pauses the ticket, so a click on either arms first.
    let armed = app.armed_act();
    let o = [Key::Char('o')];
    match &card.running {
        Some(agent) => {
            rows.text(3, format!("{agent} works now."), ink(T.fg).bold());
            rows.blank();
            rows.para(
                3,
                &format!(
                    "Press t to send {agent} a message: it reads your text at its next tool step. Press o to stop the turn of {agent} and open its session here: the turn that runs ends and is lost, and its session keeps what the agent did so far. Press x to stop the ticket and its turn."
                ),
                68,
                ink(T.dim),
            );
            rows.blank();
            let owner = Owner::TakeOver {
                key: card.key.clone(),
                agent: agent.clone(),
            };
            match app.chain_of(&owner) {
                Some(chain) => {
                    chain_rows::rows(app, chain, &mut rows, 68, usize::MAX);
                    rows.blank();
                    if chain.running() {
                        rows.keys(&[("esc", "close this card; the action goes on")]);
                    } else {
                        rows.keys_with(&[("o", "try again"), ("esc", "close")], &o, armed);
                    }
                }
                None => {
                    rows.keys(&[("t", "tell"), ("x", "stop"), ("esc", "close")]);
                    rows.keys_with(
                        &[(
                            "o",
                            &format!("stop the turn of {agent} and open its session"),
                        )],
                        &o,
                        armed,
                    );
                }
            }
            show(
                c,
                76,
                &format!("The session of {}", card.key),
                T.primary,
                rows,
            );
        }
        None => {
            let agent = card.last.as_deref().unwrap_or("the last agent");
            rows.text(3, format!("Open the session of {agent}?"), ink(T.fg).bold());
            rows.blank();
            rows.para(
                3,
                &format!(
                    "Vision pauses {}, so no new turn starts. The interactive session of the last turn of {agent} opens in this terminal. When you leave it, Vision comes back here, and you choose whether the ticket goes on.",
                    card.key
                ),
                68,
                ink(T.dim),
            );
            rows.blank();
            rows.keys_with(
                &[("enter", "open"), ("esc", "cancel")],
                &[Key::Enter],
                armed,
            );
            show(
                c,
                76,
                &format!("The session of {}", card.key),
                T.primary,
                rows,
            );
        }
    }
}

pub fn opened(card: &OpenedCard, c: &mut Canvas) {
    if let Some(agent) = &card.took_over {
        return took_over(card, agent, c);
    }
    let mut rows = Rows::default();
    match (&card.error, card.code) {
        (None, _) => rows.text(3, "You left the session.", ink(T.fg).bold()),
        (Some(error), code) => {
            let how = match code {
                Some(code) => format!("The session ended with the exit code {code}."),
                None => "The session did not start, or a signal ended it.".to_string(),
            };
            rows.text(3, how, ink(T.warn).bold());
            rows.para(3, error, 68, ink(T.warn));
        }
    }
    rows.blank();
    rows.para(
        3,
        &format!(
            "{} stays paused until you continue it. Enter opens the card that continues it at its step, or at a step that you pick. At its step, the next turn resumes your session. Keep it paused: nothing moves until you continue it.",
            card.key
        ),
        68,
        ink(T.dim),
    );
    rows.blank();
    // Enter only opens the continue card, whose Enter acts, so a click here acts at once.
    rows.keys(&[("enter", "continue"), ("esc", "keep it paused")]);
    show(
        c,
        76,
        &format!("Back from the session of {}", card.key),
        T.primary,
        rows,
    );
}

/// The card after a session that the person took over from a running turn: the ticket is
/// stopped and paused.
fn took_over(card: &OpenedCard, agent: &str, c: &mut Canvas) {
    let key = &card.key;
    let mut rows = Rows::default();
    match &card.error {
        None => rows.text(3, "You left the session.", ink(T.fg).bold()),
        Some(error) => {
            let how = match card.code {
                Some(code) => format!("The session ended with the exit code {code}."),
                None => "The session did not start, or a signal ended it.".to_string(),
            };
            rows.text(3, how, ink(T.warn).bold());
            rows.para(3, error, 68, ink(T.warn));
        }
    }
    rows.blank();
    rows.para(
        3,
        &format!(
            "{key} is stopped and paused. The turn of {agent} that ran is lost, and its session keeps what the agent did."
        ),
        68,
        ink(T.dim),
    );
    rows.blank();
    rows.para(
        3,
        &format!(
            "Continue: Enter opens the card that continues {key} at its step, or at a step that you pick. At its step, the next turn of {agent} resumes the session. Keep it stopped: nothing moves until you continue it."
        ),
        68,
        ink(T.dim),
    );
    rows.blank();
    // Enter only opens the continue card, whose Enter acts, so a click here acts at once.
    rows.keys(&[("enter", "continue"), ("esc", "keep it stopped")]);
    show(
        c,
        76,
        &format!("Back from the session of {key}"),
        T.primary,
        rows,
    );
}

/// The keys of the live view.
pub fn help(c: &mut Canvas) {
    let list = [
        ("esc", "back to Home"),
        ("n", "answer what waits for this ticket"),
        ("t", "tell the agent something"),
        ("o", "open the session and type into it yourself"),
        ("l  p  d", "the log, the plan, the commits to push"),
        ("", "Enter on a turn of the log shows its tool calls"),
        ("x", "stop the ticket"),
        ("r", "start the step again, or continue at it"),
        ("R", "retry each ticket that stopped for the same reason"),
        ("enter", "continue a stopped or paused ticket"),
        ("↑↓  j k", "scroll the activity"),
        ("pgup pgdn", "scroll the activity by a page"),
        ("G  end", "back to the end of the activity"),
        (
            "f  F  1-7",
            "the next tab of the activity, the one before, a tab",
        ),
        ("?", "this list of keys"),
        ("q", "quit"),
    ];
    super::cards::keys_card(c, &list, &[]);
}
