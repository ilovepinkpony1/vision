//! The tab "Vision tasks" of Home and the card of a task (section 11.9): when the tab shows,
//! its rows, the card of each state, the line of the reason of a reject, and the commands that
//! the keys run.

use vision::app::model::{App, Card, HomeTab, Local, Run};
use vision::app::msg::{Action, ChildResult, Effect, JobDone, JobKind, Key, Msg};
use vision::inspector::tasks::{State, Task};
use vision::inspector::Status;

use super::need_support::{jobs, type_text};
use super::support::*;

const SIZE: (u16, u16) = (110, 32);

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

fn task(n: u64, state: State, severity: &str, title: &str, minutes: i64) -> Task {
    Task {
        id: format!("V-{n}"),
        fingerprint: format!("problem-{n}"),
        title: title.into(),
        finding: "The job qa-local failed 5 times on 4 tickets in 2 days, each time because the local app did not answer at its login page.".into(),
        example: "DEMO-12 at the step qa-local: `the app does not answer at http://localhost:3000/login`. The Mechanic said no-repair.".into(),
        effect: "Each stop waits for you: 5 stops, and about 3 hours of waiting.".into(),
        fix: "Add a step to the job qa-local that starts the app again when the login page does not answer, and try the job one more time before the stop.".into(),
        area: "adapter".into(),
        severity: severity.into(),
        evidence: vec![
            "tickets/DEMO-12/qa.md".into(),
            "log/vision.log: job qa-local failed".into(),
        ],
        state,
        created: minutes_ago(minutes),
        turn: "turn-1".into(),
        ..Task::default()
    }
}

/// One task of each state, in the order of the tab.
fn tasks() -> Vec<Task> {
    let mut working = task(
        4,
        State::Working,
        "high",
        "Start the local app again when its login page does not answer",
        300,
    );
    working.sessions = vec![minutes_ago(12)];
    let mut approved = task(
        6,
        State::Approved,
        "medium",
        "Say in the stop of the regression job that the VPN is off",
        200,
    );
    approved.decided = Some(minutes_ago(30));
    let mut done = task(
        2,
        State::Done,
        "medium",
        "Cut log.md of the wiki before the Librarian reads it",
        3000,
    );
    done.ended = Some(minutes_ago(1500));
    done.report = Some(
        "The finding was right: log.md was 112 KB.\n\nChanged src/wiki/log.rs: the log keeps its last 400 entries.\nProof: cargo test wiki passed, 31 tests.\nYou must start the app again."
            .into(),
    );
    let mut rejected = task(
        3,
        State::Rejected,
        "low",
        "Ask for the token of the forge once a day",
        4000,
    );
    rejected.decided = Some(minutes_ago(2900));
    rejected.why = Some("the token is my job, I fix the Keychain".into());
    vec![
        working,
        approved,
        task(
            7,
            State::Proposed,
            "high",
            "Merge staging into the deploy branch before the deploy step",
            45,
        ),
        task(
            8,
            State::Proposed,
            "low",
            "Name the expired login of Claude in the stop of a turn",
            45,
        ),
        done,
        rejected,
    ]
}

fn with_tasks(tasks: Vec<Task>, status: Status) -> Local {
    Local {
        inspector: Box::new(Status { tasks, ..status }),
        ..local(two_tickets(), Vec::new())
    }
}

fn status() -> Status {
    Status {
        every_hours: 4,
        runs: false,
        last: Some(minutes_ago(45)),
        tasks: Vec::new(),
    }
}

/// Home on the tab "Vision tasks".
fn tab_of(tasks: Vec<Task>, status: Status) -> App {
    let mut app = home_with(SIZE, with_tasks(tasks, status), Some(queue()));
    key(&mut app, 2.0, Key::Char('4'));
    assert_eq!(app.home.tab, HomeTab::Tasks);
    app
}

/// The card of the task `id`.
fn card_of(id: &str) -> App {
    let mut app = tab_of(tasks(), status());
    while app.home.selected.as_deref() != Some(id) {
        let before = app.home.selected.clone();
        key(&mut app, 2.1, Key::Down);
        assert_ne!(app.home.selected, before, "no row of {id}");
    }
    key(&mut app, 2.2, Key::Enter);
    assert!(matches!(&app.card, Some(Card::Task(card)) if card.task.id == id));
    app
}

fn args(effects: &[Effect]) -> Vec<Vec<String>> {
    jobs(effects)
        .iter()
        .filter_map(|job| match &job.kind {
            JobKind::Action(action) => Some(action.args()),
            JobKind::Pass => None,
        })
        .collect()
}

/// Ends the action that the effects started.
fn end(app: &mut App, at: f64, effects: &[Effect], code: i32, out: &str, err: &str) {
    let job = jobs(effects)
        .into_iter()
        .find(|job| matches!(job.kind, JobKind::Action(_)))
        .expect("an action started");
    send(
        app,
        at,
        Msg::JobDone(JobDone {
            id: job.id,
            kind: job.kind,
            result: ChildResult {
                code: Some(code),
                stdout: out.into(),
                stderr: err.into(),
                ..ChildResult::default()
            },
        }),
    );
}

