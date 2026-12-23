//! The Inspector of section 11.9 through `vision tick` and its commands, with a demo world: a
//! run makes a task of each proposal, the person approves or rejects each task, and a session
//! of the person's command makes the change of an approved task.

mod pipeline_support;
mod session_support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use pipeline_support::{ends_with, simple_scenarios, World, KEY};
use serde_json::{json, Value};
use session_support::{herdr_and_command, option, runs, wait_for_file};
use vision::ledger::Event;

const LONG: Duration = Duration::from_secs(90);

fn proposal(fingerprint: &str, title: &str) -> Value {
    json!({
        "fingerprint": fingerprint,
        "title": title,
        "finding": "The job of the local QA failed 5 times on 4 tickets.",
        "example": "DEMO-12 at qa-local: the app does not answer",
        "effect": "Each stop waits for the person.",
        "fix": "Start the app again before the job runs.",
        "area": "adapter",
        "severity": "high",
        "evidence": ["tickets/DEMO-12/qa.md"]
    })
}

fn result(tasks: Value) -> Value {
    json!([ends_with(json!({
        "summary": "I read the digest of 7 days.\nVision works, with two repeated stops.",
        "tasks": tasks
    }))])
}

fn every_four_hours(world: &World) {
    world.edit_config(|doc| doc["inspector"]["every_hours"] = toml_edit::value(4));
}

/// The tasks, as `vision tasks --all --json` gives them.
fn tasks(world: &World) -> Vec<Value> {
    let run = world.run(&["tasks", "--all", "--json"]);
    run.expect_code(0);
    run.json().as_array().cloned().unwrap()
}

