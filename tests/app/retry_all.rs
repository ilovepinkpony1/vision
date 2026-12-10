//! `R` on Home and in the live view: the mark of the tickets that a rule stopped for the same
//! reason, the hint of the key, the card that lists them, the chain of its Enter with a check
//! of each ticket before the first retry, and a ticket that changed after the card showed it.

use vision::app::chain::{Check, CheckFacts, Owner};
use vision::app::model::{App, Card, Held};
use vision::app::msg::{Effect, Key, Msg};
use vision::snapshot::{Need, NeedKind};

use super::live_support::{events, flag, live, resting};
use super::need_support::{drive, jobs, VPN};
use super::support::*;

const SIZE: (u16, u16) = (110, 32);

/// The reason of a ticket that stopped for a cause of its own.
const OWN: &str =
    "the end fact job:precheck did not hold after a resume: jest failed on the changed files";

fn check(name: &str, app: &App) {
    assert_snapshot(name, &screen(app));
}

fn key(app: &mut App, at: f64, k: Key) -> Vec<Effect> {
    send(app, at, Msg::Key(k))
}

fn notice(app: &App) -> String {
    app.notice
        .as_ref()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

/// A ticket in progress at the step `regression` that a rule stopped with `reason`.
fn stopped_by(key: &str, title: &str, reason: &str) -> Held {
    let mut held = resting("regression");
    held.view.key = key.into();
    held.view.title = Some(title.into());
    held.facts.key = key.into();
    held.view.flags.push(flag("needs-you", reason));
    held.needs_you = true;
    held
}

fn flag_need(key: &str, reason: &str) -> Need {
    Need {
        kind: NeedKind::Flag,
        ticket: Some(key.into()),
        id: "needs-you".into(),
        text: format!("needs-you at the step regression: {reason}"),
    }
}

/// DEMO-12 and DEMO-7 stopped for the same reason, DEMO-15 for its own.
fn three() -> (Vec<Held>, Vec<Need>) {
    let tickets = vec![
        stopped_by(
            "DEMO-12",
            "Export the report of the month as a CSV file",
            VPN,
        ),
        stopped_by("DEMO-7", "Show the totals under the table of orders", VPN),
        stopped_by(
            "DEMO-15",
            "Keep the filter of the list when the page loads again",
            OWN,
        ),
    ];
    let needs = vec![
        flag_need("DEMO-12", VPN),
        flag_need("DEMO-7", VPN),
        flag_need("DEMO-15", OWN),
    ];
    (tickets, needs)
}

fn home_of_three() -> App {
    let (tickets, needs) = three();
    home_with(SIZE, local(tickets, needs), Some(queue()))
}

/// The facts of a ticket that still waits with the flag that the card showed.
fn still(check: &Check) -> CheckFacts {
    match check {
        Check::Flag { step, reason, .. } => CheckFacts {
            step: Some(step.clone()),
            flags: vec!["needs-you".into()],
            reason: Some(reason.clone()),
            ..CheckFacts::default()
        },
        other => panic!("not the check of a flag: {other:?}"),
    }
}

#[test]
fn home_marks_the_tickets_that_stopped_for_the_same_reason_and_names_r() {
    let app = home_of_three();
    assert_eq!(app.same_reason("DEMO-12"), ["DEMO-7"]);
    assert_eq!(app.same_reason("DEMO-7"), ["DEMO-12"]);
    assert!(app.same_reason("DEMO-15").is_empty());
    check("home_same_reason", &app);

    // A ticket that the person took over joins no group, because its retry would end the pause.
    let (mut tickets, needs) = three();
    tickets[1]
        .view
        .flags
        .push(flag("paused", "you took over the session"));
    let app = home_with(SIZE, local(tickets, needs), Some(queue()));
    assert!(app.same_reason("DEMO-12").is_empty());
    assert!(app.same_reason("DEMO-7").is_empty());

    // The hint of R shows only while a ticket of a group is selected.
    let mut app = home_of_three();
    key(&mut app, 3.0, Key::Down);
    key(&mut app, 3.1, Key::Down);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-15"));
    let text = screen(&app);
    assert!(!text.contains("R retry all"), "{text}");
    assert!(jobs(&key(&mut app, 3.2, Key::Char('R'))).is_empty());
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "No other ticket stopped for the same reason as DEMO-15, so R has nothing to retry."
    );
}

