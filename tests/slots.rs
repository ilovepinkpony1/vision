//! The slots and the queue of section 11.3 through `vision take`, `vision tick`, `vision stop`,
//! and the continue, with a demo world and one clone.

mod pipeline_support;

use std::path::Path;
use std::time::Duration;

use pipeline_support::{git, World, KEY};
use serde_json::{json, Value};
use vision::adapters::jira_github::jobs::{app_state_path, running_since};

const LONG: Duration = Duration::from_secs(90);
const WAITS: &str = "waits-for-slot";

/// A private demo adapter around one wait step. The act steps run `ci.run` in the mode ask, so a
/// ticket there holds its slot until `vision approve`. The wait step `watch` only watches the
/// tracker status: a ticket there can give its slot, and the status Done moves it to `second`,
/// which needs a slot again.
fn slot_adapter(world: &World) {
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
run = ["ci.run"]
next = "watch"

[[step]]
id = "watch"
kind = "wait"
watch = "tracker_status"
on = {{ "Done" = "second" }}
wait = ["To Do", "In Progress"]
every = 1

[[step]]
id = "second"
kind = "act"
run = [{{ verb = "ci.run", args = {{ round = 2 }} }}]
next = "done"

[[step]]
id = "done"
kind = "end"

[verbs."ci.run"]
mode = "ask"
"#
        )
    });
}

/// A third ticket of the tracker, so that two takes can wait behind a ticket that started.
fn add_ticket(world: &World, key: &str) {
    let mut tracker = world.world_json("tracker.json");
    tracker["tickets"].as_array_mut().unwrap().push(json!({
        "key": key, "title": "Add divide to the calculator",
        "description": "Add a function divide(a, b) that gives a divided by b, with a test.",
        "status": "To Do", "assignee": null, "type": "Story",
    }));
    std::fs::write(
        world.world.join("tracker.json"),
        serde_json::to_string_pretty(&tracker).unwrap(),
    )
    .unwrap();
}

fn row(world: &World, key: &str) -> vision::ledger::TicketRow {
    world
        .ledger()
        .ticket(key)
        .unwrap()
        .unwrap_or_else(|| panic!("{key} has no row"))
}

fn clone_of(world: &World, key: &str) -> Option<String> {
    row(world, key).clone.filter(|c| !c.trim().is_empty())
}

fn step_of(world: &World, key: &str) -> String {
    row(world, key).state.unwrap_or_default()
}

fn flags_of(world: &World, key: &str) -> Vec<String> {
    row(world, key)
        .flags
        .and_then(|f| serde_json::from_str(&f).ok())
        .unwrap_or_default()
}

fn counts_of(world: &World, key: &str) -> Value {
    row(world, key)
        .counts
        .and_then(|c| serde_json::from_str(&c).ok())
        .unwrap_or(Value::Null)
}

