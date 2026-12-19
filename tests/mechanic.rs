//! The Mechanic of section 11.8 through `vision tick`, with a demo world: a job fails on a tool
//! of the machine, the tick starts one Mechanic turn, Vision runs the repair job that it picks,
//! and the step starts again.

mod pipeline_support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use pipeline_support::{ends_with, result, World, KEY};
use serde_json::{json, Value};
use vision::mechanic::{self, Stored};

const LONG: Duration = Duration::from_secs(90);

/// The line of standard error of the job `tools` while its marker is missing.
const MISSING: &str = "Could not find gem webauthn-3.5.2 in locally installed gems";

/// A private demo adapter with one turn step whose end fact is the job `tools`. That job fails
/// while the file `marker` is missing, as a precheck fails while a gem is missing. The job
/// `repair-gems` runs `repair`.
fn tools_adapter(world: &World, marker: &Path, repair: &str) {
    let marker = marker.display().to_string();
    let repair = repair.to_string();
    world.write_adapter(move |text| {
        let scripts = text
            .lines()
            .find(|l| l.starts_with("scripts = "))
            .unwrap()
            .to_string();
        let tools = format!("test -f '{marker}' || {{ echo '{MISSING}' >&2; exit 7; }}");
        format!(
            r#"name = "demo"
base = "origin/main"
{scripts}

[[step]]
id = "work"
kind = "turn"
agent = "builder"
turn = "worker"
expects = [{{ job = "tools" }}]
next = "done"

[[step]]
id = "done"
kind = "end"

[jobs.tools]
command = {tools}

[jobs.repair-gems]
command = {repair}
"#,
            tools = serde_json::to_string(&tools).unwrap(),
            repair = serde_json::to_string(&repair).unwrap(),
        )
    });
}

/// The world with the Mechanic on, a builder that only ends its turns, and an Explainer that
/// gives a valid text, so that its turns end at once.
fn world_with(marker: &Path, repair: &str, pick: Value) -> World {
    let world = World::with_clones(1);
    tools_adapter(&world, marker, repair);
    world.edit_config(|doc| {
        let mut jobs = toml_edit::Array::new();
        jobs.push("repair-gems");
        doc["mechanic"]["jobs"] = toml_edit::value(jobs);
    });
    world.scenario(
        "builder",
        "work",
        json!([ends_with(result("Did the work.", &[]))]),
    );
    world.scenario(
        "explainer",
        "",
        json!([ends_with(json!({"explanations": [{
            "item": KEY,
            "headline": "A job failed",
            "what": "The job tools did not pass.",
            "options": ["Retry (r)"]
        }]}))]),
    );
    world.scenario("mechanic", "", json!([ends_with(pick)]));
    world
}

/// The last run of the Mechanic for DEMO-12.
fn stored(world: &World) -> Option<Stored> {
    let ctx = vision::ctx::Ctx::new(vision::paths::Paths::new(&world.vision));
    mechanic::read(&ctx.paths, &pipeline_support::key())
}

fn outcome(world: &World) -> String {
    stored(world).map(|s| s.outcome).unwrap_or_default()
}

