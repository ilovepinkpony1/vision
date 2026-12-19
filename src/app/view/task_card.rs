//! The card of a Vision task (section 11.9): what the Inspector found, an example, what the
//! problem does to Vision now, and the fix that it proposes. The last rows say what each key
//! does for the state of the task: approve it, reject it with a reason, or open the session of
//! its fix. A text that is longer than the window scrolls, and the keys stay in view.

use super::ask_card::line_row_in;
use super::canvas::{ink, Canvas};
use super::cards::{card_rect, lines_of, Rows};
use super::home::since;
use super::theme::{Rgb, T};
use crate::app::model::{App, Card, Run, TaskCard};
use crate::app::msg::Key;
use crate::app::text::{cut, width};
use crate::inspector::tasks::{State, Task};

/// The width of the card.
const WIDTH: i32 = 92;
/// The width of a text in the card, from its column 3.
const TEXT: usize = 86;
/// The lines that one step of the wheel scrolls in the text of the card.
const WHEEL_LINES: usize = 3;

/// The word and the color of the state of a task, for its row on Home and for its card.
pub(super) fn state_mark(state: State) -> (&'static str, Rgb) {
    match state {
        State::Proposed => ("waits for you", T.warn),
        State::Approved => ("approved", T.info),
        State::Working => ("agent works", T.accent),
        State::Done => ("done", T.ok),
        State::Rejected => ("rejected", T.faint),
    }
}

/// The text of the card, and its last rows, which never scroll.
struct Parts {
    body: Rows,
    foot: Rows,
}

fn section(rows: &mut Rows, name: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    rows.blank();
    rows.text(3, name, ink(T.dim).bold());
    for line in lines_of(text, TEXT) {
        rows.text(3, line, ink(T.fg));
    }
}

fn body(app: &App, task: &Task) -> Rows {
    let mut rows = Rows::default();
    rows.para(3, &task.title, TEXT, ink(T.fg).bold());
    let (word, color) = state_mark(task.state);
    let meta = format!(
        " · severity {} · area {} · {} ago",
        task.severity,
        task.area,
        since(app, Some(task.changed()))
    );
    rows.rows.push(vec![
        (3, word.to_string(), ink(color)),
        (3 + width(word) as i32, meta, ink(T.dim)),
    ]);
    // What the person said and what the fix changed come first: they are the news of a task
    // that the person read before.
    if let Some(why) = &task.why {
        section(&mut rows, "YOU SAID", why);
    }
    if let Some(report) = &task.report {
        section(&mut rows, "REPORT OF THE FIX", report);
    }
    section(&mut rows, "FINDING", &task.finding);
    section(&mut rows, "EXAMPLE", &task.example);
    section(&mut rows, "EFFECT ON VISION NOW", &task.effect);
    section(&mut rows, "PROPOSED FIX", &task.fix);
    if !task.evidence.is_empty() {
        rows.blank();
        rows.text(3, "EVIDENCE", ink(T.dim).bold());
        for item in &task.evidence {
            rows.rows.push(vec![
                (3, "·".to_string(), ink(T.dim)),
                (5, cut(item, TEXT - 2), ink(T.dim)),
            ]);
        }
    }
    if let Some(earlier) = &task.again_of {
        rows.blank();
        rows.para(
            3,
            &format!("The task {earlier} was about the same problem, and its fix did not hold."),
            TEXT,
            ink(T.warn),
        );
    }
    rows
}

/// What the keys of the card do now, in one short text.
fn what_next(app: &App, task: &Task) -> String {
    let id = &task.id;
    let other = app
        .tasks()
        .iter()
        .find(|t| t.state == State::Working && t.id != *id)
        .map(|t| t.id.clone());
    let session = match &other {
        Some(other) => format!("Its session opens after {other}, which is in work now."),
        None => format!(
            "An agent then makes the change in the Herdr tab `{id} fix`, and it never commits."
        ),
    };
    match task.state {
        State::Proposed => format!(
            "a approves the task. {session} x rejects it, and the Inspector reads your reason."
        ),
        State::Approved => match other {
            Some(other) => format!("It waits for {other}, which is in work now."),
            None => format!("It waits for its session. {session}"),
        },
        State::Working => format!(
            "An agent works on it in the Herdr tab `{id} fix`. It ends the task with a report, which shows here."
        ),
        State::Done => "If the problem came back, a approves the task again.".to_string(),
        State::Rejected => "a approves the task again, if you changed your mind.".to_string(),
    }
}