#[test]
fn the_tab_shows_only_while_the_inspector_is_on_or_a_task_shows() {
    let mut app = home(SIZE);
    assert_eq!(app.tabs().len(), 3);
    key(&mut app, 2.0, Key::Char('4'));
    assert_eq!(app.home.tab, HomeTab::Work);
    assert!(!screen(&app).contains("Vision tasks"));

    // The Inspector is on, with no task yet.
    let mut on = home_with(SIZE, with_tasks(Vec::new(), status()), Some(queue()));
    assert_eq!(on.tabs().len(), 4);
    for tab in [HomeTab::Take, HomeTab::Merge, HomeTab::Tasks, HomeTab::Work] {
        key(&mut on, 2.0, Key::Tab);
        assert_eq!(on.home.tab, tab);
    }

    // The Inspector is off, and a task of an earlier run shows.
    let off = home_with(SIZE, with_tasks(tasks(), Status::default()), Some(queue()));
    assert_eq!(off.tabs().len(), 4);
    assert!(screen(&off).contains("Ready to merge 0    Vision tasks 2"));

    // The tab leaves when its last task leaves, and the open tab is "In progress" again.
    let mut left = tab_of(tasks(), Status::default());
    send(
        &mut left,
        3.0,
        Msg::Local(Ok(with_tasks(Vec::new(), Status::default()))),
    );
    assert_eq!(left.home.tab, HomeTab::Work);
}

#[test]
fn the_tab_of_the_tasks() {
    check("home_tasks", &tab_of(tasks(), status()));
}

#[test]
fn the_tab_of_the_tasks_with_no_task() {
    check("home_tasks_empty", &tab_of(Vec::new(), status()));
    let runs = Status {
        runs: true,
        ..status()
    };
    let text = screen(&tab_of(Vec::new(), runs));
    assert!(text.contains("the Inspector reads Vision now"), "{text}");
    assert!(
        text.contains("The Inspector reads Vision now. Its tasks show here in some minutes."),
        "{text}"
    );
}

#[test]
fn the_card_of_a_proposed_task() {
    check("task_card_proposed", &card_of("V-7"));
}

#[test]
fn the_card_of_a_task_in_work() {
    check("task_card_working", &card_of("V-4"));
}

#[test]
fn the_card_of_a_done_task_with_its_report() {
    check("task_card_done", &card_of("V-2"));
}

#[test]
fn the_card_of_a_rejected_task_with_the_reason() {
    let text = screen(&card_of("V-3"));
    assert!(text.contains("YOU SAID"), "{text}");
    assert!(
        text.contains("the token is my job, I fix the Keychain"),
        "{text}"
    );
    assert!(text.contains("a approve again"), "{text}");
}

#[test]
fn the_keys_card_names_the_tab_of_the_tasks() {
    let mut app = tab_of(tasks(), status());
    key(&mut app, 2.5, Key::Char('?'));
    check("help_home_tasks", &app);
}

#[test]
fn a_approves_a_proposed_task_and_opens_the_session_of_its_fix() {
    let mut app = card_of("V-7");
    let fx = key(&mut app, 3.0, Key::Char('a'));
    assert_eq!(args(&fx), [["task", "approve", "V-7", "--open"]]);
    // While the command runs, a second key starts no second command.
    assert!(args(&key(&mut app, 3.1, Key::Char('a'))).is_empty());
    assert!(matches!(&app.card, Some(Card::Task(card)) if card.run.job().is_some()));
    end(
        &mut app,
        3.5,
        &fx,
        0,
        "Approved V-7.\nThe session of the fix of V-7 opens in the tab `V-7 fix` of the Herdr space vision. Its brief is /h/tasks/V-7/brief.md.\n",
        "",
    );
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "Approved V-7. An agent fixes it in the Herdr tab `V-7 fix`, and it reports here."
    );
}

#[test]
fn an_approval_says_when_the_task_waits_or_when_herdr_is_off() {
    for (out, said) in [
        (
            "Approved V-7. It waits: the Vision task V-4 is in work now, and only one fix runs at a time.\n",
            "Approved V-7. It waits for the task that is in work now, then its session opens.",
        ),
        (
            "Approved V-7. [herdr] is off in config.toml, so run `vision task open V-7` in a terminal.\n",
            "Approved V-7. Herdr is off, so run `vision task open V-7` in a terminal to fix it.",
        ),
    ] {
        let mut app = card_of("V-7");
        let fx = key(&mut app, 3.0, Key::Char('a'));
        end(&mut app, 3.5, &fx, 0, out, "");
        assert_eq!(notice(&app), said);
    }
}

