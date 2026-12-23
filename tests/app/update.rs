//! The update: each key of each screen gives the right change of the model and the right
//! effects, a refresh keeps the selection on the same ticket, and the engine starts a pass at
//! the right moments.

use vision::app::model::{Card, HomeTab, Local, PassEnd, Run, Screen, Tone};
use vision::app::msg::{Action, ChildResult, Effect, JobDone, JobKind, Key, Msg};
use vision::app::terminal::key_of;
use vision::app::update::engine::LOCK_HELD;

use super::support::*;

const SIZE: (u16, u16) = (110, 32);

/// A message to the update, with the refresh of the local data left out of the effects: the
/// refresh runs each second, and its own test checks it.
fn send(app: &mut vision::app::model::App, at: f64, msg: Msg) -> Vec<Effect> {
    let mut fx = super::support::send(app, at, msg);
    fx.retain(|e| *e != Effect::LoadLocal);
    fx
}

fn key(app: &mut vision::app::model::App, at: f64, k: Key) -> Vec<Effect> {
    send(app, at, Msg::Key(k))
}

fn runs(effects: &[Effect]) -> Vec<JobKind> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Run(job) => Some(job.kind.clone()),
            _ => None,
        })
        .collect()
}

fn done(job_id: u64, kind: JobKind, result: ChildResult) -> Msg {
    Msg::JobDone(JobDone {
        id: job_id,
        kind,
        result,
    })
}

fn ok(stdout: &str) -> ChildResult {
    ChildResult {
        code: Some(0),
        stdout: stdout.into(),
        ..ChildResult::default()
    }
}

#[test]
fn the_arrows_and_j_k_move_in_the_open_tab_and_the_tab_keys_open_a_tab() {
    let mut app = home(SIZE);
    assert_eq!(app.home.tab, HomeTab::Work);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-12"));
    key(&mut app, 2.0, Key::Down);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-7"));
    key(&mut app, 2.1, Key::Char('j'));
    assert_eq!(
        app.home.selected.as_deref(),
        Some("DEMO-7"),
        "the last row of the tab stays: the queue is in another tab"
    );
    key(&mut app, 2.2, Key::Up);
    key(&mut app, 2.3, Key::Char('k'));
    assert_eq!(
        app.home.selected.as_deref(),
        Some("DEMO-12"),
        "the first row stays"
    );
    // Tab opens "To take" and selects its first row.
    key(&mut app, 2.4, Key::Tab);
    assert_eq!(app.home.tab, HomeTab::Take);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-15"));
    key(&mut app, 2.5, Key::Char('j'));
    key(&mut app, 2.6, Key::Down);
    key(&mut app, 2.7, Key::Down);
    assert_eq!(
        app.home.selected.as_deref(),
        Some("DEMO-9"),
        "the last row stays"
    );
    // No ticket of this home is at a merge step, so the tab "Ready to merge" selects nothing.
    key(&mut app, 2.8, Key::Char('3'));
    assert_eq!(app.home.tab, HomeTab::Merge);
    assert_eq!(app.home.selected, None);
    assert!(app.items().is_empty());
    // After the last tab, Tab opens the first one again.
    key(&mut app, 2.9, Key::Tab);
    assert_eq!(app.home.tab, HomeTab::Work);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-12"));
    key(&mut app, 3.0, Key::Char('2'));
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-15"));
    key(&mut app, 3.1, Key::Char('1'));
    assert_eq!(app.home.tab, HomeTab::Work);
}

#[test]
fn each_visit_of_the_tab_to_take_loads_the_queue_again() {
    let loads = |fx: &[Effect]| fx.iter().filter(|e| **e == Effect::LoadQueue).count();
    let mut app = home(SIZE);
    assert!(!app.queue.loading());
    // A visit by its key, and by Tab, each start a load.
    assert_eq!(loads(&key(&mut app, 2.0, Key::Char('2'))), 1);
    assert!(app.queue.loading());
    // The rows of the last load stay, and the line of the tabs says that the tracker reads.
    let screen = text(&render(&app));
    assert!(
        screen.contains("asks the tracker again · 2 open"),
        "{screen}"
    );
    assert!(screen.contains("DEMO-15"), "{screen}");
    // A quick second visit while the load runs asks for no second load.
    key(&mut app, 2.1, Key::Char('1'));
    assert_eq!(loads(&key(&mut app, 2.2, Key::Char('2'))), 0);
    assert!(!app.queue.again, "the running load is enough");
    send(&mut app, 3.0, Msg::Queue(Ok(queue())));
    assert!(!app.queue.loading());
    key(&mut app, 3.1, Key::Char('1'));
    assert_eq!(loads(&key(&mut app, 3.2, Key::Tab)), 1);
    assert_eq!(app.home.tab, HomeTab::Take);
    // The other tabs load nothing from the tracker.
    send(&mut app, 4.0, Msg::Queue(Ok(queue())));
    assert_eq!(loads(&key(&mut app, 4.1, Key::Char('3'))), 0);
    assert_eq!(loads(&key(&mut app, 4.2, Key::Char('1'))), 0);
}

#[test]
fn a_ticket_at_a_merge_step_shows_only_in_the_tab_ready_to_merge() {
    let mut tickets = two_tickets();
    tickets[1].view.step = Some("ready-to-merge".into());
    let mut app = home_with(SIZE, local(tickets, Vec::new()), Some(queue()));
    let keys = |app: &vision::app::model::App| -> Vec<String> {
        app.items().iter().map(|i| i.key().to_string()).collect()
    };
    assert_eq!(keys(&app), ["DEMO-12"]);
    key(&mut app, 2.0, Key::Char('3'));
    assert_eq!(keys(&app), ["DEMO-7"]);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-7"));
    // Enter opens its live view, as in the tab "In progress".
    let fx = key(&mut app, 2.1, Key::Enter);
    assert!(fx.contains(&Effect::LoadTicket("DEMO-7".into())), "{fx:?}");
}

