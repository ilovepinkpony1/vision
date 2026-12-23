//! The update of the live view: each key gives the right change of the model and the right
//! effects, the cards run their actions through the queue of the worker, the line of `t` edits
//! and sends its text, the pager moves and opens the events of a turn, and the data loads again
//! each second.

use vision::app::model::{App, Card, Run, Screen};
use vision::app::msg::{Action, ChildResult, Effect, JobDone, JobKind, Key, Msg};
use vision::app::pager::{PagerKind, PagerState};

use super::live_support::*;
use super::support::*;

const SIZE: (u16, u16) = (110, 32);

/// A message to the update, with the refresh of the local data left out of the effects.
fn send(app: &mut App, at: f64, msg: Msg) -> Vec<Effect> {
    let mut fx = super::support::send(app, at, msg);
    fx.retain(|e| *e != Effect::LoadLocal);
    fx
}

/// A key, with the load of the data of each second left out of the effects: its own test
/// checks it.
fn key(app: &mut App, at: f64, k: Key) -> Vec<Effect> {
    let mut fx = send(app, at, Msg::Key(k));
    fx.retain(|e| !matches!(e, Effect::LoadTicket(_)));
    fx
}

/// The actions that the effects start.
pub fn actions(effects: &[Effect]) -> Vec<(u64, Action)> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Run(job) => match &job.kind {
                JobKind::Action(action) => Some((job.id, action.clone())),
                JobKind::Pass => None,
            },
            _ => None,
        })
        .collect()
}

/// Ends a job with this output.
pub fn done(app: &mut App, at: f64, id: u64, action: Action, stdout: &str) -> Vec<Effect> {
    send(
        app,
        at,
        Msg::JobDone(JobDone {
            id,
            kind: JobKind::Action(action),
            result: ChildResult {
                code: Some(0),
                stdout: stdout.into(),
                ..ChildResult::default()
            },
        }),
    )
}

fn notice(app: &App) -> String {
    app.notice
        .as_ref()
        .map(|n| n.text.clone())
        .unwrap_or_default()
}

/// A model with the live view of a resting ticket at this step, with these flags.
fn resting_live(step: &str, flags: &[(&str, &str)]) -> App {
    let mut held = resting(step);
    for (name, reason) in flags {
        held.view.flags.push(flag(name, reason));
    }
    live(SIZE, vec![held], Vec::new(), events())
}

#[test]
fn the_arrows_scroll_the_activity_and_g_goes_back_to_its_end() {
    let mut app = working_live((100, 20));
    let feed = |app: &App| app.live.as_ref().unwrap().feed.clone();
    assert!(feed(&app).follow);
    key(&mut app, 3.0, Key::Up);
    key(&mut app, 3.1, Key::Char('k'));
    assert!(!feed(&app).follow);
    assert_eq!(feed(&app).back, 2);
    key(&mut app, 3.2, Key::Char('j'));
    assert_eq!(feed(&app).back, 1);
    key(&mut app, 3.3, Key::Down);
    assert!(feed(&app).follow, "the end follows again");
    key(&mut app, 3.4, Key::PageUp);
    let back = feed(&app).back;
    assert!(back > 1, "a page moves more than one line: {back}");
    key(&mut app, 3.5, Key::PageDown);
    assert_eq!(feed(&app).back, 0);
    key(&mut app, 3.6, Key::Up);
    key(&mut app, 3.7, Key::Char('G'));
    assert!(feed(&app).follow);
    key(&mut app, 3.8, Key::Up);
    key(&mut app, 3.9, Key::End);
    assert!(feed(&app).follow);
}

#[test]
fn new_lines_keep_a_scrolled_feed_in_place() {
    let mut app = working_live((100, 20));
    key(&mut app, 3.0, Key::Up);
    let back = app.live.as_ref().unwrap().feed.back;
    let lines = vision::app::update::live::feed_lines(&app);
    // A text of the agent in several lines: the view keeps its place by each new line.
    let mut batch = batches(vec![(1520, events().remove(3).1)]).remove(0);
    batch.at = at(1520);
    send(
        &mut app,
        3.1,
        Msg::Stream {
            key: "DEMO-12".into(),
            batch,
        },
    );
    let added = vision::app::update::live::feed_lines(&app) - lines;
    assert!(added > 1, "{added}");
    assert_eq!(app.live.as_ref().unwrap().feed.back, back + added);
    // A tool call adds no line, so the place stays.
    let back = app.live.as_ref().unwrap().feed.back;
    let mut batch = batches(vec![(1530, events().remove(1).1)]).remove(0);
    batch.at = at(1530);
    send(
        &mut app,
        3.15,
        Msg::Stream {
            key: "DEMO-12".into(),
            batch,
        },
    );
    assert_eq!(app.live.as_ref().unwrap().feed.back, back);
    // The events of another ticket do not reach the feed.
    let before = app.live.as_ref().unwrap().feed.len();
    send(
        &mut app,
        3.2,
        Msg::Stream {
            key: "DEMO-7".into(),
            batch: batches(events()).remove(2),
        },
    );
    assert_eq!(app.live.as_ref().unwrap().feed.len(), before);
}