fn reason_of(world: &World, key: &str, flag: &str) -> String {
    counts_of(world, key)["reasons"][flag]["reason"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// The details of the events `slot` of a ticket, oldest first.
fn slot_events(world: &World, key: &str) -> Vec<Value> {
    world
        .ledger()
        .events_of_ticket(key)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "slot")
        .filter_map(|e| serde_json::from_str(e.detail.as_deref()?).ok())
        .collect()
}

/// Approves the operation of `key` that waits in the mode ask.
fn approve(world: &World, key: &str) {
    let status = world.run(&["status", "--json"]).json();
    let id = status["needs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "operation" && n["ticket"] == key)
        .and_then(|n| n["id"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| panic!("no operation of {key} waits: {status}"));
    let (verb, commit) = id.split_once(' ').unwrap();
    world.run(&["approve", key, verb, commit]).expect_code(0);
}

fn waits_for_approval(world: &World, key: &str) -> bool {
    world.run(&["status", "--json"]).json()["needs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["kind"] == "operation" && n["ticket"] == key)
}

fn branch_of(clone: &Path) -> String {
    git(clone, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string()
}

#[test]
fn an_idle_ticket_gives_its_slot_and_a_ticket_that_started_comes_back_before_a_new_take() {
    let world = World::with_clones(1);
    slot_adapter(&world);
    add_ticket(&world, "DEMO-14");
    let clone = world.clone().to_path_buf();
    let clone_text = clone.display().to_string();

    // DEMO-12 takes the slot. Its verb waits for an approval, so it holds the slot.
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the verb of DEMO-12 waits", LONG, |w| {
        waits_for_approval(w, KEY)
    });
    let queued = world.run(&["take", "DEMO-13"]);
    queued.expect_code(0);
    assert!(
        queued.stdout.starts_with(
            "Queued DEMO-13 at the step first: no slot is free, and it is 1st in line."
        ),
        "{queued:?}"
    );
    assert!(
        queued
            .stdout
            .contains(&format!("{clone_text}: DEMO-12 holds it (step first)")),
        "{queued:?}"
    );
    assert_eq!(clone_of(&world, "DEMO-13"), None);
    assert_eq!(flags_of(&world, "DEMO-13"), [WAITS]);
    assert_eq!(
        reason_of(&world, "DEMO-13", WAITS),
        "1st in line: no slot is free"
    );
    let status = world.run(&["status", "--json"]).json();
    assert!(
        status["needs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["ticket"] != "DEMO-13"),
        "a ticket in the queue needs nothing of the person: {status}"
    );

    // The approval moves DEMO-12 to the step watch, which only watches: its slot goes to
    // DEMO-13, and DEMO-12 waits in the background.
    approve(&world, KEY);
    world.tick_until("DEMO-13 holds the clone", LONG, |w| {
        clone_of(w, "DEMO-13").is_some()
    });
    assert_eq!(step_of(&world, KEY), "watch");
    assert_eq!(clone_of(&world, KEY), None, "DEMO-12 is in the background");
    assert_eq!(
        clone_of(&world, "DEMO-13").as_deref(),
        Some(clone_text.as_str())
    );
    assert!(flags_of(&world, "DEMO-13").is_empty());
    assert_eq!(branch_of(&clone), "vision/DEMO-13");
    let gave = slot_events(&world, KEY);
    assert_eq!(gave.len(), 1, "{gave:?}");
    assert_eq!(gave[0]["gave"], clone_text.as_str());
    assert_eq!(gave[0]["to"], "DEMO-13");
    assert_eq!(counts_of(&world, KEY)["slot"]["last"], clone_text.as_str());
    let kinds: Vec<String> = world
        .ledger()
        .events_of_ticket("DEMO-13")
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert!(
        kinds.starts_with(&["queued".to_string()]) && kinds.contains(&"take".to_string()),
        "{kinds:?}"
    );
    let now = world.run(&["status", "--json"]).json()["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["key"] == KEY)
        .map(|t| t["now"].as_str().unwrap_or_default().to_string())
        .unwrap();
    assert!(now.starts_with("in the background, waits"), "{now}");

    // The background ticket is still watched: Done moves it to the step second, which needs a
    // slot. DEMO-13 holds the slot while its verb waits, so DEMO-12 waits in the queue.
    world.tick_until("the verb of DEMO-13 waits", LONG, |w| {
        waits_for_approval(w, "DEMO-13")
    });
    world.world_cmd(&["status", world.root(), KEY, "Done"]);
    world.tick_until("DEMO-12 waits for a slot", LONG, |w| {
        flags_of(w, KEY).iter().any(|f| f == WAITS)
    });
    assert_eq!(step_of(&world, KEY), "second");
    assert_eq!(
        reason_of(&world, KEY, WAITS),
        "1st in line: no slot is free"
    );

    // A new take comes after DEMO-12, which started first.
    let late = world.run(&["take", "DEMO-14"]);
    late.expect_code(0);
    assert!(
        late.stdout.starts_with(
            "Queued DEMO-14 at the step first: no slot is free, and it is 2nd in line."
        ),
        "{late:?}"
    );

    // DEMO-13 only watches after its approval: DEMO-12 gets the slot, not DEMO-14.
    approve(&world, "DEMO-13");
    world.tick_until("DEMO-12 holds the clone again", LONG, |w| {
        clone_of(w, KEY).is_some()
    });
    assert_eq!(branch_of(&clone), "vision/DEMO-12");
    assert!(flags_of(&world, KEY).is_empty());
    assert_eq!(clone_of(&world, "DEMO-13"), None);
    assert_eq!(step_of(&world, "DEMO-13"), "watch");
    assert_eq!(clone_of(&world, "DEMO-14"), None);
    world.tick();
    assert_eq!(
        reason_of(&world, "DEMO-14", WAITS),
        "1st in line: no slot is free"
    );
    let took = slot_events(&world, KEY);
    assert_eq!(
        took.last().unwrap()["took"],
        clone_text.as_str(),
        "{took:?}"
    );

    // DEMO-12 ends: its slot goes to DEMO-14, and DEMO-13 stays in the background.
    world.tick_until("the second verb of DEMO-12 waits", LONG, |w| {
        waits_for_approval(w, KEY)
    });
    approve(&world, KEY);
    world.tick_until("DEMO-14 holds the clone", LONG, |w| {
        clone_of(w, "DEMO-14").is_some()
    });
    assert!(counts_of(&world, KEY)["finished"].is_string());
    assert_eq!(clone_of(&world, "DEMO-13"), None);
    assert_eq!(branch_of(&clone), "vision/DEMO-14");
}

#[test]
fn a_stop_takes_a_ticket_out_of_the_queue_and_a_continue_puts_it_back_at_the_end() {
    let world = World::with_clones(1);
    slot_adapter(&world);
    world.run(&["take", KEY]).expect_code(0);
    world.run(&["take", "DEMO-13"]).expect_code(0);
    assert_eq!(flags_of(&world, "DEMO-13"), [WAITS]);

    let stop = world.run(&["stop", "DEMO-13"]);
    stop.expect_code(0);
    assert!(
        stop.stdout.contains("It leaves the queue of the slots."),
        "{stop:?}"
    );
    assert_eq!(flags_of(&world, "DEMO-13"), ["stopped"]);
    world.tick();
    assert_eq!(
        flags_of(&world, "DEMO-13"),
        ["stopped"],
        "a stopped ticket stays out"
    );

    let again = world.run(&["take", "DEMO-13"]);
    again.expect_code(0);
    assert!(
        again.stdout.starts_with(
            "Queued DEMO-13 at the step first: no slot is free, and it is 1st in line."
        ),
        "{again:?}"
    );
    assert_eq!(flags_of(&world, "DEMO-13"), [WAITS]);

    // DEMO-12 stops: its slot is free, and the next pass gives it to DEMO-13.
    world.run(&["stop", KEY]).expect_code(0);
    world.tick_until("DEMO-13 holds the clone", LONG, |w| {
        clone_of(w, "DEMO-13").is_some()
    });
    assert_eq!(branch_of(world.clone()), "vision/DEMO-13");

    // A continue of DEMO-12 finds no slot: DEMO-13 holds it, and it does not only watch.
    world.tick_until("the verb of DEMO-13 waits", LONG, |w| {
        waits_for_approval(w, "DEMO-13")
    });
    let busy = world.run(&["take", KEY]);
    busy.expect_code(1);
    assert!(
        busy.stderr.contains("no slot is free for DEMO-12 now"),
        "{busy:?}"
    );
    assert_eq!(flags_of(&world, KEY), ["stopped"]);

    // After its approval DEMO-13 only watches, so a continue of DEMO-12 takes its slot.
    approve(&world, "DEMO-13");
    world.tick_until("DEMO-13 waits at watch", LONG, |w| {
        step_of(w, "DEMO-13") == "watch"
    });
    let back = world.run(&["take", KEY]);
    back.expect_code(0);
    assert_eq!(branch_of(world.clone()), "vision/DEMO-12");
    assert_eq!(
        clone_of(&world, KEY).as_deref(),
        Some(world.clone().display().to_string().as_str())
    );
    assert_eq!(clone_of(&world, "DEMO-13"), None);
    assert!(flags_of(&world, KEY).is_empty(), "{back:?}");
}

#[test]
fn a_clone_with_changes_is_no_free_slot_and_the_take_waits_until_it_is_clean() {
    let world = World::new();
    std::fs::write(world.clone().join("scratch.txt"), "work in progress").unwrap();
    let run = world.run(&["take", KEY]);
    run.expect_code(0);
    assert!(
        run.stdout
            .contains("its work tree has 1 change(s), such as `?? scratch.txt`"),
        "{run:?}"
    );
    assert_eq!(clone_of(&world, KEY), None);
    std::fs::remove_file(world.clone().join("scratch.txt")).unwrap();
    world.tick();
    assert!(clone_of(&world, KEY).is_some());
    assert_eq!(step_of(&world, KEY), "refine");
    assert!(flags_of(&world, KEY).is_empty());
}

/// A private demo adapter whose act step `first` runs `ci.run` in the mode ask, so the ticket
/// holds its slot until `vision approve`. Then the ticket reaches its end.
fn end_adapter(world: &World) {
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
run = ["ci.run"]
next = "done"

[[step]]
id = "done"
kind = "end"

[verbs."ci.run"]
mode = "ask"
"#
        )
    });
}

#[test]
fn a_ticket_that_ends_with_changes_in_its_clone_leaves_them_under_a_ref_and_frees_the_slot() {
    let world = World::with_clones(1);
    end_adapter(&world);
    let clone = world.clone().to_path_buf();
    let clone_text = clone.display().to_string();

    // DEMO-12 holds the slot while its verb waits. A merge with no commit waits in its clone,
    // as the job base-merge leaves one for the turn of Merger, and a file of a turn stays there.
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the verb of DEMO-12 waits", LONG, |w| {
        waits_for_approval(w, KEY)
    });
    let branch = branch_of(&clone);
    git(&clone, &["switch", "--quiet", "-c", "side"]);
    world.commit_in(
        &clone,
        &[("side.txt", "work of the base\n")],
        "Work of the base",
    );
    git(&clone, &["switch", "--quiet", &branch]);
    git(
        &clone,
        &["merge", "--quiet", "--no-ff", "--no-commit", "side"],
    );
    std::fs::write(clone.join("notes.txt"), "a note of a turn\n").unwrap();
    world.run(&["take", "DEMO-13"]).expect_code(0);
    assert_eq!(flags_of(&world, "DEMO-13"), [WAITS]);

    // DEMO-12 reaches its end. No ticket can come back for its changes, so they go under a
    // ref of Vision, and DEMO-13 takes the clean clone.
    approve(&world, KEY);
    world.tick_until("DEMO-13 holds the clone", LONG, |w| {
        clone_of(w, "DEMO-13").is_some()
    });
    assert!(counts_of(&world, KEY)["finished"].is_string());
    assert_eq!(branch_of(&clone), "vision/DEMO-13");
    let merge_head = git(&clone, &["rev-parse", "--git-path", "MERGE_HEAD"]);
    assert!(
        !clone.join(merge_head).exists(),
        "the merge no longer waits"
    );
    let cleaned: Vec<Value> = slot_events(&world, KEY)
        .into_iter()
        .filter(|e| e.get("cleaned").is_some())
        .collect();
    assert_eq!(cleaned.len(), 1, "{cleaned:?}");
    assert_eq!(cleaned[0]["cleaned"], clone_text.as_str());
    let kept = cleaned[0]["kept"].as_str().unwrap();
    assert!(kept.starts_with("refs/vision/leftover/DEMO-12/"), "{kept}");
    assert_eq!(
        git(&clone, &["show", &format!("{kept}:notes.txt")]),
        "a note of a turn"
    );
    assert_eq!(
        git(&clone, &["show", &format!("{kept}:side.txt")]),
        "work of the base"
    );
    let log = world.run(&["log", KEY]);
    assert!(
        log.stdout.contains(&format!(
            "cleaned the clone {clone_text} after the end of the ticket: its changes are in {kept}"
        )),
        "{log:?}"
    );
}

