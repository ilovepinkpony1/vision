//! `vision unblock` (section 15.3): one own Claude Code session of the person about each ticket
//! that waits. The demo world gives a real ticket that waits for the approval of its plan,
//! `tests/bin/fake-herdr` plays `herdr-app` and `hc`, and a small script plays the command of
//! `[discuss]`: it writes its arguments and its folder.

mod pipeline_support;
mod session_support;

use std::path::{Path, PathBuf};

use pipeline_support::{simple_scenarios, World, KEY};
use serde_json::json;
use session_support::{
    app_do, calls, herdr_and_command, option, runs, wait_for_file, waiting_world,
};
use vision::ledger::notices::NewNotice;

/// A command of `[discuss]` that does nothing. The test home keeps the PATH of the machine, so a
/// guard that breaks must not start a real session of Claude Code.
fn quiet_command(world: &World) {
    world.edit_config(|doc| doc["discuss"]["command"] = toml_edit::value("true"));
}

/// The source of Vision: the session to unblock runs there.
fn source() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn unblock_writes_one_brief_and_opens_the_session_in_the_source_of_vision() {
    let world = waiting_world();
    let step = world.step();
    let flags = world.flags();
    let (state, out) = herdr_and_command(&world);
    // The file of Claude Code of the person, with a login and a folder that it trusts.
    let claude_file = world.user_home.join(".claude.json");
    std::fs::write(
        &claude_file,
        json!({"oauthAccount": {"accountUuid": "a"}, "projects": {"/work": {"hasTrustDialogAccepted": true}}})
            .to_string(),
    )
    .unwrap();
    let run = world.run_with(&["unblock", "--herdr"], &[("SHELL", "/bin/sh")]);
    run.expect_code(0);
    // Claude Code trusts the home of Vision now, so it does not ask "Yes, add it" in the tab.
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_file).unwrap()).unwrap();
    assert_eq!(
        saved["projects"][world.vision.to_str().unwrap()]["hasTrustDialogAccepted"],
        true,
        "{saved}"
    );
    assert_eq!(saved["projects"]["/work"]["hasTrustDialogAccepted"], true);
    assert_eq!(saved["oauthAccount"]["accountUuid"], "a");
    let said = "Your session to unblock the tickets opens in the tab `vision unblock` of the Herdr space vision. Its brief is ";
    assert!(run.stdout.starts_with(said), "{run:?}");
    let brief = PathBuf::from(run.stdout[said.len()..].trim_end().trim_end_matches('.'));
    assert_eq!(
        brief.parent().unwrap(),
        world.vision.join("unblock"),
        "{run:?}"
    );

    // One terminal in the space of the turns, in the source of Vision, with the shell of the
    // person: the command, then the shell again.
    let all = runs(&state);
    assert_eq!(all.len(), 1, "{all:?}");
    let call = &all[0];
    let tab = call
        .iter()
        .find_map(|a| a.strip_prefix("herdr.tab="))
        .unwrap()
        .to_string();
    assert!(tab.starts_with("vision-vision-unblock-"), "{call:?}");
    assert!(call.contains(&"herdr.space=vision".to_string()), "{call:?}");
    assert!(call.contains(&"--no-parent".to_string()), "{call:?}");
    assert_eq!(option(call, "--cwd"), source().to_str(), "{call:?}");
    let argv = &call[call.iter().position(|a| a == "--").unwrap() + 1..];
    assert_eq!(argv[..2], ["/bin/sh", "-lic"], "{call:?}");
    assert!(argv[2].ends_with("; exec '/bin/sh' -l"), "{call:?}");
    assert!(
        app_do(&state, "tab.rename").contains(&json!({"id": tab, "name": "vision unblock"})),
        "{:?}",
        calls(&state)
    );
    assert_eq!(app_do(&state, "tab.select"), [json!({"id": tab})]);

    // The command got the home of Vision as one more folder, then `--` and the first message.
    let args = wait_for_file(&out.join("args"));
    let lines: Vec<&str> = args.lines().collect();
    assert_eq!(
        lines[..3],
        ["--add-dir", world.vision.to_str().unwrap(), "--"],
        "{args}"
    );
    assert_eq!(
        lines[3],
        format!(
            "One ticket of Vision waits for me. Read the brief from Vision first: {}. Then give me a short plan: each cause, the tickets that it stops, and what you will do. Then unblock the tickets, and change Vision so that the same cause does not stop a ticket again. Ask me each decision that is mine, with your recommendation.",
            brief.display()
        ),
        "{args}"
    );
    let pwd = wait_for_file(&out.join("pwd"));
    assert_eq!(
        std::fs::canonicalize(pwd.trim()).unwrap(),
        std::fs::canonicalize(source()).unwrap()
    );

    // The brief: the method, each ticket with what stops it, how to change Vision, and the
    // rules of the session.
    let text = std::fs::read_to_string(&brief).unwrap();
    for part in [
        "# Unblock the tickets: a brief from Vision",
        "One ticket of Vision waits for the person or for a fix.",
        "## How to work",
        "## DEMO-12: ",
        "- Step: plan-ready",
        &format!(
            "- Clone: {}. Read it, but change nothing there",
            world.clone().display()
        ),
        "### The plan waits for an approval at the step plan-ready",
        "`vision approve-plan DEMO-12 ",
        "The last events of DEMO-12, newest last:",
        "The last turns of DEMO-12, newest last:",
        "builder at the step plan",
        &format!(
            "- The source of Vision is {}, a git repository",
            source().display()
        ),
        "## Where things are",
        &format!(
            "- The log of Vision: {}.",
            world.vision.join("log/vision.log").display()
        ),
        "## Rules for this session",
    ] {
        assert!(text.contains(part), "the brief lacks {part:?}:\n{text}");
    }

    // The tickets stay as they are.
    assert_eq!(world.step(), step);
    assert_eq!(world.flags(), flags);
}

