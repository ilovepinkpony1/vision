//! The card of `R` on Home and in the live view: the reason that stopped the tickets of the
//! group in friendly words, each ticket with its step and its title, and what Enter does. While
//! its chain runs, or after the chain failed, the card shows its steps.

use super::canvas::{ink, Canvas};
use super::cards::{show, Rows};
use super::chain_rows;
use super::theme::T;
use crate::app::chain::Owner;
use crate::app::model::{App, RetryAllCard};
use crate::app::msg::Key;
use crate::app::needs::FlagItem;

/// The width of the text of the card.
const TEXT: usize = 68;

pub fn draw(app: &App, card: &RetryAllCard, c: &mut Canvas) {
    let flag = &card.flag;
    let tickets: Vec<&FlagItem> = std::iter::once(flag).chain(&flag.same).collect();
    let all = tickets.len();
    let mut rows = Rows::default();
    rows.text(
        3,
        format!("Retry the {all} tickets that stopped for the same reason?"),
        ink(T.fg).bold(),
    );
    rows.blank();
    rows.para(
        3,
        &crate::friendly::explain(&flag.reason).headline,
        TEXT,
        ink(T.warn),
    );
    rows.blank();
    let width = |text: fn(&FlagItem) -> &str| {
        tickets
            .iter()
            .map(|f| text(f).chars().count())
            .max()
            .unwrap_or(0) as i32
    };
    let (key_w, step_w) = (width(|f| &f.ticket), width(|f| &f.step));
    for f in &tickets {
        let title = app
            .held_ticket(&f.ticket)
            .map(|h| app.title_of(h))
            .unwrap_or("");
        rows.rows.push(vec![
            (5, f.ticket.clone(), ink(T.fg).bold()),
            (7 + key_w, f.step.clone(), ink(T.fg)),
            (9 + key_w + step_w, title.to_string(), ink(T.dim)),
        ]);
    }
    rows.blank();
    rows.para(
        3,
        &format!("Enter tries the step again for each of the {all} tickets, as r does for one. Vision first makes sure that each one still waits for this reason. If one changed, Vision retries none of them."),
        TEXT,
        ink(T.dim),
    );
    rows.blank();
    // Enter retries tickets, so a click on it arms first.
    let armed = app.armed_act();
    let go = format!("retry all {all}");
    match app.chain_of(&Owner::RetryAll(card.key.clone())) {
        Some(chain) => {
            chain_rows::rows(app, chain, &mut rows, TEXT, usize::MAX);
            rows.blank();
            if chain.running() {
                rows.keys(&[("esc", "close this card; the action goes on")]);
            } else {
                rows.keys_with(
                    &[("enter", "try again"), ("esc", "close")],
                    &[Key::Enter],
                    armed,
                );
            }
        }
        None => rows.keys_with(
            &[("enter", go.as_str()), ("esc", "cancel")],
            &[Key::Enter],
            armed,
        ),
    }
    show(c, 76, &format!("Retry {all} tickets"), T.primary, rows);
}