#[test]
fn the_data_loads_again_each_second_while_the_view_is_open() {
    let mut app = working_live(SIZE);
    // The data came at 2.1: no load before 3.1.
    let fx = send(&mut app, 3.0, Msg::Tick);
    assert!(!fx.contains(&Effect::LoadTicket("DEMO-12".into())));
    let fx = send(&mut app, 3.2, Msg::Tick);
    assert!(fx.contains(&Effect::LoadTicket("DEMO-12".into())));
    // While it loads, no second load starts.
    let fx = send(&mut app, 4.5, Msg::Tick);
    assert!(!fx.contains(&Effect::LoadTicket("DEMO-12".into())));
    // The data of another ticket changes nothing.
    let other = data_of(&resting("done"), &[]);
    send(
        &mut app,
        4.6,
        Msg::Ticket {
            key: "DEMO-7".into(),
            data: Box::new(Ok(other)),
        },
    );
    assert!(app.live.as_ref().unwrap().data.loading());
    // A failed load keeps the data and shows the error.
    send(
        &mut app,
        4.7,
        Msg::Ticket {
            key: "DEMO-12".into(),
            data: Box::new(Err("the ledger is busy".into())),
        },
    );
    let live = app.live.as_ref().unwrap();
    assert!(live.data.data.is_some());
    assert_eq!(live.data.error.as_deref(), Some("the ledger is busy"));
    // Home does not load the ticket.
    key(&mut app, 4.8, Key::Esc);
    let fx = send(&mut app, 9.0, Msg::Tick);
    assert!(!fx.iter().any(|e| matches!(e, Effect::LoadTicket(_))));
}

#[test]
fn a_load_of_the_view_that_found_no_change_keeps_its_data() {
    let mut app = working_live(SIZE);
    let fx = send(&mut app, 3.2, Msg::Tick);
    assert!(fx.contains(&Effect::LoadTicket("DEMO-12".into())));
    let live = app.live.as_ref().unwrap();
    let (data, feed) = (live.data.data.clone(), live.feed.clone());
    send(
        &mut app,
        3.3,
        Msg::TicketSame {
            key: "DEMO-12".into(),
        },
    );
    let live = app.live.as_ref().unwrap();
    assert!(!live.data.loading());
    assert_eq!(live.data.data, data);
    assert_eq!(live.feed, feed);
    // The answer for another ticket ends no load of this one.
    let fx = send(&mut app, 4.4, Msg::Tick);
    assert!(fx.contains(&Effect::LoadTicket("DEMO-12".into())));
    send(
        &mut app,
        4.5,
        Msg::TicketSame {
            key: "DEMO-7".into(),
        },
    );
    assert!(app.live.as_ref().unwrap().data.loading());
}

#[test]
fn the_feed_keeps_the_last_lines_of_a_long_timeline() {
    let mut app = working_live(SIZE);
    let mut data = app.live.as_ref().unwrap().data.data.clone().unwrap();
    let first = data.timeline[0].clone();
    let mut long = Vec::new();
    for n in 0..(vision::app::feed::KEEP_LEDGER + 50) {
        let mut entry = first.clone();
        entry.at = format!("2026-11-16T10:{:02}:{:02}Z", n / 60, n % 60);
        entry.text = format!("line {n}");
        long.push(entry);
    }
    data.timeline = long;
    send(
        &mut app,
        3.0,
        Msg::Ticket {
            key: "DEMO-12".into(),
            data: Box::new(Ok(data.clone())),
        },
    );
    // The feed has the words of the last lines only, as it had when each line got its words.
    let mut feed = vision::app::feed::Feed::default();
    let moments: Vec<_> = data
        .timeline
        .iter()
        .filter(|e| vision::app::moments::in_feed(e))
        .map(|e| {
            (
                vision::util::time::parse_rfc3339(&e.at).ok(),
                vision::app::moments::moment(e),
            )
        })
        .collect();
    feed.set_moments(&moments);
    // The tab You has only these lines of the ledger: no line of a stream file is an action of
    // the person.
    let you = vision::app::feed::Filter::You;
    assert_eq!(vision::app::moments::moment(&first).filter, you);
    let live = app.live.as_ref().unwrap();
    assert_eq!(live.feed.lines(80, 0, you), feed.lines(80, 0, you));
    assert_eq!(
        live.feed.counts()[you.index()],
        vision::app::feed::KEEP_LEDGER
    );
    assert_eq!(live.feed.lines(80, 0, you)[0].time, "10:00:50");
}

