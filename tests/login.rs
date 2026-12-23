//! The login stops of section 11.10 through `vision tick`, with a demo world: a turn of DEMO-12
//! fails on the Claude login, so the ticket gets the flag `needs-you`. After the login works
//! again, a Claude turn of the Inspector ends with a result, and the tick starts the step of
//! DEMO-12 again by itself.

mod pipeline_support;

use std::path::Path;
use std::time::Duration;

use pipeline_support::{result, World, KEY};
use serde_json::{json, Value};

const LONG: Duration = Duration::from_secs(90);

/// What a headless session of Claude Code gives when its login expired.
const EXPIRED: &str =
    "Failed to authenticate. API Error: 401 OAuth access token has expired. Re-authenticate to continue.";

/// A private demo adapter with one turn step of the builder.
fn work_adapter(world: &World) {
    world.write_adapter(|text| {
        let scripts = text
            .lines()
            .find(|l| l.starts_with("scripts = "))
            .unwrap()
            .to_string();
        format!(
            r#"name = "demo"
base = "origin/main"
{scripts}

[[step]]
id = "work"
kind = "turn"
agent = "builder"
turn = "worker"
next = "done"

[[step]]
id = "done"
kind = "end"
"#
        )
    });
}

/// The steps of a turn that fails on the Claude login while the file `works` is missing, and
/// ends with `object` once that file exists.
fn login_turn(works: &Path, object: Value) -> Value {
    json!([[
        {"do": "init"},
        {"do": "result", "is_error": true, "result": EXPIRED, "cost": 0.0,
         "when": [{"file": works.display().to_string(),
                   "set": {"is_error": false, "result": "done", "structured_output": object,
                           "cost": 0.25}}]},
        {"do": "exit", "code": 0}
    ]])
}

/// The Inspector gives a valid result with no task, so its turn proves that the login works.
fn inspector_works(world: &World) {
    world.scenario(
        "inspector",
        "",
        json!([[
            {"do": "init"},
            {"do": "result", "structured_output": {"summary": "Nothing to change.", "tasks": []},
             "cost": 0.25},
            {"do": "exit", "code": 0}
        ]]),
    );
}

/// Runs `vision inspect` and ticks until its turn is applied. The ledger keeps whole seconds,
/// and a turn proves the login only when it started after the stop, so the run waits for the
/// next second first.
fn inspect(world: &World) {
    std::thread::sleep(Duration::from_millis(1100));
    let before = applied_inspections(world);
    world.run(&["inspect"]).expect_code(0);
    world.tick_until("the result of the Inspector", LONG, |w| {
        applied_inspections(w) > before
    });
}

fn applied_inspections(world: &World) -> usize {
    world
        .ledger()
        .events_of_kind("inspector-applied", 100)
        .unwrap()
        .len()
}

/// The events `retry` of DEMO-12: the actor, and `by` of the detail.
fn retries(world: &World) -> Vec<(String, String)> {
    world
        .ledger()
        .events_of_ticket(KEY)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "retry")
        .map(|e| {
            let detail: Value = e
                .detail
                .as_deref()
                .and_then(|d| serde_json::from_str(d).ok())
                .unwrap_or(Value::Null);
            (e.actor, detail["by"].as_str().unwrap_or("").to_string())
        })
        .collect()
}

/// The `message` of each turn of DEMO-12 that has one, oldest first.
fn messages(world: &World) -> Vec<String> {
    let turns = world.vision.join("tickets").join(KEY).join("turns");
    let mut folders: Vec<_> = std::fs::read_dir(&turns)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    folders.sort();
    folders
        .iter()
        .filter_map(|f| std::fs::read_to_string(f.join("facts.json")).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .filter_map(|facts| facts["message"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn a_login_stop_goes_on_by_itself_after_a_claude_turn_works_again() {
    let world = World::with_clones(1);
    work_adapter(&world);
    let works = world.user_home.join("login-works");
    world.scenario(
        "builder",
        "work",
        login_turn(&works, result("Did the work.", &[])),
    );
    world.scenario(
        "explainer",
        "",
        login_turn(
            &works,
            json!({"explanations": [{"item": KEY, "headline": "The login failed",
                   "what": "Claude Code could not log in.", "options": ["Log in"]}]}),
        ),
    );
    inspector_works(&world);

    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("DEMO-12 needs you", LONG, |w| w.flags() == ["needs-you"]);
    let reason = world.reason("needs-you");
    assert!(reason.contains(EXPIRED), "{reason}");

    // While the login is out, no Claude turn ends with a result: the flag and its reason stay.
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.flags(), ["needs-you"]);
    assert_eq!(world.reason("needs-you"), reason);
    assert!(retries(&world).is_empty(), "{:?}", retries(&world));
    let builder_runs = world.scenario_runs("builder", "work");
    let explainer_runs = world.scenario_runs("explainer", "");

    // The login works again. A Claude turn that started after the stop ends with a result, so
    // the tick starts the step again, as `vision retry` does, and the ticket goes on.
    std::fs::write(&works, "").unwrap();
    inspect(&world);
    world.tick_until("DEMO-12 goes on by itself", LONG, |w| {
        w.step().as_deref() == Some("done")
    });
    assert_eq!(retries(&world), [("tick".to_string(), "login".to_string())]);
    assert!(world
        .log_text()
        .contains("retry: DEMO-12 at the step work, after the Claude login worked again"));
    assert!(
        world.ledger().human_of(Some(KEY)).unwrap().is_empty(),
        "the person did not retry"
    );

    // The turn after the retry resumes the session of the stopped turn and learns why.
    let messages = messages(&world);
    let resumed = messages
        .iter()
        .find(|m| m.contains("The Claude login works again"))
        .unwrap_or_else(|| panic!("{messages:?}"));
    assert!(resumed.contains(EXPIRED), "{resumed}");
    assert!(
        resumed.contains("this turn resumes your session"),
        "{resumed}"
    );

    // During the outage, a turn that failed on the login got no instant `continue`, because it
    // fails the same way. A login stop clears by itself, so the Explainer started no turn for it.
    assert_eq!(builder_runs, 1, "the builder ran again at once");
    assert_eq!(explainer_runs, 0, "the Explainer ran for a login stop");
}

#[test]
fn a_ticket_whose_turns_still_fail_on_the_login_gets_three_retries_and_then_waits_for_the_person() {
    let world = World::with_clones(1);
    work_adapter(&world);
    // The builder never gets the login, but the turns of the Inspector work: Claude Code in the
    // pane of the builder can be logged out while headless turns still log in.
    let never = world.user_home.join("never");
    world.scenario(
        "builder",
        "work",
        login_turn(&never, result("Did the work.", &[])),
    );
    inspector_works(&world);

    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("DEMO-12 needs you", LONG, |w| w.flags() == ["needs-you"]);
    for round in 1..=3 {
        inspect(&world);
        world.tick_until("the next login stop of DEMO-12", LONG, |w| {
            w.scenario_runs("builder", "work") == round + 1 && w.flags() == ["needs-you"]
        });
    }
    assert_eq!(retries(&world).len(), 3);

    // A fourth Claude turn that works retries nothing: the flag stays for the person.
    inspect(&world);
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(retries(&world).len(), 3);
    assert_eq!(world.scenario_runs("builder", "work"), 4);
    assert_eq!(world.flags(), ["needs-you"]);
    assert!(
        world
            .log_text()
            .contains("login: DEMO-12 got 3 automatic retries after a login stop in 24 hours"),
        "{}",
        world.log_text()
    );

    // The retry of the person still works.
    world.run(&["retry", KEY]).expect_code(0);
    assert!(world.flags().is_empty());
}