/// A private demo adapter whose first step opens a pull request for a branch that was never
/// pushed: the write fails, so the ticket gets the flag `needs-you` and waits for the person.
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

/// Takes `key` and ticks until a rule stops it with the flag `needs-you`.
fn take_until_it_needs_you(world: &World, key: &str) {
    world.run(&["take", key]).expect_code(0);
    world.tick_until(&format!("{key} needs you"), LONG, |w| {
        flags_of(w, key) == ["needs-you"]
    });
}

#[test]
fn a_ticket_that_waits_for_you_gives_its_slot_and_is_first_in_line_after_a_retry() {
    let world = World::with_clones(1);
    failing_adapter(&world);
    add_ticket(&world, "DEMO-14");
    let clone = world.clone().to_path_buf();
    let clone_text = clone.display().to_string();
    take_until_it_needs_you(&world, KEY);
    assert_eq!(clone_of(&world, KEY).as_deref(), Some(clone_text.as_str()));

    // DEMO-13 needs a slot: DEMO-12 waits for the person, and no work of it stays only in the
    // clone, so it gives its slot at once.
    let took = world.run(&["take", "DEMO-13"]);
    took.expect_code(0);
    assert!(
        took.stdout
            .contains("DEMO-12 gave its slot: it waits for you, and it is first in line"),
        "{took:?}"
    );
    assert_eq!(clone_of(&world, KEY), None);
    assert_eq!(
        clone_of(&world, "DEMO-13").as_deref(),
        Some(clone_text.as_str())
    );
    assert_eq!(branch_of(&clone), "vision/DEMO-13");
    assert_eq!(flags_of(&world, KEY), ["needs-you"], "the flag stays");
    let gave = slot_events(&world, KEY);
    assert_eq!(gave.len(), 1, "{gave:?}");
    assert_eq!(gave[0]["waits_for_you"], true);
    assert_eq!(gave[0]["to"], "DEMO-13");
    assert!(counts_of(&world, KEY)["slot"]["waited"].is_string());
    let timeline = world.run(&["log", KEY]);
    assert!(
        timeline.stdout.contains(&format!(
            "gave the clone {clone_text} to DEMO-13: the ticket waits for you at the step first"
        )),
        "{timeline:?}"
    );
    world.tick_until("DEMO-13 needs you", LONG, |w| {
        flags_of(w, "DEMO-13") == ["needs-you"]
    });

    // DEMO-14 joins the queue behind nobody: DEMO-13 waits for the person, so it gives the
    // slot, and DEMO-14 holds it. Then the retry of DEMO-12 puts it first in line.
    world.run(&["take", "DEMO-14"]).expect_code(0);
    assert_eq!(
        clone_of(&world, "DEMO-14").as_deref(),
        Some(clone_text.as_str())
    );
    world.run(&["retry", KEY]).expect_code(0);
    assert_eq!(clone_of(&world, KEY), None);
    world.tick_until("DEMO-14 needs you", LONG, |w| {
        flags_of(w, "DEMO-14") == ["needs-you"]
    });
    world.tick_until("DEMO-12 holds the clone again", LONG, |w| {
        clone_of(w, KEY).is_some()
    });
    assert_eq!(branch_of(&clone), "vision/DEMO-12");
    assert!(counts_of(&world, KEY)["slot"]["waited"].is_null());
    assert_eq!(clone_of(&world, "DEMO-14"), None);
}