#[test]
fn n_opens_the_card_of_the_needs_of_the_ticket_or_says_that_nothing_waits() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('n'));
    assert_eq!(app.card, None);
    assert_eq!(notice(&app), "Nothing waits for you.");

    let held = needing(
        "DEMO-12",
        "Export the report of the month as a CSV file",
        "build",
    );
    let mut app = live(SIZE, vec![held], vec![card_need("DEMO-12")], events());
    key(&mut app, 3.0, Key::Char('n'));
    let Some(Card::Need(card)) = &app.card else {
        panic!("no card of the needs: {:?}", app.card);
    };
    assert_eq!(card.scope.as_deref(), Some("DEMO-12"));
    key(&mut app, 3.1, Key::Esc);
    assert_eq!(app.card, None);
    assert!(matches!(app.screen, Screen::Live { .. }));
}

#[test]
fn x_opens_the_stop_card_and_enter_runs_stop() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('x'));
    let Some(Card::Stop(card)) = &app.card else {
        panic!("no stop card: {:?}", app.card);
    };
    assert_eq!(card.key, "DEMO-12");
    assert_eq!(card.agent.as_deref(), Some("builder"));
    let fx = key(&mut app, 3.1, Key::Enter);
    let started = actions(&fx);
    assert_eq!(
        started.iter().map(|a| a.1.clone()).collect::<Vec<_>>(),
        vec![Action::Stop {
            key: "DEMO-12".into()
        }]
    );
    assert_eq!(started[0].1.args(), ["stop", "DEMO-12"]);
    // A second Enter while it runs does nothing.
    assert!(actions(&key(&mut app, 3.2, Key::Enter)).is_empty());
    let (id, action) = started[0].clone();
    done(&mut app, 3.3, id, action, "");
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "Stopped DEMO-12. Its branch stays in its clone. Press Enter to continue it."
    );
    assert!(matches!(app.screen, Screen::Live { .. }), "the view stays");

    // Esc closes the card with no action.
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('x'));
    assert!(actions(&key(&mut app, 3.1, Key::Esc)).is_empty());
    assert_eq!(app.card, None);
}

#[test]
fn x_on_a_stopped_or_done_ticket_only_says_why() {
    let mut app = resting_live("review", &[("stopped", "you stopped it")]);
    key(&mut app, 3.0, Key::Char('x'));
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "DEMO-12 is already stopped. Press Enter to continue it."
    );

    let held = resting("done");
    let mut app = live(SIZE, vec![held.clone()], Vec::new(), Vec::new());
    let mut data = data_of(&held, &[]);
    data.facts.finished = true;
    send(
        &mut app,
        2.6,
        Msg::Ticket {
            key: "DEMO-12".into(),
            data: Box::new(Ok(data)),
        },
    );
    key(&mut app, 3.0, Key::Char('x'));
    assert_eq!(
        notice(&app),
        "DEMO-12 is done, so there is nothing to stop."
    );
    key(&mut app, 3.1, Key::Char('t'));
    assert_eq!(app.live.as_ref().unwrap().tell, None);
    assert_eq!(notice(&app), "DEMO-12 is done, so no turn reads a message.");
    key(&mut app, 3.2, Key::Char('o'));
    assert_eq!(
        notice(&app),
        "DEMO-12 is not in progress, so its session does not open here."
    );
}

