//! Helpers for the tests of the own sessions of the person, `vision discuss` and
//! `vision unblock`: `tests/bin/fake-herdr` plays `herdr-app` and `hc`, and a small script plays
//! the command of `[discuss]`. It writes its arguments and its folder.

// Each test file uses a different part of these helpers.
#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::pipeline_support::{simple_scenarios, World, KEY};

pub fn fake_herdr() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/bin/fake-herdr")
}

/// The calls of the fake Herdr, each with the name of its CLI first.
pub fn calls(state: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(state.join("calls.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// The arguments of each call `hc run`, after `run`.
pub fn runs(state: &Path) -> Vec<Vec<String>> {
    calls(state)
        .into_iter()
        .filter(|c| c.len() >= 2 && c[0] == "hc" && c[1] == "run")
        .map(|c| c[2..].to_vec())
        .collect()
}

/// The JSON objects of the calls `herdr-app do <command>`.
pub fn app_do(state: &Path, command: &str) -> Vec<Value> {
    calls(state)
        .into_iter()
        .filter(|c| c.len() == 4 && c[0] == "herdr-app" && c[1] == "do" && c[2] == command)
        .map(|c| serde_json::from_str(&c[3]).unwrap())
        .collect()
}

/// The value of the option `name` of a call.
pub fn option<'a>(call: &'a [String], name: &str) -> Option<&'a str> {
    let at = call.iter().position(|a| a == name)?;
    call.get(at + 1).map(String::as_str)
}

/// The fake Herdr as `[herdr]`, and a script as the command of `[discuss]`. Gives the folder
/// of the state of the fake and the folder where the script writes.
pub fn herdr_and_command(world: &World) -> (PathBuf, PathBuf) {
    let root = world.vision.parent().unwrap();
    let state = root.join("herdr");
    let out = root.join("discuss-out");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    for name in ["herdr-app", "hc"] {
        std::os::unix::fs::symlink(fake_herdr(), state.join(name)).unwrap();
    }
    let script = root.join("discuss-command");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{out}/args.tmp' && mv '{out}/args.tmp' '{out}/args'\npwd > '{out}/pwd'\n",
            out = out.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (hc, app, command) = (
        state.join("hc").display().to_string(),
        state.join("herdr-app").display().to_string(),
        script.display().to_string(),
    );
    world.edit_config(|doc| {
        doc["herdr"]["enabled"] = toml_edit::value(true);
        doc["herdr"]["bin"] = toml_edit::value(hc);
        doc["herdr"]["app"] = toml_edit::value(app);
        doc["discuss"]["command"] = toml_edit::value(command);
    });
    (state, out)
}

/// A ticket that waits for the approval of its plan: a thing that waits for the person.
pub fn waiting_world() -> World {
    let world = World::new();
    simple_scenarios(&world);
    world.run(&["take", KEY]).expect_code(0);
    world.tick_to("plan-ready");
    world
}

pub fn wait_for_file(path: &Path) -> String {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text;
        }
        assert!(
            Instant::now() < until,
            "{} did not appear in 20 seconds",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