#[test]
fn r_on_home_opens_the_card_of_the_group_and_enter_retries_each_ticket() {
    let mut app = home_of_three();
    key(&mut app, 3.0, Key::Char('R'));
    let Some(Card::RetryAll(card)) = &app.card else {
        panic!("no card of R: {:?}", app.card);
    };
    assert_eq!(card.key, "DEMO-12");
    check("retry_all_card", &app);

    let fx = key(&mut app, 3.1, Key::Enter);
    let done = drive(&mut app, 3.2, fx, None, still);
    let read: Vec<&str> = done.checks.iter().map(Check::ticket).collect();
    assert_eq!(read, ["DEMO-12", "DEMO-7"]);
    assert_eq!(
        done.actions,
        [
            vec!["retry".to_string(), "DEMO-12".into()],
            vec!["retry".to_string(), "DEMO-7".into()],
        ]
    );
    assert_eq!(app.card, None, "the card closes after the chain");
    assert_eq!(app.chain, None);
    assert_eq!(
        notice(&app),
        "DEMO-12 and DEMO-7 go on at the step regression."
    );
}

#[test]
fn the_card_of_r_retries_none_when_a_ticket_changed_after_it_showed() {
    let moved = |check: &Check| {
        let mut facts = still(check);
        if check.ticket() == "DEMO-7" {
            facts.flags.clear();
        }
        facts
    };
    let mut app = home_of_three();
    key(&mut app, 3.0, Key::Char('R'));
    let fx = key(&mut app, 3.1, Key::Enter);
    let done = drive(&mut app, 3.2, fx, None, moved);
    assert!(done.actions.is_empty(), "{done:?}");
    assert_eq!(app.card, None);
    assert_eq!(app.chain, None);
    assert_eq!(
        notice(&app),
        "DEMO-7 no longer waits for you, so Vision retried none of the tickets."
    );

    // A step that fails keeps the card, with the reason and what is true now.
    let mut app = home_of_three();
    key(&mut app, 3.0, Key::Char('R'));
    let fx = key(&mut app, 3.1, Key::Enter);
    drive(&mut app, 3.2, fx, Some("retry"), still);
    assert!(
        matches!(&app.card, Some(Card::RetryAll(_))),
        "{:?}",
        app.card
    );
    let text = screen(&app);
    assert!(text.contains("enter try again"), "{text}");
    assert!(
        text.contains("DEMO-12 and DEMO-7 still wait for you."),
        "{text}"
    );
    key(&mut app, 3.3, Key::Esc);
    assert_eq!(app.card, None);
    assert_eq!(app.chain, None, "Esc drops the chain that ended");
}

#[test]
fn the_live_view_names_the_other_tickets_and_r_opens_the_same_card() {
    let (tickets, needs) = three();
    let mut app = live(SIZE, tickets, needs, events());
    check("live_same_reason", &app);
    key(&mut app, 3.0, Key::Char('R'));
    assert!(
        matches!(&app.card, Some(Card::RetryAll(card)) if card.key == "DEMO-12"),
        "{:?}",
        app.card
    );
    assert_eq!(
        app.chain_of(&Owner::RetryAll("DEMO-12".into())),
        None,
        "the card starts nothing before Enter"
    );
    key(&mut app, 3.1, Key::Esc);
    assert_eq!(app.card, None);

    // A ticket that stopped for a reason of its own: R says so, and NOW has no hint of it.
    let (mut tickets, needs) = three();
    tickets.rotate_left(2);
    let mut app = live(SIZE, tickets, needs, events());
    assert!(!screen(&app).contains("R retry all"));
    key(&mut app, 3.0, Key::Char('R'));
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "No other ticket stopped for the same reason as DEMO-15, so R has nothing to retry."
    );
}