#[test]
fn r_retries_a_ticket_that_waits_for_the_person() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('r'));
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "DEMO-12 does not wait for you, so there is nothing to retry."
    );

    let mut app = resting_live("build", &[("needs-you", "the proof did not pass")]);
    key(&mut app, 3.0, Key::Char('r'));
    let Some(Card::Retry(card)) = &app.card else {
        panic!("no retry card: {:?}", app.card);
    };
    assert!(!card.paused);
    assert_eq!(card.reason.as_deref(), Some("the proof did not pass"));
    let fx = key(&mut app, 3.1, Key::Enter);
    let started = actions(&fx);
    assert_eq!(
        started[0].1,
        Action::Retry {
            key: "DEMO-12".into()
        }
    );
    let (id, action) = started[0].clone();
    let fx = done(&mut app, 3.2, id, action, "");
    assert_eq!(notice(&app), "DEMO-12 goes on. A pass runs now.");
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Run(job) if job.kind == JobKind::Pass)),
        "a pass runs after the action: {fx:?}"
    );

    let mut app = resting_live("build", &[("paused", "you took over the session")]);
    key(&mut app, 3.0, Key::Char('r'));
    let Some(Card::Retry(card)) = &app.card else {
        panic!("no retry card: {:?}", app.card);
    };
    assert!(card.paused);
}

#[test]
fn c_on_the_retry_card_opens_the_session_of_the_person_and_the_card_stays() {
    let mut app = resting_live("build", &[("needs-you", "the proof did not pass")]);
    key(&mut app, 3.0, Key::Char('r'));
    let fx = key(&mut app, 3.1, Key::Char('C'));
    assert_eq!(fx, [Effect::Discuss("DEMO-12".into())]);
    assert!(matches!(&app.card, Some(Card::Retry(_))), "{:?}", app.card);
    assert_eq!(
        notice(&app),
        "Vision writes a brief of DEMO-12 and opens your session about it in Herdr."
    );
    // A second C while the session opens starts nothing.
    assert!(key(&mut app, 3.2, Key::Char('C')).is_empty());
    assert_eq!(notice(&app), "Your session about DEMO-12 opens already.");
    // The retry itself still runs with Enter.
    let started = actions(&key(&mut app, 3.3, Key::Enter));
    assert_eq!(
        started[0].1,
        Action::Retry {
            key: "DEMO-12".into()
        }
    );
}

#[test]
fn enter_on_a_stopped_ticket_opens_the_continue_card() {
    let mut app = working_live(SIZE);
    assert!(actions(&key(&mut app, 3.0, Key::Enter)).is_empty());
    assert_eq!(app.card, None, "Enter does nothing while a turn runs");

    let mut app = resting_live("review", &[("stopped", "you stopped it")]);
    let fx = key(&mut app, 3.0, Key::Enter);
    assert!(fx.contains(&Effect::LoadResume("DEMO-12".into())), "{fx:?}");
    let Some(Card::Continue(card)) = &app.card else {
        panic!("no continue card: {:?}", app.card);
    };
    assert_eq!(
        (card.key.as_str(), card.stored.as_str()),
        ("DEMO-12", "review")
    );
    assert!(card.stopped);
    // Enter before the read ends does nothing.
    assert!(actions(&key(&mut app, 3.05, Key::Enter)).is_empty());
    read_resume(
        &mut app,
        3.1,
        "DEMO-12",
        Ok(continue_view("DEMO-12", "review", Some("comments"), true)),
    );
    let fx = key(&mut app, 3.2, Key::Enter);
    assert_eq!(
        actions(&fx)[0].1,
        Action::TakeAt {
            key: "DEMO-12".into(),
            step: "comments".into()
        }
    );

    // Over the live view of its ticket, the card has no key v, and v only closes it.
    let mut app = resting_live("review", &[("stopped", "you stopped it")]);
    key(&mut app, 3.0, Key::Enter);
    assert!(!super::support::screen(&app).contains("v live view"));
    let fx = key(&mut app, 3.1, Key::Char('v'));
    assert_eq!(app.card, None);
    assert!(matches!(&app.screen, Screen::Live { key } if key == "DEMO-12"));
    assert!(fx.is_empty(), "{fx:?}");
}

