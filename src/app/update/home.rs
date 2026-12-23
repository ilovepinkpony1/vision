//! The keys of Home.
//!
//! `Tab` opens the next tab, and `1`, `2`, and `3` open the tabs "In progress", "To take", and
//! "Ready to merge". While the tab "Vision tasks" shows, `4` opens it: Enter opens the card of a
//! task there, and `i` starts a run of the Inspector now. Each visit of "To take" loads the queue of the tracker again. The arrows and `k`/`j` move through the rows of the open tab; Enter opens
//! the live view of a ticket in progress,
//! opens the start card of a ticket that can start, opens the start card of a ticket that is in
//! progress outside Vision (the continue card with [`Outside`]), says why another ticket cannot
//! start, and opens the continue card of a stopped or paused ticket; `n` opens the card of the
//! first thing that waits; `m` opens
//! Models and `s` opens Stats; `p` pauses the engine; `r` loads the queue again; `K` opens the
//! kill switch card; `?` shows the keys; `q` and Ctrl-C leave. `R` opens the card that retries
//! each ticket that a rule stopped for the same reason as the selected ticket. `x` opens the card
//! that removes the selected ticket in progress from the list, and Enter on a removed ticket in
//! "To take" opens its continue card. `U` opens the own
//! Claude Code session of the person about each ticket that waits, to unblock them.
//!
//! A click on a ticket selects it, and a click on the selected ticket opens it as Enter does.

use super::super::model::{
    App, Card, HomeTab, Item, KillCard, Outside, Run, Screen, StartCard, StopCard, Tone,
};
use super::super::msg::{Action, Effect, Key};
use super::super::needs::UNBLOCK;
use super::{ask_quit, cards, data, engine, models, needs, notice, resume, stats, task};
use crate::pipeline::commands::PickRow;

/// The key of the tab "Vision tasks" that starts a run of the Inspector now.
pub const INSPECT: char = 'i';

pub fn on_key(app: &mut App, key: Key, fx: &mut Vec<Effect>) {
    match key {
        Key::Up | Key::Char('k') => step(app, -1),
        Key::Down | Key::Char('j') => step(app, 1),
        Key::Enter => open(app, fx),
        Key::Tab => open_tab(app, app.next_tab(), fx),
        // A key with no tab does nothing, such as `4` while the Inspector is off.
        Key::Char(c @ '1'..='4') => {
            if let Some(tab) = app.tabs().get((c as u8 - b'1') as usize).copied() {
                open_tab(app, tab, fx);
            }
        }
        Key::Char(INSPECT) if app.home.tab == HomeTab::Tasks => {
            engine::queue_action(app, Action::Inspect);
        }
        Key::Char('R') => retry_all(app),
        Key::Char('x') => remove_card(app),
        Key::Char(UNBLOCK) => needs::start_unblock(app, fx),
        _ => common(app, key, fx),
    }
}

/// `R`: the card that retries each ticket that a rule stopped for the same reason as the
/// selected ticket in progress. A row of the queue has no flag, so it does nothing.
fn retry_all(app: &mut App) {
    let key = app.selected_index().and_then(|i| match &app.items()[i] {
        Item::Held(held) => Some(held.view.key.clone()),
        Item::Queue(_) | Item::Task(_) => None,
    });
    if let Some(key) = key {
        cards::open_retry_all(app, &key);
    }
}

/// `x`: the card that removes the selected ticket in progress from the list. The queue of "To
/// take" comes from the tracker, so `x` removes nothing there.
fn remove_card(app: &mut App) {
    let card = app.selected_index().and_then(|i| match &app.items()[i] {
        Item::Held(held) => Some(StopCard {
            key: held.view.key.clone(),
            step: held.view.step.clone().unwrap_or_default(),
            branch: held.view.branch.clone(),
            agent: held.facts.work.as_ref().map(|w| w.agent.clone()),
            run: Run::Idle,
        }),
        Item::Queue(_) | Item::Task(_) => None,
    });
    match card {
        Some(card) => app.card = Some(Card::Remove(card)),
        None if app.home.tab == HomeTab::Take => notice(
            app,
            "The tracker gives this list, so x removes only a ticket in progress.",
            Tone::Info,
        ),
        None => {}
    }
}

