//! `x` on Home: the card that removes a ticket in progress from the list, its action, and the
//! way back from the tab "To take".

use vision::app::model::{App, Card};
use vision::app::msg::{Effect, Key, Msg};

use super::live_update::{actions, done};
use super::support::*;

const SIZE: (u16, u16) = (110, 32);

fn key(app: &mut App, at: f64, k: Key) -> Vec<Effect> {
    send(app, at, Msg::Key(k))
}

fn notice(app: &App) -> String {
    app.notice
        .as_ref()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

#[test]
fn x_removes_the_selected_ticket_after_enter() {
    let mut app = home(SIZE);
    assert!(actions(&key(&mut app, 3.0, Key::Char('x'))).is_empty());
    assert!(matches!(&app.card, Some(Card::Remove(card)) if card.key == "DEMO-12"));
    assert_snapshot("home_card_remove", &screen(&app));

    // Esc closes the card with no action.
    assert!(actions(&key(&mut app, 3.1, Key::Esc)).is_empty());
    assert_eq!(app.card, None);

    key(&mut app, 3.2, Key::Char('x'));
    let started = actions(&key(&mut app, 3.3, Key::Enter));
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].1.args(), ["remove", "DEMO-12"]);
    // A second Enter while it runs does nothing.
    assert!(actions(&key(&mut app, 3.4, Key::Enter)).is_empty());
    let (id, action) = started[0].clone();
    let fx = done(&mut app, 3.5, id, action, "");
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "Removed DEMO-12 from the list. Take it again to bring it back."
    );
    assert!(fx.contains(&Effect::LoadQueue), "{fx:?}");

    // The selection goes to the ticket that takes the place of the removed one.
    let rest = two_tickets().split_off(1);
    send(&mut app, 3.6, Msg::Local(Ok(local(rest, Vec::new()))));
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-7"));
}

#[test]
fn a_removed_ticket_is_in_to_take_and_enter_continues_it() {
    let mut rows = queue();
    rows[1].removed = Some("build".into());
    let mut app = home_with(SIZE, local(two_tickets(), Vec::new()), Some(rows));
    open_take(&mut app, 3.0);
    // The tracker says that it cannot start, but a take continues it.
    assert!(!screen(&app).contains("it already has an open pull request"));
    key(&mut app, 3.1, Key::Down);
    let fx = key(&mut app, 3.2, Key::Enter);
    assert!(fx.contains(&Effect::LoadResume("DEMO-9".into())), "{fx:?}");
    assert!(matches!(&app.card, Some(Card::Continue(card)) if card.key == "DEMO-9"));
}

#[test]
fn x_removes_nothing_from_the_queue_of_the_tracker() {
    let mut app = home(SIZE);
    open_take(&mut app, 3.0);
    key(&mut app, 3.1, Key::Char('x'));
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "The tracker gives this list, so x removes only a ticket in progress."
    );
}