#[test]
fn enter_on_a_paused_ticket_opens_the_continue_card_and_r_retries_with_no_rule() {
    let mut app = resting_live("review", &[("paused", "you took over the session")]);
    let fx = key(&mut app, 3.0, Key::Enter);
    assert!(fx.contains(&Effect::LoadResume("DEMO-12".into())), "{fx:?}");
    let Some(Card::Continue(card)) = &app.card else {
        panic!("no continue card: {:?}", app.card);
    };
    assert!(!card.stopped);
    read_resume(
        &mut app,
        3.1,
        "DEMO-12",
        Ok(continue_view("DEMO-12", "review", Some("comments"), false)),
    );
    // The person picks the stored step, five steps up: the paused ticket goes on there with
    // retry --step.
    for i in 0..5 {
        key(&mut app, 3.2 + f64::from(i) / 100.0, Key::Up);
    }
    let fx = key(&mut app, 3.6, Key::Enter);
    assert_eq!(
        actions(&fx)[0].1,
        Action::RetryAt {
            key: "DEMO-12".into(),
            step: "review".into()
        }
    );

    // r is a plain retry: its card runs `vision retry`, and no rule runs.
    let mut app = resting_live("review", &[("paused", "you took over the session")]);
    let fx = key(&mut app, 3.0, Key::Char('r'));
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::LoadResume(_))),
        "{fx:?}"
    );
    assert!(matches!(&app.card, Some(Card::Retry(card)) if card.paused));
    let fx = key(&mut app, 3.1, Key::Enter);
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::LoadResume(_))),
        "{fx:?}"
    );
    assert_eq!(
        actions(&fx)[0].1,
        Action::Retry {
            key: "DEMO-12".into()
        }
    );
}

#[test]
fn o_on_a_running_turn_offers_tell_and_stop() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('o'));
    let Some(Card::Open(card)) = &app.card else {
        panic!("no open card: {:?}", app.card);
    };
    assert_eq!(card.running.as_deref(), Some("builder"));
    // Enter does not open a session while a turn runs in it.
    assert!(key(&mut app, 3.1, Key::Enter).is_empty());
    assert!(matches!(app.card, Some(Card::Open(_))));
    key(&mut app, 3.2, Key::Char('t'));
    assert_eq!(app.card, None);
    assert!(app.live.as_ref().unwrap().tell.is_some());

    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('o'));
    key(&mut app, 3.1, Key::Char('x'));
    assert!(matches!(app.card, Some(Card::Stop(_))));
}

#[test]
fn o_on_a_turn_in_a_herdr_pane_opens_it_in_herdr_and_stops_nothing() {
    let mut app = working_live(SIZE);
    if let Some(local) = app.local.data.as_mut() {
        local.panes = vec!["DEMO-12".into()];
    }
    let fx = key(&mut app, 3.0, Key::Char('o'));
    assert_eq!(app.card, None, "no card: the turn goes on");
    let started = actions(&fx);
    let action = Action::OpenInHerdr {
        key: "DEMO-12".into(),
    };
    assert_eq!(started[0].1, action);
    assert_eq!(action.args(), ["open", "DEMO-12", "--herdr"]);
    done(&mut app, 3.1, started[0].0, action, "");
    assert_eq!(
        notice(&app),
        "DEMO-12 is open in its Herdr window. Type into the pane to talk to the agent."
    );
}

#[test]
fn o_on_a_resting_ticket_opens_the_session_and_the_card_after_it_retries() {
    let mut app = resting_live("build", &[]);
    key(&mut app, 3.0, Key::Char('o'));
    let Some(Card::Open(card)) = &app.card else {
        panic!("no open card: {:?}", app.card);
    };
    assert_eq!(card.running, None);
    assert_eq!(card.last.as_deref(), Some("builder"));
    let fx = key(&mut app, 3.1, Key::Enter);
    assert_eq!(fx, vec![Effect::OpenSession("DEMO-12".into())]);
    assert_eq!(app.card, None);

    send(
        &mut app,
        9.0,
        Msg::SessionEnded {
            key: "DEMO-12".into(),
            result: ChildResult {
                code: Some(0),
                ..ChildResult::default()
            },
        },
    );
    let Some(Card::Opened(card)) = &app.card else {
        panic!("no card after the session: {:?}", app.card);
    };
    assert_eq!(card.code, Some(0));
    assert_eq!(card.error, None);
    // Enter opens the continue card of the paused ticket. With no suggestion, the stored step
    // is selected, and Enter continues there.
    let fx = key(&mut app, 9.1, Key::Enter);
    assert!(fx.contains(&Effect::LoadResume("DEMO-12".into())), "{fx:?}");
    assert!(matches!(&app.card, Some(Card::Continue(c)) if !c.stopped));
    read_resume(
        &mut app,
        9.2,
        "DEMO-12",
        Ok(continue_view("DEMO-12", "build", None, false)),
    );
    let fx = key(&mut app, 9.3, Key::Enter);
    assert_eq!(
        actions(&fx)[0].1,
        Action::RetryAt {
            key: "DEMO-12".into(),
            step: "build".into()
        }
    );

    // A session that failed names its error, and Esc keeps the ticket paused.
    let mut app = resting_live("build", &[]);
    send(
        &mut app,
        9.0,
        Msg::SessionEnded {
            key: "DEMO-12".into(),
            result: ChildResult {
                code: Some(1),
                stderr: "vision: DEMO-12 has no session to open.\n".into(),
                ..ChildResult::default()
            },
        },
    );
    let Some(Card::Opened(card)) = &app.card else {
        panic!()
    };
    assert_eq!(card.code, Some(1));
    assert!(card
        .error
        .as_deref()
        .unwrap()
        .contains("no session to open"));
    assert!(actions(&key(&mut app, 9.1, Key::Esc)).is_empty());
    assert_eq!(app.card, None);
}

