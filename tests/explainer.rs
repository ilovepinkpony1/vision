//! The Explainer of section 11.7 through `vision tick`, with a demo world: a rule stops a ticket,
//! the tick starts one Explainer turn, and its text reaches the facts of the ticket while the
//! flag keeps its step and its reason.

mod pipeline_support;

use std::path::PathBuf;
use std::time::Duration;

use pipeline_support::{ends_with, World, KEY};
use serde_json::{json, Value};
use vision::explainer::Explained;

const LONG: Duration = Duration::from_secs(90);

/// A private demo adapter whose first step opens the pull request before any commit, so the
/// write fails and a rule stops the ticket with the flag `needs-you`.
fn failing_adapter(world: &World) {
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
id = "first"
kind = "act"
run = ["pr.open"]
next = "done"

[[step]]
id = "done"
kind = "end"

[verbs."pr.open"]
mode = "auto"
leaves = true
"#
        )
    });
}

/// The explanation in the facts of DEMO-12, as the app reads it.
fn explained(world: &World) -> Option<Explained> {
    let ctx = vision::ctx::Ctx::new(vision::paths::Paths::new(&world.vision));
    let ledger = ctx.ledger().unwrap();
    vision::pipeline::facts::state_facts_of(&ctx, &ledger, KEY)
        .unwrap()
        .unwrap()
        .explained
}

/// The items that the runs of the Explainer got, oldest run first.
fn runs(world: &World) -> Vec<Value> {
    let dir = world.vision.join("tickets/explainer/explain");
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    folders.sort();
    folders
        .iter()
        .map(|f| serde_json::from_str(&std::fs::read_to_string(f.join("items.json")).unwrap()))
        .collect::<Result<_, _>>()
        .unwrap()
}

fn take_until_it_needs_you(world: &World) {
    failing_adapter(world);
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("DEMO-12 needs you", LONG, |w| w.flags() == ["needs-you"]);
}

#[test]
fn a_rule_that_stops_a_ticket_gets_one_plain_explanation_for_its_reason() {
    let world = World::with_clones(1);
    world.scenario(
        "explainer",
        "",
        json!([ends_with(json!({"explanations": [{
            "item": KEY,
            "headline": "The pull request did not open",
            "what": "Vision tried to open the pull request at the step first.\nThe forge refused it.",
            "options": ["Retry (r)", "Discuss it (C)"]
        }]}))]),
    );
    take_until_it_needs_you(&world);
    world.tick_until("the explanation of DEMO-12", LONG, |w| {
        explained(w).is_some()
    });

    let text = explained(&world).unwrap();
    assert_eq!(text.headline, "The pull request did not open");
    assert_eq!(
        text.what,
        "Vision tried to open the pull request at the step first. The forge refused it."
    );
    assert_eq!(text.options, ["Retry (r)", "Discuss it (C)"]);

    // The turn got the step, the reason as data, what a retry does, and the folder to read.
    let items = &runs(&world)[0];
    assert_eq!(items[0]["item"], KEY);
    assert_eq!(items[0]["step"], "first");
    assert_eq!(items[0]["kind"], "act");
    assert_eq!(items[0]["reason"]["untrusted"], world.reason("needs-you"));
    assert!(items[0]["retry"]
        .as_str()
        .unwrap()
        .contains("No agent starts"));
    assert_eq!(
        items[0]["folder"],
        world.vision.join("tickets").join(KEY).display().to_string()
    );

    // The explanation holds for this reason, so later ticks start no other run.
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.scenario_runs("explainer", ""), 1);
    assert_eq!(runs(&world).len(), 1);

    // A stopped ticket keeps its flag, but its options no longer fit, so the text goes away.
    world.run(&["stop", KEY]).expect_code(0);
    assert!(world.flags().contains(&"needs-you".to_string()));
    assert_eq!(explained(&world), None);
}

#[test]
fn a_reason_with_no_valid_explanation_gets_two_runs_and_then_shows_the_rule_alone() {
    let world = World::with_clones(1);
    world.scenario(
        "explainer",
        "",
        json!([ends_with(json!({"explanations": [{
            "item": KEY, "headline": " ", "what": "No headline.", "options": []
        }]}))]),
    );
    take_until_it_needs_you(&world);
    world.tick_until("two runs of the Explainer", LONG, |w| {
        w.scenario_runs("explainer", "") == 2
            && w.log_text().matches("gave no valid text").count() == 2
    });
    for _ in 0..3 {
        world.tick();
    }
    assert_eq!(world.scenario_runs("explainer", ""), 2);
    assert_eq!(explained(&world), None);
    assert_eq!(world.flags(), ["needs-you"]);
}