#[test]
fn a_ticket_that_waits_for_you_keeps_its_slot_while_work_stays_in_the_clone_or_you_discuss_it() {
    let world = World::with_clones(1);
    failing_adapter(&world);
    let clone = world.clone().to_path_buf();
    take_until_it_needs_you(&world, KEY);

    // A change in the work tree stays only in the clone: DEMO-12 keeps its slot.
    std::fs::write(clone.join("scratch.txt"), "work in progress").unwrap();
    let queued = world.run(&["take", "DEMO-13"]);
    queued.expect_code(0);
    assert!(
        queued.stdout.starts_with(
            "Queued DEMO-13 at the step first: no slot is free, and it is 1st in line."
        ),
        "{queued:?}"
    );
    assert!(clone_of(&world, KEY).is_some());

    // A commit that no ref holds stays only in a worktree inside the clone: DEMO-12 keeps it.
    // The clone ignores `.vision`, as after the first turn in it.
    std::fs::remove_file(clone.join("scratch.txt")).unwrap();
    let exclude = git(&clone, &["rev-parse", "--git-path", "info/exclude"]);
    let exclude = clone.join(exclude.trim());
    std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    std::fs::write(&exclude, ".vision/\n").unwrap();
    std::fs::create_dir_all(clone.join(".vision/fix")).unwrap();
    git(
        &clone,
        &["worktree", "add", "--detach", "--quiet", ".vision/fix/void"],
    );
    let fix = clone.join(".vision/fix/void");
    std::fs::write(fix.join("fix.txt"), "a fix").unwrap();
    git(&fix, &["add", "fix.txt"]);
    git(
        &fix,
        &["commit", "--quiet", "-m", "A fix that waits for its push"],
    );
    world.tick();
    assert!(clone_of(&world, KEY).is_some());
    assert_eq!(clone_of(&world, "DEMO-13"), None);
    git(
        &clone,
        &["worktree", "remove", "--force", ".vision/fix/void"],
    );

    // The person discusses DEMO-12: the session of `vision discuss` works in its clone.
    let discuss = world
        .ctx()
        .paths
        .ticket_dir(&pipeline_support::key())
        .join("discuss");
    std::fs::create_dir_all(&discuss).unwrap();
    let brief = discuss.join(format!(
        "{}.md",
        vision::util::time::compact(vision::util::time::now())
    ));
    std::fs::write(&brief, "# Brief\n").unwrap();
    world.tick();
    assert!(clone_of(&world, KEY).is_some());
    assert_eq!(clone_of(&world, "DEMO-13"), None);

    // With no brief since the stop, DEMO-12 gives its slot.
    std::fs::remove_file(&brief).unwrap();
    world.tick_until("DEMO-13 holds the clone", LONG, |w| {
        clone_of(w, "DEMO-13").is_some()
    });
    assert_eq!(clone_of(&world, KEY), None);
}