/// The items that the runs of the Mechanic got, oldest run first.
fn items(world: &World) -> Vec<Value> {
    let dir = world.vision.join("tickets/mechanic/repair");
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    folders.sort();
    folders
        .iter()
        .map(|f| serde_json::from_str(&std::fs::read_to_string(f.join("item.json")).unwrap()))
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn a_job_that_fails_on_a_tool_gets_its_repair_and_the_step_starts_again() {
    let marker = tempfile::tempdir().unwrap();
    let marker = marker.path().join("gems-installed");
    let repair = format!("touch '{}'", marker.display());
    let world = world_with(
        &marker,
        &repair,
        json!({
            "machine": true,
            "jobs": ["repair-gems", "rm -rf /"],
            "why": "The gem webauthn is missing. bundle install puts it in place."
        }),
    );
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the repair of DEMO-12", LONG, |w| {
        outcome(w) == mechanic::REPAIRED
    });
    assert!(marker.is_file(), "the repair job ran");
    world.tick_until("the end of DEMO-12", LONG, |w| {
        w.step().as_deref() == Some("done")
    });

    // The turn got the stop as data, the repair jobs with their commands, and the clone.
    let items = items(&world);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item["ticket"], KEY);
    assert_eq!(item["step"], "work");
    let reason = item["reason"]["untrusted"].as_str().unwrap();
    assert!(reason.contains("the job tools did not pass"), "{reason}");
    assert!(reason.contains(MISSING), "{reason}");
    assert_eq!(
        item["jobs"],
        json!([{"name": "repair-gems", "command": repair}])
    );
    assert_eq!(item["clone"], world.clones[0].display().to_string());
    assert_eq!(
        item["folder"],
        world.vision.join("tickets").join(KEY).display().to_string()
    );

    // Only the job of the list ran, and the tick, not the person, started the step again.
    let stored = stored(&world).unwrap();
    assert_eq!(stored.jobs, ["repair-gems"]);
    assert_eq!(
        stored.why,
        "The gem webauthn is missing. bundle install puts it in place."
    );
    let retries: Vec<String> = world
        .ledger()
        .events_of_ticket(KEY)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "retry")
        .map(|e| e.actor)
        .collect();
    assert_eq!(retries, ["tick"]);
    assert!(world
        .log_text()
        .contains("retry: DEMO-12 at the step work, after a repair of the Mechanic"));

    // The turn after the repair learns who started the step again, and why.
    let turns = world.vision.join("tickets").join(KEY).join("turns");
    let messages: Vec<String> = std::fs::read_dir(&turns)
        .unwrap()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("facts.json")).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .filter_map(|facts| facts["message"].as_str().map(str::to_string))
        .filter(|message| message.contains("Mechanic"))
        .collect();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(
        messages[0].contains("Vision's Mechanic repaired the tools of the machine"),
        "{}",
        messages[0]
    );
    assert!(
        messages[0].ends_with(
            "What the Mechanic found: The gem webauthn is missing. bundle install puts it in place."
        ),
        "{}",
        messages[0]
    );

    // The ticket no longer waits, so later ticks start no other run.
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.scenario_runs("mechanic", ""), 1);
}

#[test]
fn a_failure_that_the_tools_did_not_cause_stays_with_the_person() {
    let marker = tempfile::tempdir().unwrap();
    let marker = marker.path().join("gems-installed");
    let repair = format!("touch '{}'", marker.display());
    let world = world_with(
        &marker,
        &repair,
        json!({
            "machine": false,
            "jobs": ["repair-gems"],
            "why": "A test of the change fails on its assertion."
        }),
    );
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the finding of the Mechanic", LONG, |w| {
        outcome(w) == mechanic::NO_REPAIR
    });
    assert!(!marker.exists(), "no repair job ran");
    assert_eq!(world.flags(), ["needs-you"]);

    // The same step and reason never get a second run.
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.scenario_runs("mechanic", ""), 1);
    assert_eq!(world.flags(), ["needs-you"]);
}

#[test]
fn a_repair_job_that_fails_leaves_the_stop_for_the_person() {
    let marker = tempfile::tempdir().unwrap();
    let marker = marker.path().join("gems-installed");
    let world = world_with(
        &marker,
        "echo 'mise ERROR: bad protocol version' >&2; exit 3",
        json!({
            "machine": true,
            "jobs": ["repair-gems"],
            "why": "The gem webauthn is missing."
        }),
    );
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the failed repair", LONG, |w| {
        outcome(w) == mechanic::REPAIR_FAILED
    });
    assert_eq!(world.flags(), ["needs-you"]);
    let applied = world
        .ledger()
        .events_of_kind(mechanic::EVENT_APPLIED, 10)
        .unwrap();
    let detail: Value = serde_json::from_str(applied[0].detail.as_deref().unwrap()).unwrap();
    let failed = detail["failed"].as_str().unwrap();
    assert!(failed.starts_with("repair-gems: "), "{failed}");
    assert!(failed.contains("bad protocol version"), "{failed}");
    assert_eq!(detail["retried"], false);
}