#[test]
fn o_on_a_ticket_with_no_turn_says_so() {
    let mut held = resting("refine");
    held.facts.turns = 0;
    let mut app = live(SIZE, vec![held.clone()], Vec::new(), Vec::new());
    let mut data = data_of(&held, &[]);
    data.timeline.retain(|e| e.source != "turn");
    send(
        &mut app,
        2.6,
        Msg::Ticket {
            key: "DEMO-12".into(),
            data: Box::new(Ok(data)),
        },
    );
    key(&mut app, 3.0, Key::Char('o'));
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "DEMO-12 has no turn yet, so there is no session to open."
    );
}

#[test]
fn the_line_of_t_edits_and_sends_its_text() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('t'));
    for c in "keep  old".chars() {
        key(&mut app, 3.1, Key::Char(c));
    }
    let line = |app: &App| app.live.as_ref().unwrap().tell.clone().unwrap();
    assert_eq!(line(&app).text(), "keep  old");
    key(&mut app, 3.2, Key::Left);
    key(&mut app, 3.2, Key::Left);
    key(&mut app, 3.2, Key::Left);
    key(&mut app, 3.3, Key::Backspace);
    assert_eq!(line(&app).text(), "keep old");
    key(&mut app, 3.4, Key::Home);
    key(&mut app, 3.4, Key::Delete);
    key(&mut app, 3.4, Key::Char('K'));
    key(&mut app, 3.5, Key::End);
    key(&mut app, 3.5, Key::Right);
    send(&mut app, 3.6, Msg::Paste(" export\nas it is".into()));
    assert_eq!(line(&app).text(), "Keep old export as it is");
    // q and the other keys of the view are letters of the line.
    key(&mut app, 3.7, Key::Char('q'));
    assert_eq!(app.card, None);
    key(&mut app, 3.7, Key::Backspace);
    let fx = key(&mut app, 3.8, Key::Enter);
    let started = actions(&fx);
    let action = Action::Tell {
        key: "DEMO-12".into(),
        text: "Keep old export as it is".into(),
    };
    assert_eq!(started[0].1, action);
    assert_eq!(
        action.args(),
        ["tell", "DEMO-12", "--", "Keep old export as it is"]
    );
    assert_eq!(app.live.as_ref().unwrap().tell, None);
    done(
        &mut app,
        3.9,
        started[0].0,
        action,
        "Sent to the running turn of DEMO-12.\n",
    );
    assert_eq!(
        notice(&app),
        "Sent to the running turn of DEMO-12. The agent reads it at its next tool step."
    );
}

#[test]
fn a_text_for_a_ticket_with_no_running_turn_waits_for_its_next_turn() {
    let mut app = resting_live("build", &[]);
    key(&mut app, 3.0, Key::Char('t'));
    key(&mut app, 3.1, Key::Char('a'));
    let fx = key(&mut app, 3.2, Key::Enter);
    let (id, action) = actions(&fx).remove(0);
    done(
        &mut app,
        3.3,
        id,
        action,
        "Kept for the next turn of DEMO-12.\n",
    );
    assert_eq!(
        notice(&app),
        "No turn of DEMO-12 runs now, so your text waits for its next turn."
    );
}

#[test]
fn an_empty_line_sends_nothing_and_esc_or_ctrl_c_cancel_it() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('t'));
    key(&mut app, 3.1, Key::Char(' '));
    let fx = key(&mut app, 3.2, Key::Enter);
    assert!(actions(&fx).is_empty());
    assert_eq!(notice(&app), "The line was empty, so nothing was sent.");

    key(&mut app, 3.3, Key::Char('t'));
    key(&mut app, 3.4, Key::Char('a'));
    key(&mut app, 3.5, Key::Esc);
    assert_eq!(app.live.as_ref().unwrap().tell, None);
    assert!(
        matches!(app.screen, Screen::Live { .. }),
        "Esc closes only the line"
    );

    key(&mut app, 3.6, Key::Char('t'));
    key(&mut app, 3.7, Key::Cancel);
    assert_eq!(app.live.as_ref().unwrap().tell, None);
    assert_eq!(app.card, None, "Ctrl-C in the line does not ask to quit");
    // A paste outside the line changes nothing.
    send(&mut app, 3.8, Msg::Paste("text".into()));
    assert_eq!(app.live.as_ref().unwrap().tell, None);
}