#[test]
fn unblock_with_herdr_fails_while_herdr_is_off_and_says_what_to_do() {
    let world = waiting_world();
    quiet_command(&world);
    let run = world.run(&["unblock", "--herdr"]);
    run.expect_code(1);
    assert!(
        run.stderr.contains(
            "error: Your session to unblock the tickets opens only in a tab of Herdr.app, and Herdr is off in config.toml."
        ) && run.stderr.contains("run `vision unblock` in a terminal"),
        "{run:?}"
    );
    assert!(
        !world.vision.join("unblock").exists(),
        "no brief without a session"
    );
}

#[test]
fn unblock_with_nothing_that_waits_opens_no_session() {
    let world = World::new();
    quiet_command(&world);
    let run = world.run(&["unblock"]);
    run.expect_code(1);
    assert!(
        run.stderr.contains(
            "error: no ticket waits for you now, so the session to unblock the tickets did not open. Run `vision needs` to see what waits"
        ),
        "{run:?}"
    );
    assert!(!world.vision.join("unblock").exists(), "no brief");
}

#[test]
fn unblock_with_only_a_notice_opens_no_session() {
    // A ticket in progress that waits for nothing, and a notice about it: the notice waits for
    // the person, but it stops no ticket.
    let world = World::new();
    simple_scenarios(&world);
    world.run(&["take", KEY]).expect_code(0);
    world
        .ledger()
        .add_notice(&NewNotice {
            ticket: KEY,
            step: "qa",
            turn: "20261203T100000Z-DEMO-12-qa-1",
            gate: "qa",
            doc: "qa.md",
            issues: &[],
            note: None,
            created: "2026-12-03T10:00:00Z",
        })
        .unwrap()
        .unwrap();
    let needs = world.run(&["needs"]);
    assert!(needs.stdout.contains("notice"), "{needs:?}");
    let (state, _) = herdr_and_command(&world);
    let run = world.run_with(&["unblock", "--herdr"], &[("SHELL", "/bin/sh")]);
    run.expect_code(1);
    assert!(
        run.stderr.contains("error: no ticket waits for you now"),
        "{run:?}"
    );
    assert!(runs(&state).is_empty(), "{:?}", calls(&state));
    assert!(!world.vision.join("unblock").exists(), "no brief");
}