#[test]
fn x_rejects_a_task_with_the_reason_of_the_person() {
    let mut app = card_of("V-7");
    assert!(args(&key(&mut app, 3.0, Key::Char('x'))).is_empty());
    check("task_card_reject", &app);
    // An empty reason rejects nothing.
    assert!(args(&key(&mut app, 3.1, Key::Enter)).is_empty());
    assert_eq!(
        notice(&app),
        "Type why you reject the task: the Inspector reads your reason."
    );
    // A typed `a` is text of the line, and a paste goes to the line.
    type_text(&mut app, 3.2, "-a deploy is ");
    send(&mut app, 3.3, Msg::Paste("my job\n".into()));
    let fx = key(&mut app, 3.4, Key::Enter);
    assert_eq!(
        args(&fx),
        [["task", "reject", "V-7", "--", "-a deploy is my job"]]
    );
    end(&mut app, 3.5, &fx, 0, "Rejected V-7.\n", "");
    assert_eq!(app.card, None);
    assert_eq!(
        notice(&app),
        "Rejected V-7. The Inspector does not propose this problem again."
    );
}

#[test]
fn esc_closes_the_line_of_the_reason_and_then_the_card() {
    let mut app = card_of("V-7");
    key(&mut app, 3.0, Key::Char('x'));
    // Ctrl-C in the line closes the line, as Esc does, and it does not ask to quit.
    key(&mut app, 3.1, Key::Cancel);
    assert!(matches!(&app.card, Some(Card::Task(card)) if card.why.is_none()));
    key(&mut app, 3.2, Key::Esc);
    assert_eq!(app.card, None);
}

#[test]
fn the_keys_of_the_other_states_open_the_session_or_approve_again() {
    for (id, k, command) in [
        ("V-6", Key::Enter, vec!["task", "open", "V-6", "--herdr"]),
        (
            "V-6",
            Key::Char('o'),
            vec!["task", "open", "V-6", "--herdr"],
        ),
        (
            "V-4",
            Key::Char('o'),
            vec!["task", "open", "V-4", "--herdr"],
        ),
        ("V-2", Key::Char('a'), vec!["task", "reopen", "V-2"]),
        ("V-3", Key::Char('a'), vec!["task", "reopen", "V-3"]),
    ] {
        let mut app = card_of(id);
        assert_eq!(args(&key(&mut app, 3.0, k)), [command], "{id} {k:?}");
    }
    // A key of another state does nothing: no approval of a task in work, and no reject of a
    // done task.
    for (id, k) in [
        ("V-4", Key::Char('a')),
        ("V-2", Key::Char('x')),
        ("V-7", Key::Enter),
    ] {
        let mut app = card_of(id);
        assert!(args(&key(&mut app, 3.0, k)).is_empty(), "{id} {k:?}");
        assert!(matches!(&app.card, Some(Card::Task(card)) if card.why.is_none()));
    }
}

#[test]
fn a_command_that_fails_shows_its_reason_on_the_card() {
    let mut app = card_of("V-6");
    let fx = key(&mut app, 3.0, Key::Enter);
    end(
        &mut app,
        3.5,
        &fx,
        1,
        "",
        "error: the Vision task V-4 is in work now, and only one fix runs at a time. V-6 opens after `vision task done V-4`\n",
    );
    assert!(matches!(&app.card, Some(Card::Task(card)) if matches!(card.run, Run::Failed(_))));
    let text = screen(&app);
    assert!(text.contains("It did not work:"), "{text}");
    assert!(text.contains("V-4 is in work now"), "{text}");
    // The keys still work, so the person can try again.
    assert_eq!(args(&key(&mut app, 4.0, Key::Enter)).len(), 1);
}

#[test]
fn i_starts_a_run_of_the_inspector_only_in_the_tab_of_the_tasks() {
    let mut app = tab_of(tasks(), status());
    let fx = key(&mut app, 3.0, Key::Char('i'));
    assert_eq!(args(&fx), [["inspect"]]);
    end(
        &mut app,
        3.5,
        &fx,
        0,
        "Started the Inspector turn t1.\n",
        "",
    );
    assert_eq!(
        notice(&app),
        "The Inspector reads Vision now. Its tasks show here in some minutes."
    );
    let mut work = home_with(SIZE, with_tasks(tasks(), status()), Some(queue()));
    assert!(args(&key(&mut work, 3.0, Key::Char('i'))).is_empty());
    assert_eq!(Action::Inspect.label(), "The run of the Inspector");
}

#[test]
fn a_long_card_scrolls_and_keeps_its_keys_in_view() {
    let mut long = task(9, State::Proposed, "high", "A task with a long finding", 10);
    long.finding = (1..=30)
        .map(|n| format!("Line {n} of the finding."))
        .collect::<Vec<_>>()
        .join("\n");
    let mut app = tab_of(vec![long], status());
    key(&mut app, 2.2, Key::Enter);
    let top = screen(&app);
    assert!(top.contains("Line 1 of the finding."), "{top}");
    assert!(!top.contains("PROPOSED FIX"), "{top}");
    assert!(top.contains("a approve and fix"), "{top}");
    assert!(top.contains("more · ↑↓"), "{top}");
    for _ in 0..200 {
        key(&mut app, 2.3, Key::Down);
    }
    let end = screen(&app);
    assert!(end.contains("PROPOSED FIX"), "{end}");
    assert!(!end.contains("Line 1 of the finding."), "{end}");
    assert!(end.contains("a approve and fix"), "{end}");
    // The scroll stops at the end of the text, so one page up shows earlier lines at once.
    key(&mut app, 2.4, Key::PageUp);
    assert_ne!(screen(&app), end);
}