/// Opens a tab of Home. The selection stays when its ticket is in that tab; else the first row
/// of the tab is selected. Each visit of the tab "To take" loads the queue of the tracker
/// again, so that it shows fresh tickets. A load that runs already is enough, so a quick
/// second visit asks for no second load.
pub fn open_tab(app: &mut App, tab: HomeTab, fx: &mut Vec<Effect>) {
    if tab == HomeTab::Take && !app.queue.loading() {
        data::load_queue(app, fx);
    }
    app.home.tab = tab;
    app.home.chosen = true;
    let keys: Vec<String> = app.items().iter().map(|i| i.key().to_string()).collect();
    let stays = app
        .home
        .selected
        .as_ref()
        .is_some_and(|key| keys.contains(key));
    if !stays {
        app.home.selected = keys.first().cloned();
    }
}

/// A click on the ticket `key`: the first click selects it, and a click on the selected ticket
/// opens it as Enter does.
pub fn click_row(app: &mut App, key: &str, fx: &mut Vec<Effect>) {
    if app.screen != Screen::Home || app.card.is_some() {
        return;
    }
    if app.home.selected.as_deref() == Some(key) {
        open(app, fx);
    } else if app.items().iter().any(|i| i.key() == key) {
        app.home.selected = Some(key.to_string());
    }
}

/// The keys that work on each screen.
fn common(app: &mut App, key: Key, fx: &mut Vec<Effect>) {
    match key {
        Key::Char('n') => needs::open(app, None, fx),
        Key::Char('m') => models::open(app, fx),
        Key::Char('s') => stats::open(app, fx),
        Key::Char('p') => engine::toggle_pause(app),
        Key::Char('r') => data::load_queue(app, fx),
        Key::Char('K') => {
            app.card = Some(Card::Kill(KillCard {
                turn_on: app.off(),
                run: Run::Idle,
            }))
        }
        Key::Char('?') => app.card = Some(Card::Help),
        Key::Char('q') => ask_quit(app, fx),
        _ => {}
    }
}

fn step(app: &mut App, by: i32) {
    let keys: Vec<String> = app.items().iter().map(|i| i.key().to_string()).collect();
    if keys.is_empty() {
        return;
    }
    let at = app.selected_index().map_or(-1, |i| i as i32);
    let next = (at + by).clamp(0, keys.len() as i32 - 1) as usize;
    app.home.selected = Some(keys[next].clone());
}

fn open(app: &mut App, fx: &mut Vec<Effect>) {
    let Some(index) = app.selected_index() else {
        return;
    };
    enum Choice {
        Task(Box<crate::inspector::tasks::Task>),
        Continue(String),
        /// A ticket that the person removed: its key, its title, and its step.
        Back(String, String, String),
        Detail(String),
        Start(Box<StartCard>),
        Outside(String, String, Outside),
        Cannot(String),
    }
    let choice = match &app.items()[index] {
        Item::Task(found) => Choice::Task(Box::new((*found).clone())),
        Item::Held(held) if resume::continues(&held.view.flags) => {
            Choice::Continue(held.view.key.clone())
        }
        Item::Held(held) => Choice::Detail(held.view.key.clone()),
        Item::Queue(PickRow {
            key,
            title,
            removed: Some(step),
            ..
        }) => Choice::Back(key.clone(), title.clone(), step.clone()),
        Item::Queue(row) if row.eligible => Choice::Start(Box::new(StartCard {
            key: row.key.clone(),
            title: row.title.clone(),
            info: None,
            run: Run::Idle,
            since: app.clock.elapsed,
        })),
        Item::Queue(row) if row.outside() => Choice::Outside(
            row.key.clone(),
            row.title.clone(),
            Outside {
                branch: row.branch.clone().unwrap_or_default(),
                pr: row.pr,
                status: row.status.clone(),
            },
        ),
        Item::Queue(row) => {
            let reason = if row.reason.trim().is_empty() {
                "the tracker gave no reason".to_string()
            } else {
                row.reason.trim().trim_start_matches("no: ").to_string()
            };
            Choice::Cannot(format!("{} cannot start: {reason}", row.key))
        }
    };
    match choice {
        Choice::Task(found) => task::open(app, *found),
        Choice::Continue(key) => resume::open_held(app, &key, fx),
        Choice::Back(key, title, step) => resume::open(app, &key, &title, &step, true, fx),
        Choice::Detail(key) => super::live::open(app, &key, fx),
        Choice::Start(card) => {
            fx.push(Effect::LoadStartInfo(card.key.clone()));
            app.card = Some(Card::Start(*card));
        }
        Choice::Outside(key, title, outside) => {
            resume::open_outside(app, &key, &title, outside, fx)
        }
        Choice::Cannot(text) => notice(app, text, Tone::Info),
    }
}