#[test]
fn the_pager_of_the_log_moves_and_opens_the_events_of_a_turn() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('l'));
    let pager = |app: &App| app.live.as_ref().unwrap().pagers.last().cloned().unwrap();
    assert_eq!(pager(&app).kind, PagerKind::Log);
    let last = pager(&app).lines.len() - 1;
    assert_eq!(
        pager(&app).cursor,
        Some(last),
        "the cursor starts at the end"
    );
    key(&mut app, 3.1, Key::Up);
    key(&mut app, 3.1, Key::Char('k'));
    assert_eq!(pager(&app).cursor, Some(last - 2));
    key(&mut app, 3.2, Key::Char('j'));
    assert_eq!(pager(&app).cursor, Some(last - 1));
    key(&mut app, 3.3, Key::Char('g'));
    assert_eq!(pager(&app).cursor, Some(0));
    key(&mut app, 3.3, Key::PageDown);
    assert!(pager(&app).cursor.unwrap() > 1);
    key(&mut app, 3.3, Key::PageUp);
    assert_eq!(pager(&app).cursor, Some(0));
    // Enter on a line that is not a turn does nothing.
    assert!(key(&mut app, 3.4, Key::Enter).is_empty());
    key(&mut app, 3.5, Key::Char('G'));
    assert_eq!(pager(&app).cursor, Some(last));
    let fx = key(&mut app, 3.6, Key::Enter);
    assert_eq!(
        fx,
        vec![Effect::LoadTurn {
            key: "DEMO-12".into(),
            turn: TURN.into()
        }]
    );
    assert_eq!(pager(&app).title, "turn build-1 of 14:24");
    assert_eq!(pager(&app).state, PagerState::Loading);
    send(
        &mut app,
        3.7,
        Msg::TurnEvents {
            key: "DEMO-12".into(),
            turn: TURN.into(),
            events: Err("the stream file of the turn is not there".into()),
        },
    );
    assert_eq!(
        pager(&app).state,
        PagerState::Failed("the stream file of the turn is not there".into())
    );
    // Esc closes one pager at a time, then the view.
    key(&mut app, 3.8, Key::Esc);
    assert_eq!(pager(&app).kind, PagerKind::Log);
    key(&mut app, 3.9, Key::Esc);
    assert!(app.live.as_ref().unwrap().pagers.is_empty());
    let fx = key(&mut app, 4.0, Key::Esc);
    assert_eq!(fx, vec![Effect::Follow(None)]);
    assert_eq!(app.screen, Screen::Home);
}

#[test]
fn p_and_d_load_their_text_and_q_in_a_pager_asks_to_quit() {
    let mut app = working_live(SIZE);
    let fx = key(&mut app, 3.0, Key::Char('p'));
    assert_eq!(fx, vec![Effect::LoadPlan("DEMO-12".into())]);
    send(
        &mut app,
        3.1,
        Msg::Plan {
            key: "DEMO-12".into(),
            plan: Err("the plan file is not there".into()),
        },
    );
    let pager = app.live.as_ref().unwrap().pagers.last().unwrap();
    assert_eq!(pager.kind, PagerKind::Plan);
    assert_eq!(
        pager.state,
        PagerState::Failed("the plan file is not there".into())
    );
    key(&mut app, 3.2, Key::Esc);
    let fx = key(&mut app, 3.3, Key::Char('d'));
    assert_eq!(fx, vec![Effect::LoadDiff("DEMO-12".into())]);
    key(&mut app, 3.4, Key::Char('q'));
    assert_eq!(app.card, Some(Card::Quit));

    // A ticket with no clone has no commits to compare.
    let mut held = resting("refine");
    held.view.clone = None;
    let mut app = live(SIZE, vec![held], Vec::new(), Vec::new());
    assert!(key(&mut app, 3.0, Key::Char('d')).is_empty());
    assert_eq!(
        notice(&app),
        "DEMO-12 holds no clone now, so it has no commits to compare."
    );
}