fn foot(app: &App, card: &TaskCard) -> Rows {
    let mut rows = Rows::default();
    let task = &card.task;
    if let Some(line) = &card.why {
        rows.text(
            3,
            format!(
                "Why do you reject {}? The Inspector reads your reason.",
                task.id
            ),
            ink(T.fg).bold(),
        );
        line_row_in(&mut rows, line, TEXT - 2);
        rows.blank();
        rows.keys(&[("enter", "reject"), ("esc", "back")]);
        return rows;
    }
    // Each key that decides arms on the first click.
    let (keys, decide): (Vec<(&str, &str)>, Vec<Key>) = match task.state {
        State::Proposed => (
            vec![("a", "approve and fix"), ("x", "reject"), ("esc", "close")],
            vec![Key::Char('a')],
        ),
        State::Approved => (
            vec![
                ("enter", "open the session"),
                ("x", "reject"),
                ("esc", "close"),
            ],
            vec![Key::Enter],
        ),
        State::Working => (
            vec![("o", "open one more session"), ("esc", "close")],
            vec![Key::Char('o')],
        ),
        State::Done | State::Rejected => (
            vec![("a", "approve again"), ("esc", "close")],
            vec![Key::Char('a')],
        ),
    };
    match &card.run {
        Run::Idle => {
            rows.para(3, &what_next(app, task), TEXT, ink(T.dim));
            rows.blank();
            rows.keys_with(&keys, &decide, app.armed_act());
        }
        Run::Waiting { .. } => {
            rows.busy(app, "waits for the job of the engine that runs now");
            rows.blank();
            rows.keys(&[("esc", "close this card; the action still runs")]);
        }
        Run::Running { .. } => rows.busy(app, &format!("works on {}", task.id)),
        Run::Failed(text) => {
            rows.failed(text);
            rows.blank();
            rows.keys_with(&keys, &decide, app.armed_act());
        }
    }
    rows
}

fn parts(app: &App, card: &TaskCard) -> Parts {
    Parts {
        body: body(app, &card.task),
        foot: foot(app, card),
    }
}

/// The rows of the text that show in a window of `h` rows: the frame, a blank row under the
/// title, a blank row between the text and the last rows, and a blank row at the end.
fn visible(h: i32, parts: &Parts) -> usize {
    let room = (h - 2 - 5 - parts.foot.rows.len() as i32).max(1);
    (parts.body.rows.len() as i32).min(room) as usize
}

/// The rows of the text that the card has, and the rows that show at the size of the window.
pub fn body_size(app: &App) -> (usize, usize) {
    let Some(Card::Task(card)) = &app.card else {
        return (0, 0);
    };
    let parts = parts(app, card);
    (
        parts.body.rows.len(),
        visible(i32::from(app.size.1), &parts),
    )
}

pub fn draw(app: &App, card: &TaskCard, c: &mut Canvas) {
    let parts = parts(app, card);
    let shown = visible(c.h, &parts);
    let total = parts.body.rows.len();
    let top = card.scroll.min(total - shown);
    let foot = parts.foot.rows.len();
    let (x, y, w, h) = card_rect(c, WIDTH, shown + 1 + foot);
    let (_, color) = state_mark(card.task.state);
    c.dim_all();
    c.wipe(x, y, w, h, T.panel);
    c.frame(x, y, w, h, color);
    c.put(
        x + 2,
        y,
        &format!(" Vision task {} ", card.task.id),
        ink(T.fg).bold(),
    );
    c.wheel(x, y, w, h, WHEEL_LINES);
    parts.body.put(c, x, y + 2, w, top, shown);
    // How many rows of the text are above and below the part that shows.
    let below = total - top - shown;
    if top > 0 {
        c.right(x + w - 3, y, &format!(" ▲ {top} more "), ink(T.dim));
    }
    if below > 0 {
        let yy = y + 2 + shown as i32;
        c.right(x + w - 3, yy, &format!("▼ {below} more · ↑↓"), ink(T.dim));
    }
    parts.foot.put(c, x, y + 3 + shown as i32, w, 0, foot);
}
