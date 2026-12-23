//! The repair of a red env (section 11.3) through `vision tick`: one ticket at a time, with two
//! tickets, two clones, and the fake `claude`.

mod pipeline_support;

use std::time::{Duration, Instant};

use pipeline_support::{demo_dir, git, result, runs_then, World, KEY};
use serde_json::{json, Value};

const LONG: Duration = Duration::from_secs(90);

const OTHER: &str = "DEMO-13";

/// A world with two clones whose `observe` also gives the facts of the env staging that
/// [`set_staging`] wrote, and the steps of a deploy with its repair: the ticket waits for the
/// deploy, a red run at the tip starts again, and then a builder fixes it. `git.push` stands in
/// for the push of the fix, and it waits for `vision approve`.
fn env_world() -> World {
    let world = World::with_clones(2);
    let scripts = world.world.join("env-scripts");
    let demo = demo_dir();
    std::fs::create_dir_all(scripts.join("bin")).unwrap();
    for name in ["act", "job"] {
        std::os::unix::fs::symlink(demo.join("bin").join(name), scripts.join("bin").join(name))
            .unwrap();
    }
    let observe = scripts.join("bin/observe");
    std::fs::write(
        &observe,
        format!(
            "#!/usr/bin/env python3\nimport json, subprocess, sys\nrun = subprocess.run([{demo:?}], input=sys.stdin.read(), stdout=subprocess.PIPE, text=True)\nif run.returncode:\n    sys.exit(run.returncode)\nanswer = json.loads(run.stdout)\nif \"envs\" in answer:\n    answer[\"envs\"] = {{\"staging\": json.load(open({envs:?}))}}\nprint(json.dumps(answer))\n",
            demo = demo.join("bin/observe").display().to_string(),
            envs = world.world.join("staging.json").display().to_string(),
        ),
    )
    .unwrap();
    let mut mode = std::fs::metadata(&observe).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
    std::fs::set_permissions(&observe, mode).unwrap();
    let scripts = serde_json::to_string(&scripts.display().to_string()).unwrap();
    world.write_adapter(|_| {
        format!(
            r#"name = "demo"
base = "origin/main"
scripts = {scripts}

[[step]]
id = "deployed-staging"
kind = "wait"
watch = "envs.staging.deployed"
on = {{ "true" = "done" }}
wait = ["false"]
limit = 3
every = 1
interrupt = {{ "envs.staging.ci" = {{ red = "ci-staging-rerun" }}, "tracker_status" = {{ "In Progress" = "comments" }} }}

[[step]]
id = "ci-staging-rerun"
kind = "wait"
watch = "envs.staging.ci"
on = {{ green = "deployed-staging", red = "fix-ci-staging" }}
wait = ["running", "none"]
every = 1

[[step]]
id = "fix-ci-staging"
kind = "turn"
agent = "builder"
turn = "worker"
expects = ["doc:ci-fix.md"]
cap = "ci_fix"
next = "fixed-staging"

[[step]]
id = "fixed-staging"
kind = "check"
doc = "ci-fix.md"
line = "Fixed in: staging"
stop_line = "Fixed in: none"
next = "push-fix-staging"
fail = "deployed-staging"

[[step]]
id = "push-fix-staging"
kind = "act"
run = ["git.push"]
next = "deployed-staging"

[[step]]
id = "comments"
kind = "human"
action = "approve-plan"
next = "done"

[[step]]
id = "done"
kind = "end"

[verbs."git.push"]
mode = "ask"
leaves = true
"#
        )
    });
    world
}

/// The facts of the env staging that each later `observe` gives.
fn set_staging(world: &World, ci: &str, deployed: bool) {
    std::fs::write(
        world.world.join("staging.json"),
        json!({"branch": "staging", "ci": ci, "deployed": deployed}).to_string(),
    )
    .unwrap();
}

/// The step, the flags, and the counters of a ticket.
fn state_of(world: &World, key: &str) -> (String, Vec<String>, Value) {
    let ledger = world.ledger();
    let row = ledger.ticket(key).unwrap().unwrap();
    (
        row.state.unwrap_or_default(),
        ledger.ticket_flags(key).unwrap(),
        serde_json::from_str(row.counts.as_deref().unwrap_or("null")).unwrap(),
    )
}

/// Both tickets wait for the deploy of the env, and the run at its tip is red.
fn two_tickets_on_a_red_env(fix: &str) -> World {
    let world = env_world();
    set_staging(&world, "red", false);
    world.scenario(
        "builder",
        "fix-ci-staging",
        json!([runs_then(
            "true",
            result("The cause is found.", &[("ci-fix.md", fix)])
        )]),
    );
    world.run(&["take", KEY]).expect_code(0);
    world.run(&["take", OTHER]).expect_code(0);
    world
}

#[test]
fn one_ticket_at_a_time_repairs_a_red_env_and_the_others_wait_with_no_entry() {
    let world = two_tickets_on_a_red_env("Raise the limit\n\nFixed in: staging\n");
    world.tick_to("push-fix-staging");
    // The first ticket holds the repair until its fix is pushed, longer than the limit of the
    // deploy step. The other one stays there: no turn, no entry, and no flag.
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        world.tick();
        let (step, flags, counts) = state_of(&world, OTHER);
        assert_eq!(step, "deployed-staging", "{}", world.log_text());
        assert!(flags.is_empty(), "{flags:?}");
        assert_eq!(counts["entries"], json!({"deployed-staging": 1}));
        assert_eq!(counts["visit"]["held_by"], KEY);
    }
    assert_eq!(world.step().as_deref(), Some("push-fix-staging"));
    let line = format!("{OTHER} waits at the step deployed-staging while {KEY} repairs");
    assert_eq!(
        world.log_text().matches(&line).count(),
        1,
        "one line for a wait: {}",
        world.log_text()
    );

    // The push of the fix starts a new run, and the env takes it.
    set_staging(&world, "green", true);
    let head = git(world.clone(), &["rev-parse", "HEAD"]);
    world
        .run(&["approve", KEY, "git.push", &head])
        .expect_code(0);
    world.tick_until("both deploys", LONG, |w| {
        [KEY, OTHER].iter().all(|k| state_of(w, k).0 == "done")
    });
    assert!(world.ledger().turns_of_ticket(OTHER).unwrap().is_empty());
    assert_eq!(world.turns_of("fix-ci-staging"), 1);
}

#[test]
fn a_repair_that_needs_the_person_lets_the_next_ticket_repair_the_env() {
    let world = two_tickets_on_a_red_env("The CI machine is down\n\nFixed in: none\n");
    world.tick_until("the flag of the first ticket", LONG, |w| {
        w.flags() == ["needs-you"]
    });
    assert_eq!(world.step().as_deref(), Some("fixed-staging"));
    world.tick_until("the repair of the other ticket", LONG, |w| {
        state_of(w, OTHER).2["entries"]["fix-ci-staging"] == 1
    });
}

#[test]
fn a_ticket_that_waits_for_the_repair_of_another_one_still_follows_its_other_interrupts() {
    let world = two_tickets_on_a_red_env("Raise the limit\n\nFixed in: staging\n");
    world.tick_to("push-fix-staging");
    assert_eq!(state_of(&world, OTHER).0, "deployed-staging");
    world.world_cmd(&["status", world.root(), OTHER, "In Progress"]);
    world.tick_until("the other interrupt", LONG, |w| {
        state_of(w, OTHER).0 == "comments"
    });
}