#[test]
fn the_tickets_whose_agent_works_show_first_and_the_selection_stays_on_its_ticket() {
    let keys = |app: &vision::app::model::App| -> Vec<String> {
        app.items().iter().map(|i| i.key().to_string()).collect()
    };
    let wait = |key: &str| {
        waiting(
            key,
            "Show the totals",
            "ci",
            "waits: the watched value is none",
        )
    };
    let work = |key: &str| working(key, "Export the report", "build", "builder", 6);
    // The ledger gives the tickets in the order of their keys.
    let first = vec![wait("DEMO-12"), wait("DEMO-3"), work("DEMO-7")];
    let mut app = home_with(SIZE, local(first, Vec::new()), Some(queue()));
    assert_eq!(keys(&app), ["DEMO-7", "DEMO-12", "DEMO-3"]);
    key(&mut app, 2.0, Key::Down);
    key(&mut app, 2.1, Key::Down);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-3"));
    // The agent of DEMO-3 starts, and DEMO-7 waits again: the rows move, and the selection
    // stays on DEMO-3.
    let second = vec![wait("DEMO-12"), work("DEMO-3"), wait("DEMO-7")];
    send(&mut app, 3.0, Msg::Local(Ok(local(second, Vec::new()))));
    assert_eq!(keys(&app), ["DEMO-3", "DEMO-12", "DEMO-7"]);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-3"));
    assert_eq!(app.selected_index(), Some(0));
}

#[test]
fn enter_opens_the_live_view_of_the_ticket_in_progress_and_esc_goes_back() {
    let mut app = home(SIZE);
    let fx = key(&mut app, 2.0, Key::Enter);
    assert_eq!(
        fx,
        vec![
            Effect::LoadTicket("DEMO-12".into()),
            Effect::Follow(Some("DEMO-12".into()))
        ]
    );
    assert_eq!(
        app.screen,
        Screen::Live {
            key: "DEMO-12".into()
        }
    );
    let fx = key(&mut app, 2.1, Key::Esc);
    assert_eq!(app.screen, Screen::Home);
    assert_eq!(fx, vec![Effect::Follow(None)]);
    assert_eq!(app.live, None);
}

#[test]
fn enter_on_a_ticket_that_can_start_opens_the_start_card_and_reads_its_facts() {
    let mut app = home(SIZE);
    key(&mut app, 2.0, Key::Char('2'));
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-15"));
    let fx = key(&mut app, 2.2, Key::Enter);
    assert_eq!(fx, vec![Effect::LoadStartInfo("DEMO-15".into())]);
    let Some(Card::Start(card)) = &app.card else {
        panic!("no start card: {:?}", app.card);
    };
    assert_eq!(card.key, "DEMO-15");
    assert_eq!(card.info, None);
    assert_eq!(card.run, Run::Idle);
    // A late answer for another ticket changes nothing.
    send(
        &mut app,
        2.3,
        Msg::StartInfo {
            key: "DEMO-9".into(),
            info: Err("x".into()),
        },
    );
    let Some(Card::Start(card)) = &app.card else {
        panic!()
    };
    assert_eq!(card.info, None);
    key(&mut app, 2.4, Key::Esc);
    assert_eq!(app.card, None);
}

#[test]
fn enter_on_a_ticket_that_cannot_start_shows_its_reason() {
    let mut app = home(SIZE);
    key(&mut app, 2.0, Key::Char('2'));
    key(&mut app, 2.1, Key::Down);
    let fx = key(&mut app, 2.5, Key::Enter);
    assert!(fx.is_empty());
    assert_eq!(app.card, None);
    let notice = app.notice.clone().unwrap();
    assert_eq!(
        notice.text,
        "DEMO-9 cannot start: it already has an open pull request"
    );
    assert_eq!(notice.tone, Tone::Info);
    // The notice goes away after a few seconds.
    send(&mut app, 10.0, Msg::Tick);
    assert_eq!(app.notice, None);
}

#[test]
fn enter_on_a_stopped_ticket_opens_the_continue_card_with_the_suggestion_selected() {
    let tickets = vec![stopped("DEMO-3", "Rename a setting", "review")];
    let mut app = home_with(SIZE, local(tickets, Vec::new()), Some(queue()));
    let fx = key(&mut app, 2.0, Key::Enter);
    assert!(fx.contains(&Effect::LoadResume("DEMO-3".into())), "{fx:?}");
    let Some(Card::Continue(card)) = &app.card else {
        panic!("no continue card: {:?}", app.card);
    };
    assert_eq!(
        (card.key.as_str(), card.stored.as_str(), card.view.is_none()),
        ("DEMO-3", "review", true)
    );
    read_resume(
        &mut app,
        2.1,
        "DEMO-3",
        Ok(continue_view("DEMO-3", "review", Some("comments"), true)),
    );
    let Some(Card::Continue(card)) = &app.card else {
        panic!()
    };
    assert_eq!(card.chosen(), Some("comments"));
    let fx = key(&mut app, 2.2, Key::Enter);
    assert_eq!(
        runs(&fx),
        vec![JobKind::Action(Action::TakeAt {
            key: "DEMO-3".into(),
            step: "comments".into()
        })]
    );
    assert!(app.chain.as_ref().is_some_and(|c| c.running()));
    assert!(matches!(app.card, Some(Card::Continue(_))));
}

/// Home with the continue card of the stopped DEMO-3 at review open, after its read.
fn continue_open(
    view: Result<vision::app::model::ContinueView, String>,
) -> vision::app::model::App {
    let tickets = vec![stopped("DEMO-3", "Rename a setting", "review")];
    let mut app = home_with(SIZE, local(tickets, Vec::new()), Some(queue()));
    key(&mut app, 2.0, Key::Enter);
    read_resume(&mut app, 2.1, "DEMO-3", view);
    app
}