#[test]
fn the_keys_card_and_q_work_as_on_home() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('?'));
    assert_eq!(app.card, Some(Card::Help));
    key(&mut app, 3.1, Key::Esc);
    assert_eq!(app.card, None);
    key(&mut app, 3.2, Key::Cancel);
    assert_eq!(app.card, Some(Card::Quit));
    key(&mut app, 3.3, Key::Esc);
    key(&mut app, 3.4, Key::Char('q'));
    let fx = key(&mut app, 3.5, Key::Enter);
    assert_eq!(fx, vec![Effect::Quit]);
}

#[test]
fn a_card_that_runs_shows_its_job_and_a_late_result_of_a_closed_card_changes_nothing() {
    let mut app = working_live(SIZE);
    key(&mut app, 3.0, Key::Char('x'));
    let fx = key(&mut app, 3.1, Key::Enter);
    let Some(Card::Stop(card)) = &app.card else {
        panic!()
    };
    assert!(matches!(
        card.run,
        Run::Running { .. } | Run::Waiting { .. }
    ));
    let (id, action) = actions(&fx).remove(0);
    key(&mut app, 3.2, Key::Esc);
    assert_eq!(app.card, None);
    done(&mut app, 3.3, id, action, "");
    assert_eq!(app.card, None);
}

#[test]
fn a_tab_of_the_activity_scrolls_by_its_own_lines_and_a_new_tab_goes_to_its_end() {
    use vision::app::feed::Filter;
    use vision::app::update::live::feed_lines;
    let mut app = working_live((100, 20));
    let all = feed_lines(&app);
    key(&mut app, 3.0, Key::PageUp);
    key(&mut app, 3.1, Key::PageUp);
    let back = app.live.as_ref().unwrap().feed.back;
    assert!(back > 0);
    // A new tab shows the end of its own list, and follows.
    key(&mut app, 3.2, Key::Char('2'));
    assert_eq!(app.activity, Filter::Agents);
    let feed = &app.live.as_ref().unwrap().feed;
    assert!(feed.follow);
    assert_eq!(feed.back, 0);
    let agents = feed_lines(&app);
    assert!(agents < all, "{agents} of {all}");
    // A scroll in the tab stops at the first line of the tab.
    for i in 0..20 {
        key(&mut app, 3.3 + f64::from(i) / 100.0, Key::Up);
    }
    let layout = vision::app::view::live::layout::Layout::of(100, 20);
    let most = agents.saturating_sub(layout.feed_h() as usize);
    assert!(most > 0, "the tab has more lines than the view");
    assert_eq!(app.live.as_ref().unwrap().feed.back, most);
    key(&mut app, 3.6, Key::Char('G'));
    assert!(app.live.as_ref().unwrap().feed.follow);
}

#[test]
fn a_use_of_the_judge_names_its_principles_and_one_that_names_nothing_stays_in_the_log() {
    use vision::app::feed::Filter;
    use vision::app::pages::log_lines;
    use vision::pipeline::commands::LogEntry;
    let uses = |at: &str, principles: serde_json::Value| LogEntry {
        at: at.into(),
        source: "event".into(),
        kind: "judge-uses".into(),
        id: None,
        text: String::new(),
        who: "tick".into(),
        detail: serde_json::json!({ "principles": principles }),
    };
    let mut app = working_live(SIZE);
    let mut data = app.live.as_ref().unwrap().data.data.clone().unwrap();
    data.timeline
        .push(uses("2026-11-16T14:25:00Z", serde_json::json!([])));
    data.timeline.push(uses(
        "2026-11-16T14:26:00Z",
        serde_json::json!(["P-001", "P-002"]),
    ));
    send(
        &mut app,
        2.6,
        Msg::Ticket {
            key: "DEMO-12".into(),
            data: Box::new(Ok(data.clone())),
        },
    );
    let feed = &app.live.as_ref().unwrap().feed;
    let questions: Vec<String> = feed
        .lines(80, 0, Filter::Questions)
        .iter()
        .map(|l| format!("{} {}", l.word, l.text))
        .collect();
    assert_eq!(questions, ["judge the Judge used P-001 and P-002"]);
    assert_eq!(feed.counts()[Filter::Questions.index()], 1);
    // The log keeps each line of the timeline, in words.
    let (_, log) = log_lines(&data.timeline, 0);
    let details: Vec<&str> = log
        .iter()
        .filter_map(|l| l.spans.last().map(|s| s.text.as_str()))
        .filter(|t| t.starts_with("the Judge used"))
        .collect();
    assert_eq!(
        details,
        [
            "the Judge used no principle",
            "the Judge used P-001 and P-002"
        ]
    );
}