/// A card of a turn of the demo world.
fn card(text: &str) -> Value {
    json!({
        "text": text,
        "context": "The ticket does not say it.",
        "example": "subtract(5, 3) gives 2.",
        "evidence": "calc.py:4",
        "kind": "product",
        "area": ["calculator"],
        "topics": [],
        "options": [{"label": "Yes", "means": "do it"}, {"label": "No", "means": "leave it"}],
        "recommended": 0,
        "why": "It matches add."
    })
}

/// The output of a Judge turn that sends its one card to the person.
fn judge_asks(card: &str) -> Value {
    json!([{"do": "init"}, {"do": "result", "structured_output": {"answers": [
        {"card": card, "outcome": "ask", "basis": "none", "sources": [], "sure": false,
         "choice": null, "topics": [], "reason": "No decision covers it."}
    ]}}])
}

fn card_waits(world: &World, key: &str) -> bool {
    world.run(&["status", "--json"]).json()["needs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["kind"] == "card" && n["ticket"] == key)
}

#[test]
fn a_ticket_whose_card_waits_gives_its_slot_and_takes_the_same_clone_back_for_its_resume() {
    use pipeline_support::{ends_with, result};
    let world = World::with_clones(1);
    let clone = world.clone().to_path_buf();
    let clone_text = clone.display().to_string();
    world.scenario(
        "scout",
        "refine",
        json!([
            ends_with(json!({"kind": "questions", "summary": "One question.",
                "questions": [card("Must subtract take the same numbers as add?")]})),
            ends_with(json!({"kind": "questions", "summary": "One question.",
                "questions": [card("Must divide refuse a zero?")]})),
            ends_with(result(
                "Refined.",
                &[
                    ("refine.md", "# Refine\n\nsubtract goes next to add.\n"),
                    ("description.md", "Add subtract(a, b), with a test."),
                ]
            )),
        ]),
    );
    world.scenario(
        "judge",
        "",
        json!([judge_asks("Q-0001"), judge_asks("Q-0002")]),
    );

    // DEMO-12 asks a card that waits for the person: it gives its slot to DEMO-13.
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the card of DEMO-12", LONG, |w| card_waits(w, KEY));
    world.run(&["take", "DEMO-13"]).expect_code(0);
    assert_eq!(clone_of(&world, KEY), None);
    assert_eq!(
        clone_of(&world, "DEMO-13").as_deref(),
        Some(clone_text.as_str())
    );
    assert_eq!(branch_of(&clone), "vision/DEMO-13");

    // The session of DEMO-12 ran in the clone where DEMO-13 works now: `vision open` refuses
    // it, says what to do, and does not pause the ticket.
    let refused = |hint: &str| {
        let open = world.run(&["open", KEY]);
        open.expect_code(1);
        assert!(
            open.stderr.contains(&format!(
                "DEMO-12 gave its clone {clone_text} to another ticket while it waited for you, so its session cannot open there now. {hint}"
            )),
            "{open:?}"
        );
        assert!(!flags_of(&world, KEY).iter().any(|f| f == "paused"));
    };
    refused("Answer its cards first: `vision needs` shows them.");

    // The answer comes while DEMO-13 works: the session of DEMO-12 resumes only in its own
    // clone, so DEMO-12 waits for that clone, first in line.
    world
        .run(&[
            "answer",
            "Q-0001",
            "--choice",
            "1",
            "--why",
            "It matches add.",
        ])
        .expect_code(0);
    world.tick_until("DEMO-12 waits for its clone", LONG, |w| {
        flags_of(w, KEY).iter().any(|f| f == WAITS)
    });
    let reason = reason_of(&world, KEY, WAITS);
    assert!(
        reason.starts_with("1st in line: it waits for its clone ")
            && reason.ends_with(", where its session resumes"),
        "{reason}"
    );
    // The tick that set the flag can also start the turn of DEMO-13. Its session starts a
    // moment later, with no tick, and no tick can resume DEMO-12 meanwhile.
    let until = std::time::Instant::now() + LONG;
    while world.scenario_runs("scout", "refine") < 2 {
        assert!(
            std::time::Instant::now() < until,
            "the session of DEMO-13 never started:\n{}",
            world.log_text()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(world.scenario_runs("scout", "refine"), 2, "no resume yet");
    refused("It waits in the queue of the slots, and it takes a clone again when one is free");

    // DEMO-13 asks a card too and gives the clone back: DEMO-12 resumes there.
    world.tick_until("DEMO-12 holds its clone again", LONG, |w| {
        clone_of(w, KEY).is_some()
    });
    assert_eq!(clone_of(&world, KEY).as_deref(), Some(clone_text.as_str()));
    assert!(card_waits(&world, "DEMO-13"));
    assert_eq!(clone_of(&world, "DEMO-13"), None);
    world.tick_until("the resume of DEMO-12", LONG, |w| {
        w.scenario_runs("scout", "refine") == 3
    });
    let resumed = world.ledger().last_turn(KEY).unwrap().unwrap();
    let launch: Value = serde_json::from_str(
        &std::fs::read_to_string(
            world
                .ctx()
                .paths
                .turn(
                    &pipeline_support::key(),
                    &vision::paths::TurnId::parse(&resumed.id).unwrap(),
                )
                .dir
                .join("launch.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        std::fs::canonicalize(launch["plan"]["workdir"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(&clone).unwrap()
    );
    assert_eq!(branch_of(&clone), "vision/DEMO-12");
}

/// A process of a test that ends with the test.
struct Process(std::process::Child);

impl Process {
    /// `sleep` in a process group of its own, as the job app-start starts an app.
    fn sleep() -> Process {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new("sleep");
        command.arg("600").process_group(0);
        Process(command.spawn().unwrap())
    }

    fn pid(&self) -> i64 {
        i64::from(self.0.id())
    }

    fn runs(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Writes the state file of the job app-start for the app `pid` of the env `env` in `clone`,
/// with the start time `started`, as the job writes it. Gives its path.
fn app_state(clone: &Path, env: &str, pid: i64, started: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let folder = git(clone, &["rev-parse", "--absolute-git-dir"]);
    let path = app_state_path(Path::new(folder.trim()), clone, env);
    let state = json!({"clone": clone.display().to_string(), "env": env, "pid": pid,
                       "started": started, "head": null, "log": null});
    std::fs::write(&path, state.to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    path
}

#[test]
fn the_app_that_vision_started_in_a_clone_stops_when_the_clone_goes_to_another_ticket() {
    let world = World::with_clones(1);
    slot_adapter(&world);
    let clone = world.clone().to_path_buf();
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the verb of DEMO-12 waits", LONG, |w| {
        waits_for_approval(w, KEY)
    });

    // The job app-start started the app of DEMO-12 in the clone. The person started another
    // process, and a state file of an older app names its process id with another start time,
    // as when the system gives an id again.
    let mut app = Process::sleep();
    let started = running_since(app.pid()).unwrap();
    let ours = app_state(&clone, "local", app.pid(), &started);
    let mut theirs = Process::sleep();
    let old = app_state(&clone, "qa", theirs.pid(), "Mon Jan  1 00:00:00 2001");

    // A stop and a continue of DEMO-12 keep the clone on its branch: its app runs on.
    world.run(&["stop", KEY]).expect_code(0);
    world.run(&["take", KEY]).expect_code(0);
    world.tick_until("the verb of DEMO-12 waits again", LONG, |w| {
        waits_for_approval(w, KEY)
    });
    assert!(
        app.runs(),
        "the app of the ticket that holds the clone runs on"
    );
    assert!(ours.exists());

    // DEMO-12 only watches after its approval, so its slot goes to DEMO-13.
    world.run(&["take", "DEMO-13"]).expect_code(0);
    approve(&world, KEY);
    world.tick_until("DEMO-13 holds the clone", LONG, |w| {
        clone_of(w, "DEMO-13").is_some()
    });
    assert_eq!(branch_of(&clone), "vision/DEMO-13");
    let gone = std::time::Instant::now() + Duration::from_secs(10);
    while app.runs() && std::time::Instant::now() < gone {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        !app.runs(),
        "the app of DEMO-12 stops before DEMO-13 takes the clone"
    );
    assert!(!ours.exists(), "the state file of the stopped app goes");
    assert!(theirs.runs(), "a process that Vision did not start runs on");
    assert!(!old.exists(), "a state file whose app ended goes");
    let log = world.log_text();
    assert!(
        log.contains(&format!(
            "slots: stopped the app (process id {}) that Vision started in the clone {} on the branch vision/DEMO-12, before DEMO-13 takes the clone",
            app.pid(),
            clone.display()
        )),
        "{log}"
    );
    assert!(!log.contains(&format!("process id {})", theirs.pid())));

    // DEMO-12 comes back from the background into the clone of DEMO-13: the app that Vision
    // started for DEMO-13 stops too.
    world.tick_until("the verb of DEMO-13 waits", LONG, |w| {
        waits_for_approval(w, "DEMO-13")
    });
    let mut next = Process::sleep();
    let started = running_since(next.pid()).unwrap();
    let state = app_state(&clone, "local", next.pid(), &started);
    world.world_cmd(&["status", world.root(), KEY, "Done"]);
    approve(&world, "DEMO-13");
    world.tick_until("DEMO-12 holds the clone again", LONG, |w| {
        clone_of(w, KEY).is_some()
    });
    assert_eq!(branch_of(&clone), "vision/DEMO-12");
    let gone = std::time::Instant::now() + Duration::from_secs(10);
    while next.runs() && std::time::Instant::now() < gone {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        !next.runs(),
        "the app of DEMO-13 stops before DEMO-12 comes back"
    );
    assert!(!state.exists());
    assert!(theirs.runs());
    assert!(world.log_text().contains(&format!(
        "slots: stopped the app (process id {}) that Vision started in the clone {} on the branch vision/DEMO-13, before DEMO-12 takes the clone",
        next.pid(),
        clone.display()
    )));
}