fn chosen(app: &vision::app::model::App) -> Option<String> {
    match &app.card {
        Some(Card::Continue(card)) => card.chosen().map(str::to_string),
        other => panic!("no continue card: {other:?}"),
    }
}

/// The actions of the chain that runs.
fn chain_actions(app: &vision::app::model::App) -> Vec<Action> {
    app.chain
        .as_ref()
        .map(|c| {
            c.steps
                .iter()
                .filter_map(|s| match &s.work {
                    vision::app::chain::Work::Act(action) => Some(action.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_continue_card_continues_at_a_step_that_the_arrows_pick_and_esc_leaves_the_ticket() {
    let mut app = continue_open(Ok(continue_view(
        "DEMO-3",
        "review",
        Some("comments"),
        true,
    )));
    // Down, j, and k move the selection, and it stops at each end of the list.
    key(&mut app, 2.2, Key::Down);
    key(&mut app, 2.3, Key::Char('j'));
    assert_eq!(chosen(&app).as_deref(), Some("ready-to-merge"));
    key(&mut app, 2.4, Key::Char('j'));
    assert_eq!(chosen(&app).as_deref(), Some("ready-to-merge"));
    key(&mut app, 2.5, Key::Char('k'));
    let fx = key(&mut app, 2.6, Key::Enter);
    assert_eq!(
        runs(&fx),
        vec![JobKind::Action(Action::TakeAt {
            key: "DEMO-3".into(),
            step: "ci-review".into()
        })]
    );
    assert_eq!(
        chain_actions(&app),
        vec![Action::TakeAt {
            key: "DEMO-3".into(),
            step: "ci-review".into()
        }],
        "a move to another step clears each flag, so no retry follows"
    );

    // Esc closes the card, starts nothing, and the ticket stays as it is.
    let mut app = continue_open(Ok(continue_view(
        "DEMO-3",
        "review",
        Some("comments"),
        true,
    )));
    let fx = key(&mut app, 2.2, Key::Esc);
    assert!(runs(&fx).is_empty());
    assert_eq!(app.card, None);
    assert_eq!(app.chain, None);
}

#[test]
fn v_on_the_continue_card_opens_the_live_view_of_the_ticket() {
    // Also while the read runs: the card closes, and the live view of the ticket opens.
    let tickets = vec![stopped("DEMO-3", "Rename a setting", "review")];
    let mut app = home_with(SIZE, local(tickets, Vec::new()), Some(queue()));
    key(&mut app, 2.0, Key::Enter);
    assert!(screen(&app).contains("v live view"), "{}", screen(&app));
    let fx = key(&mut app, 2.1, Key::Char('v'));
    assert_eq!(app.card, None);
    assert_eq!(
        app.screen,
        Screen::Live {
            key: "DEMO-3".into()
        }
    );
    assert!(fx.contains(&Effect::LoadTicket("DEMO-3".into())), "{fx:?}");
    assert!(runs(&fx).is_empty());
    // After the read too, and nothing starts.
    let mut app = continue_open(Ok(continue_view(
        "DEMO-3",
        "review",
        Some("comments"),
        true,
    )));
    let fx = key(&mut app, 2.2, Key::Char('v'));
    assert!(matches!(&app.screen, Screen::Live { key } if key == "DEMO-3"));
    assert!(runs(&fx).is_empty());
    assert_eq!(app.chain, None);
}

#[test]
fn the_continue_card_selects_the_stored_step_when_the_rules_find_nothing_or_the_read_fails() {
    // The observe failed: no suggestion, so the stored step is selected, and Enter continues
    // there.
    let mut failed = continue_view("DEMO-3", "review", None, true);
    failed.found = Some(vision::pipeline::resume::Found::Failed(
        "the forge did not answer".into(),
    ));
    let mut app = continue_open(Ok(failed));
    assert_eq!(chosen(&app).as_deref(), Some("review"));
    let fx = key(&mut app, 2.2, Key::Enter);
    assert_eq!(
        runs(&fx),
        vec![JobKind::Action(Action::TakeAt {
            key: "DEMO-3".into(),
            step: "review".into()
        })]
    );

    // A ticket with the flag needs-you of a rule at its stored step: the take keeps that flag,
    // so a plain retry follows it.
    let mut held = continue_view("DEMO-3", "review", None, true);
    held.needs_you = true;
    let mut app = continue_open(Ok(held));
    key(&mut app, 2.2, Key::Enter);
    assert_eq!(
        chain_actions(&app),
        vec![
            Action::TakeAt {
                key: "DEMO-3".into(),
                step: "review".into()
            },
            Action::Retry {
                key: "DEMO-3".into()
            }
        ]
    );

    // The read failed: the card says why, and Enter and the arrows do nothing.
    let mut app = continue_open(Err("Vision has no ticket DEMO-3".into()));
    assert_eq!(chosen(&app), None);
    assert!(runs(&key(&mut app, 2.2, Key::Enter)).is_empty());
    key(&mut app, 2.3, Key::Down);
    assert_eq!(app.chain, None);
    assert!(screen(&app)
        .contains("Vision could not read where the ticket is: Vision has no ticket DEMO-3"));
}

/// Home with the queue of [`queue_with_outside`], and DEMO-21, which is in progress outside
/// Vision, selected.
fn outside_selected() -> vision::app::model::App {
    let mut app = home_with(
        SIZE,
        local(two_tickets(), Vec::new()),
        Some(queue_with_outside()),
    );
    key(&mut app, 2.0, Key::Char('2'));
    for i in 0..2 {
        key(&mut app, 2.1 + f64::from(i) / 10.0, Key::Down);
    }
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-21"));
    app
}

fn take_at(key: &str, step: &str) -> Action {
    Action::TakeAt {
        key: key.into(),
        step: step.into(),
    }
}

#[test]
fn enter_on_a_ticket_in_progress_outside_vision_opens_its_start_card_and_takes_it_at_a_step() {
    let mut app = outside_selected();
    let read = Effect::LoadOutside {
        key: "DEMO-21".into(),
        branch: "feature/demo-21-export".into(),
        pr: Some(31),
    };
    let fx = key(&mut app, 2.5, Key::Enter);
    assert_eq!(fx, vec![read.clone()]);
    let Some(Card::Continue(card)) = &app.card else {
        panic!("no start card: {:?}", app.card);
    };
    let outside = card
        .outside
        .as_ref()
        .expect("the card of a ticket outside Vision");
    assert_eq!(
        (outside.branch.as_str(), outside.pr, outside.status.as_str()),
        ("feature/demo-21-export", Some(31), "In Review")
    );
    assert_eq!((card.stored.as_str(), card.view.is_none()), ("", true));
    // The ticket has no live view yet, so v does nothing.
    key(&mut app, 2.55, Key::Char('v'));
    assert!(matches!(app.card, Some(Card::Continue(_))));
    assert_eq!(app.screen, Screen::Home);

    // The read selects the suggestion, and Enter takes the ticket there.
    read_resume(&mut app, 2.6, "DEMO-21", Ok(outside_view(Some("ready"))));
    assert_eq!(chosen(&app).as_deref(), Some("ready"));
    key(&mut app, 2.65, Key::Char('k'));
    assert_eq!(chosen(&app).as_deref(), Some("fix-ci"));
    key(&mut app, 2.66, Key::Char('j'));
    let fx = key(&mut app, 2.7, Key::Enter);
    let kind = JobKind::Action(take_at("DEMO-21", "ready"));
    assert_eq!(runs(&fx), vec![kind.clone()]);
    assert_eq!(chain_actions(&app), vec![take_at("DEMO-21", "ready")]);

    // A take that fails stops the chain: the card says why and reads the ticket again.
    let job = app.chain.as_ref().and_then(|c| c.job).unwrap();
    let failed = ChildResult {
        code: Some(1),
        stderr: "error: DEMO-21: no clone is free".into(),
        ..ChildResult::default()
    };
    let fx = send(&mut app, 3.0, done(job, kind.clone(), failed));
    assert!(fx.contains(&read), "{fx:?}");
    assert!(
        screen(&app).contains("no clone is free"),
        "{}",
        screen(&app)
    );
    // The engine runs a pass after each action of a chain.
    assert_eq!(runs(&fx), vec![JobKind::Pass]);
    finish_jobs(&mut app, 3.05, &fx);

    // After the read, Enter takes it again, and the take works: the card closes, Home selects
    // the ticket when it shows, and a notice says what happened.
    read_resume(&mut app, 3.1, "DEMO-21", Ok(outside_view(Some("ready"))));
    let fx = key(&mut app, 3.2, Key::Enter);
    assert_eq!(runs(&fx), vec![kind.clone()]);
    let job = app.chain.as_ref().and_then(|c| c.job).unwrap();
    send(
        &mut app,
        3.5,
        done(job, kind, ok("Took DEMO-21 in the clone")),
    );
    assert_eq!(app.card, None);
    assert_eq!(app.chain, None);
    assert_eq!(app.home.select_next.as_deref(), Some("DEMO-21"));
    assert_eq!(
        app.notice.as_ref().map(|n| n.text.as_str()),
        Some("Took DEMO-21 at the step ready. It goes on from there.")
    );
}

#[test]
fn the_start_card_of_a_ticket_outside_vision_selects_the_first_step_when_the_rules_find_none() {
    let mut app = outside_selected();
    key(&mut app, 2.5, Key::Enter);
    read_resume(&mut app, 2.6, "DEMO-21", Ok(outside_view(None)));
    assert_eq!(chosen(&app).as_deref(), Some(STEPS[0]));
    // The read failed: the card says why, and Enter does nothing.
    let mut app = outside_selected();
    key(&mut app, 2.5, Key::Enter);
    read_resume(
        &mut app,
        2.6,
        "DEMO-21",
        Err("the forge did not answer".into()),
    );
    assert_eq!(chosen(&app), None);
    assert!(runs(&key(&mut app, 2.7, Key::Enter)).is_empty());
    assert_eq!(app.chain, None);
}

#[test]
fn n_opens_the_card_of_the_needs_or_says_that_nothing_waits() {
    let mut app = home(SIZE);
    key(&mut app, 2.0, Key::Char('n'));
    assert_eq!(app.card, None);
    assert_eq!(app.notice.as_ref().unwrap().text, "Nothing waits for you.");
    let mut app = home_with(
        SIZE,
        local(two_tickets(), vec![card_need("DEMO-12")]),
        Some(queue()),
    );
    let fx = key(&mut app, 2.0, Key::Char('n'));
    assert!(matches!(app.card, Some(Card::Need(_))));
    assert!(fx.iter().any(|e| matches!(e, Effect::LoadNeeds(_))));
    key(&mut app, 2.1, Key::Esc);
    assert_eq!(app.card, None);
}

#[test]
fn r_loads_the_queue_again_and_a_second_r_waits_for_it() {
    let mut app = home(SIZE);
    let fx = key(&mut app, 2.0, Key::Char('r'));
    assert_eq!(fx, vec![Effect::LoadQueue]);
    assert!(app.queue.loading());
    let fx = key(&mut app, 2.1, Key::Char('r'));
    assert!(fx.is_empty(), "{fx:?}");
    // The load that ran ends, and the second one starts.
    let fx = send(&mut app, 2.5, Msg::Queue(Ok(queue())));
    assert_eq!(fx, vec![Effect::LoadQueue]);
}

#[test]
fn k_opens_the_kill_switch_card_and_enter_runs_off_or_on() {
    let mut app = home(SIZE);
    key(&mut app, 2.0, Key::Char('K'));
    let Some(Card::Kill(card)) = &app.card else {
        panic!()
    };
    assert!(!card.turn_on);
    let fx = key(&mut app, 2.1, Key::Enter);
    assert_eq!(runs(&fx), vec![JobKind::Action(Action::Off)]);
    // A second Enter while it runs does nothing.
    let fx = key(&mut app, 2.2, Key::Enter);
    assert!(runs(&fx).is_empty());

    let mut data = local(two_tickets(), Vec::new());
    data.off = true;
    let mut app = home_with(SIZE, data, Some(queue()));
    key(&mut app, 2.0, Key::Char('K'));
    let fx = key(&mut app, 2.1, Key::Enter);
    assert_eq!(runs(&fx), vec![JobKind::Action(Action::On)]);
}

#[test]
fn the_keys_card_opens_with_a_question_mark_and_closes_with_esc() {
    let mut app = home(SIZE);
    key(&mut app, 2.0, Key::Char('?'));
    assert_eq!(app.card, Some(Card::Help));
    key(&mut app, 2.1, Key::Enter);
    assert_eq!(app.card, Some(Card::Help));
    key(&mut app, 2.2, Key::Esc);
    assert_eq!(app.card, None);
}

#[test]
fn q_leaves_at_once_when_no_ticket_moves() {
    let mut app = home_with(SIZE, local(Vec::new(), Vec::new()), Some(queue()));
    let fx = key(&mut app, 2.0, Key::Char('q'));
    assert_eq!(fx, vec![Effect::Quit]);
    assert!(app.quit);
    // A stopped ticket does not move either.
    let tickets = vec![stopped("DEMO-3", "Rename a setting", "review")];
    let mut app = home_with(SIZE, local(tickets, Vec::new()), Some(queue()));
    assert_eq!(key(&mut app, 2.0, Key::Char('q')), vec![Effect::Quit]);
}

#[test]
fn q_asks_first_when_tickets_are_in_progress() {
    let mut app = home(SIZE);
    let fx = key(&mut app, 2.0, Key::Char('q'));
    assert!(fx.is_empty());
    assert_eq!(app.card, Some(Card::Quit));
    key(&mut app, 2.1, Key::Esc);
    assert_eq!(app.card, None);
    assert!(!app.quit);
    key(&mut app, 2.2, Key::Char('q'));
    let fx = key(&mut app, 2.3, Key::Enter);
    assert_eq!(fx, vec![Effect::Quit]);
    assert!(app.quit);
}

#[test]
fn ctrl_c_is_the_key_q() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    // Ctrl-C arrives as Cancel, which acts as q (and as Esc in the line of `t`).
    assert_eq!(key_of(ctrl_c), Some(Key::Cancel));
    let mut app = home(SIZE);
    key(&mut app, 2.0, Key::Cancel);
    assert_eq!(app.card, Some(Card::Quit));
    let plain = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE);
    assert_eq!(key_of(plain), Some(Key::Char('c')));
    assert_eq!(
        key_of(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
        Some(Key::Up)
    );
}

#[test]
fn a_refresh_keeps_the_selection_on_the_same_ticket() {
    let mut app = home(SIZE);
    key(&mut app, 2.0, Key::Down);
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-7"));
    // A new ticket comes before it in the list.
    let mut tickets = two_tickets();
    tickets.insert(
        0,
        waiting("DEMO-1", "A new ticket", "plan", "next: a turn of builder"),
    );
    send(
        &mut app,
        3.0,
        Msg::Local(Ok(local(tickets.clone(), Vec::new()))),
    );
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-7"));
    // The queue changes too.
    let mut rows = queue();
    rows.reverse();
    send(&mut app, 3.1, Msg::Queue(Ok(rows)));
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-7"));
    // The selected ticket leaves: the row at its place in the tab gets the selection, here
    // the last row of the tab. The agent of DEMO-12 works, so DEMO-12 is the first row.
    tickets.retain(|t| t.view.key != "DEMO-7");
    send(&mut app, 4.0, Msg::Local(Ok(local(tickets, Vec::new()))));
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-1"));
}

#[test]
fn a_take_that_worked_closes_the_card_and_selects_the_ticket() {
    let mut app = super::snapshots::start_card();
    let fx = key(&mut app, 3.0, Key::Enter);
    let Some(Effect::Run(job)) = fx.first().cloned() else {
        panic!("{fx:?}")
    };
    let fx = send(
        &mut app,
        4.0,
        done(job.id, job.kind, ok("Took DEMO-15 ...")),
    );
    assert_eq!(app.card, None);
    assert_eq!(
        app.notice.as_ref().unwrap().text,
        "Took DEMO-15. A pass starts its first step now."
    );
    assert!(fx.contains(&Effect::LoadQueue), "{fx:?}");
    assert!(
        app.local.loading(),
        "the local data loads again after each job"
    );
    assert_eq!(
        runs(&fx),
        vec![JobKind::Pass],
        "a pass runs after an action"
    );
    // The next local data has the ticket in progress, and the selection moves to it.
    let mut tickets = two_tickets();
    tickets.push(waiting(
        "DEMO-15",
        "Keep the filter",
        "refine",
        "next: a turn of scout",
    ));
    send(&mut app, 4.5, Msg::Local(Ok(local(tickets, Vec::new()))));
    assert_eq!(app.home.selected.as_deref(), Some("DEMO-15"));
}

#[test]
fn a_failed_take_keeps_the_card_with_the_error() {
    let mut app = super::snapshots::start_card();
    let fx = key(&mut app, 3.0, Key::Enter);
    let Some(Effect::Run(job)) = fx.first().cloned() else {
        panic!()
    };
    send(
        &mut app,
        4.0,
        done(
            job.id,
            job.kind,
            ChildResult {
                code: Some(1),
                stderr: "error: DEMO-15: the queue of the tracker has no ticket DEMO-15\n".into(),
                ..ChildResult::default()
            },
        ),
    );
    let Some(Card::Start(card)) = &app.card else {
        panic!()
    };
    assert_eq!(
        card.run,
        Run::Failed("DEMO-15: the queue of the tracker has no ticket DEMO-15".into())
    );
    // Enter tries again.
    let fx = key(&mut app, 5.0, Key::Enter);
    assert_eq!(runs(&fx).len(), 1);
}

// ----- the engine ---------------------------------------------------------------------------

#[test]
fn the_engine_starts_with_a_pass_when_the_ledger_stage_settles() {
    let mut app = booting(SIZE);
    let fx = super::support::send(&mut app, 0.1, Msg::Setup(Ok(setup())));
    assert_eq!(fx, vec![Effect::LoadLocal, Effect::LoadQueue]);
    assert!(!app.engine.started);
    let fx = send(&mut app, 0.2, Msg::Local(Ok(local(Vec::new(), Vec::new()))));
    assert!(fx.contains(&Effect::StartWorker));
    assert_eq!(runs(&fx), vec![JobKind::Pass]);
    assert!(app.engine.started);
}

#[test]
fn a_pass_starts_each_minute_and_never_twice_at_once() {
    let mut app = home(SIZE);
    assert!(runs(&send(&mut app, 30.0, Msg::Tick)).is_empty());
    let fx = send(&mut app, 60.3, Msg::Tick);
    assert_eq!(runs(&fx), vec![JobKind::Pass]);
    // While it runs, no other pass starts.
    assert!(runs(&send(&mut app, 200.0, Msg::Tick)).is_empty());
    assert_eq!(app.engine.queue.len(), 0);
}

#[test]
fn a_pass_starts_when_a_running_turn_ends() {
    let mut app = home(SIZE);
    // DEMO-12 has a working builder. In the next data, it works no more.
    let mut tickets = two_tickets();
    tickets[0].view.works = None;
    tickets[0].view.now = "the next tick tests the end facts of the turn of builder".into();
    let fx = send(&mut app, 5.0, Msg::Local(Ok(local(tickets, Vec::new()))));
    assert_eq!(runs(&fx), vec![JobKind::Pass]);
}

#[test]
fn a_pass_starts_when_a_turn_of_the_judge_ends() {
    let mut app = home(SIZE);
    // A turn of the Judge runs too: no ticket shows it as its work, and the count has it.
    let mut judging = local(two_tickets(), Vec::new());
    judging.turns += 1;
    let first = app.engine.queue.len();
    send(&mut app, 2.0, Msg::Local(Ok(judging.clone())));
    assert_eq!(
        app.engine.queue.len(),
        first,
        "one more turn starts no pass"
    );
    // The same count again starts nothing.
    assert!(runs(&send(&mut app, 3.0, Msg::Local(Ok(judging)))).is_empty());
    // The turn of the Judge ended: a pass takes its answers in at once.
    let fx = send(
        &mut app,
        4.0,
        Msg::Local(Ok(local(two_tickets(), Vec::new()))),
    );
    assert_eq!(runs(&fx), vec![JobKind::Pass]);
}

/// The id of the pass that the effects started.
fn pass_id(effects: &[Effect]) -> Option<u64> {
    effects.iter().find_map(|e| match e {
        Effect::Run(job) if job.kind == JobKind::Pass => Some(job.id),
        _ => None,
    })
}

/// The sample tickets after the turn of DEMO-12 ended and held its end facts, at a step.
fn turn_held(step: &str) -> Local {
    let mut tickets = two_tickets();
    tickets[0].view.works = None;
    tickets[0].view.step = Some(step.into());
    tickets[0].facts.work = None;
    tickets[0].facts.held = true;
    local(tickets, Vec::new())
}

/// Gives the local data to the update, also for a load that the update asked for again.
fn load(app: &mut vision::app::model::App, at: f64, data: &Local) -> Vec<Effect> {
    let mut fx = send(app, at, Msg::Local(Ok(data.clone())));
    while app.local.loading() {
        fx.extend(send(app, at, Msg::Local(Ok(data.clone()))));
    }
    fx
}

#[test]
fn a_pass_that_left_work_ready_starts_the_next_pass_at_once() {
    let mut app = home(SIZE);
    // The turn of DEMO-12 ended, so a pass collects it.
    let mut ended = two_tickets();
    ended[0].view.works = None;
    ended[0].facts.work = None;
    ended[0].facts.testing = true;
    let fx = send(&mut app, 5.0, Msg::Local(Ok(local(ended, Vec::new()))));
    let first = pass_id(&fx).expect("the pass that collects the turn");
    // The pass ends. The data after it shows a ticket that the next pass moves on.
    let fx = send(
        &mut app,
        6.0,
        done(first, JobKind::Pass, ok("tick done in 12 ms\n")),
    );
    assert!(runs(&fx).is_empty());
    let fx = load(&mut app, 6.1, &turn_held("build"));
    let second = pass_id(&fx).expect("a pass at once, and no wait of a minute");
    // That pass changed nothing, so no other pass starts before the minute.
    let fx = send(
        &mut app,
        7.0,
        done(second, JobKind::Pass, ok("tick done in 12 ms\n")),
    );
    assert!(runs(&fx).is_empty());
    let fx = load(&mut app, 7.1, &turn_held("build"));
    assert!(runs(&fx).is_empty());
    assert!(runs(&send(&mut app, 30.0, Msg::Tick)).is_empty());
}

#[test]
fn a_paused_engine_and_a_skipped_pass_start_no_quick_pass() {
    // Another tick held the lock: this pass did nothing, so it says nothing about the tickets.
    let mut app = home_with(SIZE, turn_held("plan"), Some(queue()));
    let fx = send(&mut app, 60.3, Msg::Tick);
    let id = pass_id(&fx).expect("the pass of the minute");
    let skipped = ok("tick skipped: another tick holds the lock\n");
    send(&mut app, 61.0, done(id, JobKind::Pass, skipped));
    let fx = load(&mut app, 61.1, &turn_held("build"));
    assert!(runs(&fx).is_empty());

    // A paused engine starts no pass at all.
    let mut app = home_with(SIZE, turn_held("plan"), Some(queue()));
    let fx = send(&mut app, 60.3, Msg::Tick);
    let id = pass_id(&fx).expect("the pass of the minute");
    key(&mut app, 60.5, Key::Char('p'));
    send(
        &mut app,
        61.0,
        done(id, JobKind::Pass, ok("tick done in 12 ms\n")),
    );
    let fx = load(&mut app, 61.1, &turn_held("build"));
    assert!(runs(&fx).is_empty());
    assert!(app.engine.queue.is_empty());
}

#[test]
fn the_quick_passes_in_a_row_have_a_limit() {
    use vision::app::update::engine::QUICK_MAX;
    let mut app = home_with(SIZE, turn_held("plan"), Some(queue()));
    let mut at = 60.3;
    let mut fx = send(&mut app, at, Msg::Tick);
    let mut quick = 0;
    // Each pass moves the ticket to a new step and leaves work ready, without an end.
    for n in 0..40 {
        let Some(id) = pass_id(&fx) else {
            break;
        };
        at += 0.5;
        send(
            &mut app,
            at,
            done(id, JobKind::Pass, ok("tick done in 12 ms\n")),
        );
        at += 0.1;
        fx = load(&mut app, at, &turn_held(&format!("step-{n}")));
        if pass_id(&fx).is_some() {
            quick += 1;
        }
    }
    assert_eq!(quick, QUICK_MAX);
    // The pass of the next minute starts the count again.
    let fx = send(&mut app, 200.0, Msg::Tick);
    let id = pass_id(&fx).expect("the pass of the minute");
    send(
        &mut app,
        200.5,
        done(id, JobKind::Pass, ok("tick done in 12 ms\n")),
    );
    let fx = load(&mut app, 200.6, &turn_held("a-new-step"));
    assert!(pass_id(&fx).is_some());
}

#[test]
fn a_paused_engine_starts_no_pass_and_still_runs_actions() {
    let mut app = home(SIZE);
    key(&mut app, 2.0, Key::Char('p'));
    assert!(app.engine.paused);
    assert!(runs(&send(&mut app, 120.0, Msg::Tick)).is_empty());
    key(&mut app, 121.0, Key::Char('K'));
    let fx = key(&mut app, 121.1, Key::Enter);
    assert_eq!(runs(&fx), vec![JobKind::Action(Action::Off)]);
    let Some(Effect::Run(job)) = fx.into_iter().find(|e| matches!(e, Effect::Run(_))) else {
        panic!()
    };
    // After the action, a pass waits in the queue but does not start.
    let fx = send(
        &mut app,
        122.0,
        done(job.id, job.kind, ok("Vision is off.")),
    );
    assert!(runs(&fx).is_empty());
    assert_eq!(app.engine.queue.len(), 1);
    // p starts the engine again, and the pass runs.
    let fx = key(&mut app, 123.0, Key::Char('p'));
    assert_eq!(runs(&fx), vec![JobKind::Pass]);
}

#[test]
fn an_action_waits_behind_a_running_pass_and_goes_first_after_it() {
    let mut app = home(SIZE);
    let fx = send(&mut app, 61.0, Msg::Tick);
    let Some(Effect::Run(pass)) = fx.into_iter().find(|e| matches!(e, Effect::Run(_))) else {
        panic!()
    };
    key(&mut app, 62.0, Key::Char('K'));
    let fx = key(&mut app, 62.1, Key::Enter);
    assert!(runs(&fx).is_empty(), "the worker is busy: {fx:?}");
    let Some(Card::Kill(card)) = &app.card else {
        panic!()
    };
    assert!(matches!(card.run, Run::Waiting { .. }));
    assert_eq!(
        app.notice.as_ref().unwrap().text,
        "The kill switch waits for the pass that runs now. It starts next."
    );
    // The turn of DEMO-12 ends while the pass runs, so one more pass waits too.
    let mut tickets = two_tickets();
    tickets[0].view.works = None;
    send(&mut app, 63.0, Msg::Local(Ok(local(tickets, Vec::new()))));
    let fx = send(
        &mut app,
        90.0,
        done(pass.id, pass.kind, ok("tick done in 5 ms")),
    );
    assert_eq!(runs(&fx), vec![JobKind::Action(Action::Off)]);
    let Some(Card::Kill(card)) = &app.card else {
        panic!()
    };
    assert!(matches!(card.run, Run::Running { .. }));
}

#[test]
fn another_tick_that_holds_the_lock_is_not_an_error() {
    let mut app = home(SIZE);
    let fx = send(&mut app, 61.0, Msg::Tick);
    let Some(Effect::Run(pass)) = fx.into_iter().find(|e| matches!(e, Effect::Run(_))) else {
        panic!()
    };
    send(
        &mut app,
        62.0,
        done(
            pass.id,
            pass.kind,
            ok(&format!("tick skipped: {LOCK_HELD}\n")),
        ),
    );
    assert_eq!(app.engine.last_pass, Some(PassEnd::Skipped));
    assert_eq!(app.notice, None);
}

#[test]
fn a_failed_pass_shows_its_error_text() {
    let mut app = home(SIZE);
    let fx = send(&mut app, 61.0, Msg::Tick);
    let Some(Effect::Run(pass)) = fx.into_iter().find(|e| matches!(e, Effect::Run(_))) else {
        panic!()
    };
    send(
        &mut app,
        62.0,
        done(
            pass.id,
            pass.kind,
            ChildResult {
                code: Some(1),
                stderr: "error: step 3, reconcile the operations: the ledger is locked\n".into(),
                ..ChildResult::default()
            },
        ),
    );
    let notice = app.notice.clone().unwrap();
    assert_eq!(notice.tone, Tone::Bad);
    assert_eq!(
        notice.text,
        "The pass failed: step 3, reconcile the operations: the ledger is locked. Vision tries again in a minute."
    );
    assert!(matches!(app.engine.last_pass, Some(PassEnd::Failed(_))));
}

#[test]
fn the_local_data_loads_again_each_second_and_after_each_job() {
    let mut app = home(SIZE);
    let at = |fx: &[Effect]| fx.contains(&Effect::LoadLocal);
    // The last load ended at 0.35 s.
    assert!(!at(&super::support::send(&mut app, 1.2, Msg::Tick)));
    assert!(at(&super::support::send(&mut app, 1.4, Msg::Tick)));
    // While it loads, no second load starts.
    assert!(!at(&super::support::send(&mut app, 3.0, Msg::Tick)));
    super::support::send(
        &mut app,
        3.1,
        Msg::Local(Ok(local(two_tickets(), Vec::new()))),
    );
    assert!(!at(&super::support::send(&mut app, 3.5, Msg::Tick)));
    // A job ends: the data loads again at once.
    let fx = super::support::send(&mut app, 61.0, Msg::Tick);
    let Some(Effect::Run(pass)) = fx.into_iter().find(|e| matches!(e, Effect::Run(_))) else {
        panic!()
    };
    super::support::send(
        &mut app,
        61.1,
        Msg::Local(Ok(local(two_tickets(), Vec::new()))),
    );
    let fx = super::support::send(&mut app, 61.2, done(pass.id, pass.kind, ok("tick done")));
    assert!(at(&fx));
}

#[test]
fn a_load_that_found_no_change_keeps_the_data_and_ends_the_load() {
    let mut app = home(SIZE);
    let data = app.local.data.clone();
    assert!(super::support::send(&mut app, 1.4, Msg::Tick).contains(&Effect::LoadLocal));
    assert!(app.local.loading());
    let fx = super::support::send(&mut app, 1.5, Msg::LocalSame);
    assert!(!app.local.loading());
    assert_eq!(app.local.data, data);
    assert_eq!(app.local.error, None);
    assert!(!fx.contains(&Effect::LoadLocal));
    // The next load starts a second after the end of this one.
    assert!(!super::support::send(&mut app, 2.4, Msg::Tick).contains(&Effect::LoadLocal));
    assert!(super::support::send(&mut app, 2.6, Msg::Tick).contains(&Effect::LoadLocal));
}

#[test]
fn a_pass_with_no_change_after_it_starts_no_quick_pass() {
    let mut app = home(SIZE);
    let fx = super::support::send(&mut app, 61.0, Msg::Tick);
    let Some(Effect::Run(pass)) = fx.into_iter().find(|e| matches!(e, Effect::Run(_))) else {
        panic!("the pass of the minute did not start")
    };
    super::support::send(
        &mut app,
        61.1,
        Msg::Local(Ok(local(two_tickets(), Vec::new()))),
    );
    let fx = super::support::send(&mut app, 61.2, done(pass.id, pass.kind, ok("tick done")));
    assert!(fx.contains(&Effect::LoadLocal));
    assert!(app.engine.pass_ended);
    let fx = super::support::send(&mut app, 61.3, Msg::LocalSame);
    assert!(runs(&fx).is_empty(), "{fx:?}");
    assert!(app.engine.queue.is_empty());
    assert!(
        !app.engine.pass_ended,
        "the load after the pass told the engine"
    );
}

#[test]
fn a_pass_moves_the_screen_only_when_the_header_shows_it() {
    let mut app = home(SIZE);
    assert!(!app.animating());
    let fx = super::support::send(&mut app, 61.0, Msg::Tick);
    assert!(runs(&fx).contains(&JobKind::Pass));
    super::support::send(
        &mut app,
        61.1,
        Msg::Local(Ok(local(two_tickets(), Vec::new()))),
    );
    // The header shows the pass after two seconds: no fast frame before that.
    app.clock = clock(62.0);
    assert!(!app.animating());
    assert_eq!(
        app.until_pass_shows(),
        Some(std::time::Duration::from_secs(1))
    );
    app.clock = clock(63.0);
    assert!(app.animating());
    assert_eq!(app.until_pass_shows(), None);
    assert!(screen(&app).contains("pass 0:02"));
}

#[test]
fn the_queue_loads_again_each_five_minutes() {
    let mut app = home(SIZE);
    assert!(!send(&mut app, 200.0, Msg::Tick).contains(&Effect::LoadQueue));
    assert!(send(&mut app, 301.0, Msg::Tick).contains(&Effect::LoadQueue));
}

#[test]
fn a_ticket_of_before_takes_its_title_from_the_queue() {
    let mut tickets = two_tickets();
    tickets[0].view.title = None;
    let mut rows = queue();
    rows.push(vision::pipeline::commands::PickRow {
        key: "DEMO-12".into(),
        title: "The title from the tracker".into(),
        status: "In Progress".into(),
        eligible: false,
        reason: String::new(),
        taken: Some("build".into()),
        removed: None,
        branch: None,
        pr: None,
    });
    let app = home_with(SIZE, local(tickets, Vec::new()), Some(rows));
    assert_eq!(app.title_of(&app.held()[0]), "The title from the tracker");
    assert!(screen(&app).contains("DEMO-12     The title from the tracker"));
    // The queue box does not list it, because Vision holds it.
    assert_eq!(app.queue_rows().len(), 2);
}