fn states(world: &World) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = tasks(world)
        .iter()
        .map(|t| {
            (
                t["id"].as_str().unwrap().to_string(),
                t["state"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    all.sort();
    all
}

/// The folders of the runs of the Inspector, oldest first.
fn run_dirs(world: &World) -> Vec<PathBuf> {
    let dir = world.vision.join("tickets/inspector/inspect");
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    folders.sort();
    folders
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The detail of the newest event of a kind.
fn last_detail(world: &World, kind: &str) -> Value {
    let row = world.ledger().latest_event(kind).unwrap().unwrap();
    serde_json::from_str(row.detail.as_deref().unwrap()).unwrap()
}

#[test]
fn the_inspector_is_off_by_default_and_starts_only_by_hand() {
    let world = World::with_clones(1);
    world.scenario("inspector", "", result(json!([])));
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.scenario_runs("inspector", ""), 0);
    let list = world.run(&["tasks"]);
    list.expect_code(0);
    assert!(
        list.stdout.starts_with(
            "No Vision task waits. The Inspector starts no run by itself: inspector.every_hours is 0 in config.toml."
        ),
        "{list:?}"
    );

    let run = world.run(&["inspect"]);
    run.expect_code(0);
    assert!(
        run.stdout.starts_with("Started the Inspector turn "),
        "{run:?}"
    );
    world.tick_until("the result of the Inspector", LONG, |w| {
        w.ledger()
            .latest_event("inspector-applied")
            .unwrap()
            .is_some()
    });
    let applied = last_detail(&world, "inspector-applied");
    assert_eq!(applied["added"], json!([]));
    assert_eq!(
        applied["summary"],
        "I read the digest of 7 days. Vision works, with two repeated stops."
    );
    assert!(tasks(&world).is_empty());
}

#[test]
fn a_run_makes_a_task_of_each_proposal_and_the_person_decides_each_one() {
    let world = World::with_clones(1);
    every_four_hours(&world);
    world.scenario(
        "inspector",
        "",
        result(json!([
            proposal(
                "local-qa-app-error",
                "Start the app again when its login page fails"
            ),
            proposal("vpn-stop", "Say in the stop that the VPN is off"),
            proposal("local-qa-app-error", "The same problem in other words"),
        ])),
    );
    world.tick_until("the tasks of the first run", LONG, |w| tasks(w).len() == 2);
    assert_eq!(
        states(&world),
        [
            ("V-1".to_string(), "proposed".to_string()),
            ("V-2".to_string(), "proposed".to_string())
        ]
    );
    let applied = last_detail(&world, "inspector-applied");
    assert_eq!(applied["added"], json!(["V-1", "V-2"]));
    assert_eq!(
        applied["dropped"][0]["why"],
        "the task V-1 is about the same problem, and it is proposed"
    );

    // The turn got the digest, the tasks of before, and the folders that it can read.
    let dirs = run_dirs(&world);
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    let digest = read_json(&dirs[0].join("digest.json"));
    for part in [
        "since",
        "setup",
        "blocked_now",
        "stops",
        "failed_turns",
        "jobs",
        "helpers",
        "retries",
        "waits",
        "log",
        "steps",
    ] {
        assert!(
            digest.get(part).is_some(),
            "the digest lacks {part}: {digest}"
        );
    }
    assert_eq!(digest["last_run"], Value::Null);
    assert_eq!(read_json(&dirs[0].join("tasks.json")), json!([]));

    // The run of the next 4 hours did not come yet, so later ticks start none.
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.scenario_runs("inspector", ""), 1);

    // The list, and one task.
    let list = world.run(&["tasks"]);
    list.expect_code(0);
    assert!(
        list.stdout.contains("V-1    proposed  high     adapter"),
        "{list:?}"
    );
    assert!(
        list.stdout.contains("2 task(s) wait for your decision"),
        "{list:?}"
    );
    let show = world.run(&["task", "show", "v-1"]);
    show.expect_code(0);
    for part in [
        "V-1  Start the app again when its login page fails",
        "waits for your decision · severity high · area adapter",
        "Finding:\n  The job of the local QA failed 5 times on 4 tickets.",
        "Example:\n  DEMO-12 at qa-local: the app does not answer",
        "Effect now:\n  Each stop waits for the person.",
        "Proposed fix:\n  Start the app again before the job runs.",
        "Evidence:\n  tickets/DEMO-12/qa.md",
    ] {
        assert!(show.stdout.contains(part), "`{part}` is not in {show:?}");
    }

    // A reject needs a reason, and the reason stays with the task.
    let no_why = world.run(&["task", "reject", "V-2", " "]);
    no_why.expect_code(1);
    assert!(
        no_why.stderr.contains("give the reason of the reject"),
        "{no_why:?}"
    );
    world
        .run(&["task", "reject", "V-2", "the VPN is my job"])
        .expect_code(0);
    let approve = world.run(&["task", "approve", "1"]);
    approve.expect_code(0);
    assert_eq!(
        approve.stdout.trim(),
        "Approved V-1. Run `vision task open V-1` to start the session of its fix."
    );
    world.run(&["task", "approve", "V-1"]).expect_code(1);
    assert_eq!(
        states(&world),
        [
            ("V-1".to_string(), "approved".to_string()),
            ("V-2".to_string(), "rejected".to_string())
        ]
    );
    assert_eq!(last_detail(&world, "vision-task")["what"], "approved");

    // A run by hand gets the tasks of before with the reason of the reject, and the problem of
    // a rejected task becomes no task again.
    world.scenario(
        "inspector",
        "",
        result(json!([proposal("vpn-stop", "The VPN stop again")])),
    );
    world.run(&["inspect"]).expect_code(0);
    world.tick_until("the second run", LONG, |w| {
        last_detail(w, "inspector-applied")["dropped"]
            .as_array()
            .is_some_and(|d| d.len() == 1 && d[0]["title"] == "The VPN stop again")
    });
    assert_eq!(tasks(&world).len(), 2);
    let known = read_json(&run_dirs(&world)[1].join("tasks.json"));
    assert_eq!(known[1]["id"], "V-2");
    assert_eq!(known[1]["state"], "rejected");
    assert_eq!(known[1]["why"], "the VPN is my job");
    assert!(read_json(&run_dirs(&world)[1].join("digest.json"))["last_run"].is_string());

    // The end of the task, with its report.
    let done = world.run(&["task", "done", "V-1", "Changed bin/app-start."]);
    done.expect_code(0);
    assert!(
        done.stdout.starts_with("V-1 is done. Its report is "),
        "{done:?}"
    );
    assert_eq!(
        std::fs::read_to_string(world.vision.join("tasks/V-1/report.md")).unwrap(),
        "Changed bin/app-start.\n"
    );
    world
        .run(&["task", "reopen", "V-1", "the stop came back"])
        .expect_code(0);
    assert_eq!(states(&world)[0].1, "approved");
}

#[test]
fn a_removed_ticket_leaves_the_blocked_list_and_its_stop_stays() {
    let world = World::with_clones(1);
    simple_scenarios(&world);
    world.edit_config(|doc| doc["budget"]["reader"] = toml_edit::value(0));
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the flag needs-you", LONG, |w| {
        w.flags().iter().any(|f| f == "needs-you")
    });
    let digest = || {
        let now = vision::util::time::now();
        vision::inspector::digest::build(&world.ctx(), &world.ledger(), now, None).unwrap()
    };
    let blocked = |digest: &Value| -> Vec<String> {
        let list = digest["blocked_now"].as_array().unwrap();
        list.iter()
            .map(|t| t["ticket"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(blocked(&digest()), [KEY]);
    world.run(&["stop", KEY]).expect_code(0);
    assert_eq!(blocked(&digest()), [KEY]);

    // The removal keeps the flags on the ticket, but nothing of it waits for the person.
    world.run(&["remove", KEY]).expect_code(0);
    assert_eq!(world.flags(), ["needs-you", "stopped"]);
    let after = digest();
    assert_eq!(blocked(&after), Vec::<String>::new());
    assert_eq!(after["stops"][0]["tickets"], json!([KEY]));
}

#[test]
fn a_run_is_due_after_its_hours_and_only_when_vision_has_news() {
    let world = World::with_clones(1);
    every_four_hours(&world);
    world.scenario("inspector", "", result(json!([])));
    world.tick_until("the first run", LONG, |w| {
        w.ledger()
            .latest_event("inspector-applied")
            .unwrap()
            .is_some()
    });
    let ctx = world.ctx();
    let ledger = world.ledger();
    let now = vision::util::time::now();
    let due = |hours: i64| {
        vision::inspector::due(&ctx, &ledger, now + ::time::Duration::hours(hours)).unwrap()
    };
    // The hours passed, but the ledger got no stop and no failure since the run.
    assert_eq!(due(5), None);
    let mut flag = Event::now("tick", "flag").ticket("DEMO-12");
    flag.at = vision::util::time::rfc3339(now + ::time::Duration::minutes(10));
    ledger.add_event(&flag).unwrap();
    assert_eq!(due(3), None);
    assert_eq!(
        due(5).as_deref(),
        Some("4 hour(s) passed since the last run, and Vision has news")
    );
}

#[test]
fn an_approved_task_opens_its_session_in_a_tab_and_the_next_one_follows_its_end() {
    let world = World::with_clones(1);
    world.scenario(
        "inspector",
        "",
        result(json!([
            proposal("first", "Start the app again when its login page fails"),
            proposal("second", "Say in the stop that the VPN is off"),
        ])),
    );
    world.run(&["inspect"]).expect_code(0);
    world.tick_until("the tasks", LONG, |w| tasks(w).len() == 2);

    // With no Herdr, the approval only says how to open the session.
    let off = world.run(&["task", "approve", "V-2", "--open"]);
    off.expect_code(0);
    assert!(
        off.stdout.starts_with(
            "Approved V-2. [herdr] is off in config.toml, so run `vision task open V-2`"
        ),
        "{off:?}"
    );
    let refused = world.run(&["task", "open", "V-2", "--herdr"]);
    refused.expect_code(1);
    assert!(
        refused.stderr.contains("opens only in a tab of Herdr.app"),
        "{refused:?}"
    );
    // A proposed task opens no session.
    world.run(&["task", "open", "V-1"]).expect_code(1);

    let (state, out) = herdr_and_command(&world);
    let shell = [("SHELL", "/bin/sh")];
    let run = world.run_with(&["task", "approve", "V-1", "--open"], &shell);
    run.expect_code(0);
    let said = "Approved V-1.\nThe session of the fix of V-1 opens in the tab `V-1 fix` of the Herdr space vision. Its brief is ";
    assert!(run.stdout.starts_with(said), "{run:?}");
    let brief = PathBuf::from(run.stdout[said.len()..].trim_end().trim_end_matches('.'));
    assert_eq!(brief.parent().unwrap(), world.vision.join("tasks/V-1"));
    assert_eq!(states(&world)[0].1, "working");

    // One terminal in the source of Vision, with the home of Vision as one more folder.
    let all = runs(&state);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(
        option(&all[0], "--cwd"),
        Path::new(env!("CARGO_MANIFEST_DIR")).to_str()
    );
    let args = wait_for_file(&out.join("args"));
    let lines: Vec<&str> = args.lines().collect();
    assert_eq!(
        lines[..3],
        ["--add-dir", world.vision.to_str().unwrap(), "--"],
        "{args}"
    );
    assert!(
        lines[3].starts_with("I approved the Vision task V-1: Start the app again when its login page fails. Read the brief from Vision first: "),
        "{args}"
    );
    let text = std::fs::read_to_string(&brief).unwrap();
    for part in [
        "# Vision task V-1: Start the app again when its login page fails",
        "- Finding: The job of the local QA failed 5 times on 4 tickets.",
        "`vision task done V-1 --report FILE`",
        "## Change Vision",
        "## Rules for this session",
    ] {
        assert!(text.contains(part), "the brief lacks `{part}`:\n{text}");
    }

    // Only one fix runs at a time: the second task waits, and it opens after the first ends.
    let waits = world.run_with(&["task", "open", "V-2", "--herdr"], &shell);
    waits.expect_code(1);
    assert!(waits.stderr.contains("V-1 is in work now"), "{waits:?}");
    std::fs::remove_file(out.join("args")).unwrap();
    let report = world.vision.join("tasks/V-1/report.md");
    std::fs::write(
        &report,
        "The finding was right.\n\nChanged bin/app-start.\n",
    )
    .unwrap();
    let done = world.run_with(
        &["task", "done", "V-1", "--report", report.to_str().unwrap()],
        &shell,
    );
    done.expect_code(0);
    assert!(
        done.stdout
            .contains("The session of the fix of V-2 opens in the tab `V-2 fix`"),
        "{done:?}"
    );
    assert_eq!(
        states(&world),
        [
            ("V-1".to_string(), "done".to_string()),
            ("V-2".to_string(), "working".to_string())
        ]
    );
    assert_eq!(runs(&state).len(), 2);
    assert!(wait_for_file(&out.join("args")).contains("I approved the Vision task V-2"));
    // Each change of a task is an event: two approvals, two sessions, and one end.
    let changes: Vec<String> = world
        .ledger()
        .events_of_ticket("inspector")
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "vision-task")
        .map(|e| {
            let detail: Value = serde_json::from_str(e.detail.as_deref().unwrap()).unwrap();
            format!(
                "{} {}",
                detail["task"].as_str().unwrap(),
                detail["what"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        changes,
        [
            "V-2 approved",
            "V-1 approved",
            "V-1 opened",
            "V-1 done",
            "V-2 opened"
        ]
    );
}
