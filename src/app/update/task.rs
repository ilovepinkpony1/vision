//! The keys of the card of a Vision task (section 11.9). What the card offers follows the
//! state of the task:
//!
//! - a proposed task: `a` approves it and opens the session of its fix in a tab of Herdr.app,
//!   and `x` opens a line for the reason and rejects it with Enter;
//! - an approved task: Enter or `o` opens the session of its fix, and `x` rejects it;
//! - a task in work: `o` opens one more session of its fix;
//! - a done or a rejected task: `a` approves it again.
//!
//! The arrows scroll a long text, and Esc closes the line of the reason, then the card. While
//! an action waits or runs, a second key starts no second action.

use super::super::line::Line;
use super::super::model::{App, Card, TaskCard, Tone};
use super::super::msg::{Action, Effect, Key};
use super::super::view::task_card::body_size;
use super::{cards, notice};
use crate::inspector::tasks::{State, Task};

/// The key that approves a task.
pub const APPROVE: char = 'a';
/// The key that rejects a task.
pub const REJECT: char = 'x';
/// The key that opens the session of the fix.
pub const OPEN: char = 'o';

/// Enter on a row of the tab "Vision tasks".
pub fn open(app: &mut App, task: Task) {
    app.card = Some(Card::Task(TaskCard {
        task,
        scroll: 0,
        why: None,
        run: super::super::model::Run::Idle,
    }));
}

fn card(app: &mut App) -> Option<&mut TaskCard> {
    match app.card.as_mut() {
        Some(Card::Task(card)) => Some(card),
        _ => None,
    }
}

/// True while the person types the reason of a reject.
pub fn typing(app: &App) -> bool {
    matches!(&app.card, Some(Card::Task(card)) if card.why.is_some())
}

pub fn on_key(app: &mut App, key: Key, _fx: &mut [Effect]) {
    if typing(app) {
        on_line_key(app, key);
        return;
    }
    let Some(card) = card(app) else {
        return;
    };
    let busy = card.run.job().is_some();
    let id = card.task.id.clone();
    let action = match (card.task.state, key) {
        (_, Key::Esc) => {
            app.card = None;
            return;
        }
        (_, Key::Up | Key::Char('k')) => return scroll(app, -1),
        (_, Key::Down | Key::Char('j')) => return scroll(app, 1),
        (_, Key::PageUp) => return scroll(app, -page(app)),
        (_, Key::PageDown) => return scroll(app, page(app)),
        _ if busy => return,
        (State::Proposed, Key::Char(APPROVE)) => Action::TaskApprove { id },
        (State::Proposed | State::Approved, Key::Char(REJECT)) => {
            card.why = Some(Line::default());
            return;
        }
        (State::Approved, Key::Enter) | (State::Approved | State::Working, Key::Char(OPEN)) => {
            Action::TaskOpen { id }
        }
        (State::Done | State::Rejected, Key::Char(APPROVE)) => Action::TaskReopen { id },
        _ => return,
    };
    cards::run(app, action);
}

/// A key of the line of the reason.
fn on_line_key(app: &mut App, key: Key) {
    let Some(card) = card(app) else {
        return;
    };
    let Some(line) = card.why.as_mut() else {
        return;
    };
    match key {
        Key::Esc => card.why = None,
        Key::Enter => {
            let why = line.text().trim().to_string();
            if why.is_empty() {
                notice(
                    app,
                    "Type why you reject the task: the Inspector reads your reason.",
                    Tone::Info,
                );
                return;
            }
            let id = card.task.id.clone();
            card.why = None;
            cards::run(app, Action::TaskReject { id, why });
        }
        Key::Left => line.left(),
        Key::Right => line.right(),
        Key::Home => line.home(),
        Key::End => line.end(),
        Key::Backspace => line.backspace(),
        Key::Delete => line.delete(),
        Key::Char(c) => line.insert(c),
        _ => {}
    }
}

pub fn on_paste(app: &mut App, text: &str) {
    if let Some(line) = card(app).and_then(|card| card.why.as_mut()) {
        line.paste(text);
        app.dirty = true;
    }
}

fn page(app: &App) -> i64 {
    (body_size(app).1 as i64 - 1).max(1)
}

/// Scrolls the text of a long card.
fn scroll(app: &mut App, by: i64) {
    let (total, visible) = body_size(app);
    let max = total.saturating_sub(visible) as i64;
    if let Some(card) = card(app) {
        card.scroll = (card.scroll as i64 + by).clamp(0, max) as usize;
    }
}

/// The notice after an action of a task ended well. The words of the command say whether the
/// session opened.
pub fn done(app: &mut App, action: &Action, stdout: &str) {
    let opens = stdout.contains("opens in the tab");
    let text = match action {
        Action::TaskApprove { id } if opens => format!(
            "Approved {id}. An agent fixes it in the Herdr tab `{id} fix`, and it reports here."
        ),
        Action::TaskApprove { id } if stdout.contains("It waits:") => format!(
            "Approved {id}. It waits for the task that is in work now, then its session opens."
        ),
        Action::TaskApprove { id } => format!(
            "Approved {id}. Herdr is off, so run `vision task open {id}` in a terminal to fix it."
        ),
        Action::TaskReject { id, .. } => {
            format!("Rejected {id}. The Inspector does not propose this problem again.")
        }
        Action::TaskOpen { id } => {
            format!("The session of the fix of {id} opens in the Herdr tab `{id} fix`.")
        }
        Action::TaskReopen { id } => {
            format!("{id} is approved again. Open it, then press o to start its session.")
        }
        Action::Inspect if stdout.starts_with("Started") => {
            "The Inspector reads Vision now. Its tasks show here in some minutes.".to_string()
        }
        Action::Inspect => "A run of the Inspector is open already. Its tasks show here.".into(),
        _ => return,
    };
    notice(app, text, Tone::Ok);
}
