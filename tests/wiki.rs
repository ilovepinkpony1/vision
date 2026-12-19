//! The wiki of the agents (section 17) with the fake `claude`: a run of the Librarian files
//! journal entries and an inbox note, and Vision tests its changes and commits them. A run that
//! loses a page or writes a token is refused, and a run merges over a hand edit of the person.
//! Each Librarian turn plays `claude/fake-scenarios/librarian-file.json` of the temporary home.

mod turn_support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{json, Value};
use turn_support::{wait_for, TestHome};
use vision::ledger::turns::{NewTurn, TurnEnd};
use vision::ledger::TicketRow;
use vision::paths::{TicketKey, TurnId};
use vision::turn::TurnState;
use vision::util::time;

const NOTE: &str = "20261201T100000Z-decide-csv-export.md";

/// Runs git in a folder and gives its output.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string()
}

fn wiki(home: &TestHome) -> PathBuf {
    home.vision.join("wiki")
}

/// A personal access token in its common form, built so that no token sits in the source.
fn fake_token() -> String {
    format!("{}{}", "ghp_", "Z".repeat(36))
}

/// One ended turn of DEMO-12 whose result learned something. Gives the turn id.
fn add_turn(home: &TestHome, step: &str, minutes_ago: i64) -> String {
    let ledger = home.ledger();
    if ledger.ticket("DEMO-12").unwrap().is_none() {
        ledger
            .put_ticket(&TicketRow {
                key: "DEMO-12".into(),
                title: Some("Export the report".into()),
                ..TicketRow::default()
            })
            .unwrap();
    }
    let key = TicketKey::parse("DEMO-12").unwrap();
    let started = time::now() - ::time::Duration::minutes(minutes_ago);
    let id = TurnId::new(started, &key, step, 1).unwrap().to_string();
    ledger
        .insert_turn(&NewTurn {
            id: &id,
            ticket: "DEMO-12",
            agent: "builder",
            step,
            kind: "worker",
            session: &format!("session-{id}"),
            resumes: None,
            model: "claude-opus-5-5",
            effort: "xhigh",
            started: &time::rfc3339(started),
            role_hash: "role",
        })
        .unwrap();
    ledger
        .end_turn(
            &id,
            &TurnEnd {
                status: "done".into(),
                reason: "result".into(),
                ended: time::rfc3339(started + ::time::Duration::minutes(1)),
                cost_usd: Some(0.5),
                ..TurnEnd::default()
            },
        )
        .unwrap();
    let turn = home.ctx().paths.turn(&key, &TurnId::parse(&id).unwrap());
    std::fs::create_dir_all(&turn.dir).unwrap();
    std::fs::write(
        &turn.result,
        json!({"kind": "result", "summary": format!("The {step} turn."),
               "learned": format!("- The {step} step runs `make test` before each commit.")})
        .to_string(),
    )
    .unwrap();
    id
}

/// Writes the journal entries of the turns, and gives the ids of the entries that wait.
fn write_entries(home: &TestHome) -> Vec<String> {
    home.run(&["journal", "rebuild"]).expect_code(0);
    let ledger = home.ledger();
    let rows = ledger.journal_rows_to_file().unwrap();
    rows.into_iter().map(|r| r.turn).collect()
}

fn waits(home: &TestHome, turn: &str) -> bool {
    home.ledger()
        .journal_row(turn)
        .unwrap()
        .unwrap()
        .waits_for_wiki()
}

fn add_note(home: &TestHome) -> PathBuf {
    let inbox = home.vision.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let path = inbox.join(NOTE);
    std::fs::write(
        &path,
        "---\nsource: decide\nrepo: demo\ndate: 2026-12-01\n---\n## Question\nCSV or XLSX for the export?\n## Decision\nCSV.\n## Why\nThe finance team imports CSV.\n",
    )
    .unwrap();
    path
}

/// A shell command that writes each file, from the working folder of the session.
fn write_files(files: &[(&str, &str)]) -> String {
    files
        .iter()
        .map(|(path, text)| {
            let dir = Path::new(path)
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            format!(
                "mkdir -p './{dir}' && printf '%s' '{}' > './{path}'",
                text.replace('\'', "'\\''")
            )
        })
        .collect::<Vec<_>>()
        .join(" && ")
}

/// The scenario of each Librarian turn: it runs `command` in its working folder, the export
/// of the wiki, and ends with `output`.
fn librarian_scenario(home: &TestHome, command: &str, output: Value) {
    let dir = home.vision.join("claude/fake-scenarios");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("librarian-file.json"),
        json!({"turns": [[
            {"do": "init"},
            {"do": "run", "command": command},
            {"do": "result", "cost": 0.3, "structured_output": output},
            {"do": "exit", "code": 0}
        ]]})
        .to_string(),
    )
    .unwrap();
}

fn page(name: &str, description: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n{body}")
}

fn index(slugs: &[&str]) -> String {
    let lines: Vec<String> = slugs.iter().map(|s| format!("- [[{s}]]")).collect();
    format!(
        "---\nname: _index\ndescription: The catalog of the wiki.\n---\n# Index\n\n## Where to start\n\n{}\n",
        lines.join("\n")
    )
}

/// Starts one run by hand and waits for its turn to end. Gives the turn id.
fn file_and_wait(home: &TestHome) -> String {
    let out = home.run(&["wiki", "file"]);
    out.expect_code(0);
    assert!(
        out.stdout.starts_with("Started the Librarian turn "),
        "{out:?}"
    );
    let turn = home
        .ledger()
        .turns_of_ticket("librarian")
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .max()
        .unwrap();
    let status = home
        .ctx()
        .paths
        .turn(
            &TicketKey::parse("librarian").unwrap(),
            &TurnId::parse(&turn).unwrap(),
        )
        .dir
        .join("turn.json");
    wait_for(Duration::from_secs(30), "the Librarian turn to end", || {
        TurnState::read(&status)
            .ok()
            .flatten()
            .filter(TurnState::is_ended)
    });
    turn
}

fn tick(home: &TestHome) {
    home.run(&["tick"]).expect_code(0);
}

fn event_detail(home: &TestHome, kind: &str) -> Option<Value> {
    home.ledger()
        .latest_event(kind)
        .unwrap()
        .and_then(|row| row.detail)
        .and_then(|d| serde_json::from_str(&d).ok())
}

#[test]
fn a_run_files_the_entries_and_a_note_and_vision_commits_its_pages() {
    let home = TestHome::new();
    assert!(wiki(&home).join(".git").is_dir(), "init makes the wiki");
    let plan = add_turn(&home, "plan", 50);
    let build = add_turn(&home, "build", 40);
    let review = add_turn(&home, "review", 30);
    let waiting = write_entries(&home);
    assert_eq!(waiting, [plan.clone(), build.clone(), review.clone()]);
    let note = add_note(&home);

    let tool = page(
        "make-test",
        "How to run the tests. Read it before you run a test.",
        &format!("- `make test` runs before each commit. [source: {build} | as-of: 2026-12-01]\n"),
    );
    let ticket = page(
        "DEMO-12",
        "The export of the report. Read it before you work on DEMO-12.",
        &format!("- The plan, the build, and the review passed. [source: {review} | as-of: 2026-12-01]\n"),
    );
    let decision = page(
        "csv-export",
        "The format of an export. Read it before you add an export.",
        &format!("## Decision\n- CSV, by the person. [source: {NOTE} | as-of: 2026-12-01]\n"),
    );
    let index = index(&["make-test", "DEMO-12", "csv-export"]);
    // Claude Code makes a hidden `.claude` folder in the working folder of a session.
    librarian_scenario(
        &home,
        &format!(
            "mkdir -p .claude/.cc-writes && touch .claude/.cc-writes/x.json && {}",
            write_files(&[
                ("tools/make-test.md", &tool),
                ("tickets/DEMO-12.md", &ticket),
                ("decisions/csv-export.md", &decision),
                ("_index.md", &index),
            ])
        ),
        json!({"summary": "Filed two entries and one note.", "filed": [plan, build, NOTE],
               "skipped": [{"id": review, "why": "the turn is not over"}], "moved": []}),
    );
    let turn = file_and_wait(&home);

    // The facts of the turn name its inputs, and the view holds their copies.
    let paths = home.ctx().paths;
    let facts_path = paths
        .turn(
            &TicketKey::parse("librarian").unwrap(),
            &TurnId::parse(&turn).unwrap(),
        )
        .facts;
    let facts: Value = serde_json::from_str(&std::fs::read_to_string(facts_path).unwrap()).unwrap();
    assert_eq!(facts["entries"].as_array().unwrap().len(), 3, "{facts}");
    assert_eq!(
        facts["notes"],
        json!([format!(".vision/turns/{turn}/notes/{NOTE}")]),
        "{facts}"
    );
    assert_eq!(facts["problems"], json!([]), "{facts}");

    tick(&home);
    let applied = event_detail(&home, "librarian-applied").expect("the run is applied");
    assert_eq!(applied["turn"], json!(turn), "{applied}");
    let dir = wiki(&home);
    assert_eq!(
        std::fs::read_to_string(dir.join("tools/make-test.md")).unwrap(),
        tool
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("tickets/DEMO-12.md")).unwrap(),
        ticket
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("_index.md")).unwrap(),
        index
    );
    let log = std::fs::read_to_string(dir.join("log.md")).unwrap();
    assert!(
        log.contains(&format!(
            "{turn}: filed 3 of 4 input(s). Filed two entries and one note."
        )),
        "{log}"
    );
    assert_eq!(
        git(&dir, &["log", "-1", "--format=%an <%ae>"]),
        "librarian <librarian@localhost>"
    );
    assert_eq!(
        git(&dir, &["status", "--porcelain"]),
        "",
        "the wiki is clean"
    );
    assert!(
        !dir.join(".claude").exists(),
        "no hidden folder of the session"
    );

    // The filed entries and the note are done. The skipped entry waits for the next run.
    assert!(!waits(&home, &plan));
    assert!(!waits(&home, &build));
    assert!(waits(&home, &review));
    assert!(!note.exists());
    assert!(home.vision.join("inbox/filed").join(NOTE).is_file());
    let run_dir = applied["turn"].as_str().unwrap();
    assert!(!home
        .vision
        .join("tickets/librarian/file")
        .read_dir()
        .unwrap()
        .any(|e| e.unwrap().file_name().to_string_lossy().contains(run_dir)));

    let search = home.run(&["wiki", "search", "make test"]);
    search.expect_code(0);
    assert!(
        search
            .stdout
            .starts_with("tools/make-test.md  How to run the tests."),
        "{search:?}"
    );
    home.run(&["wiki", "lint"]).expect_code(0);
    let doctor = home.run(&["doctor"]);
    let line = doctor
        .stdout
        .lines()
        .find(|l| l.split_whitespace().nth(1) == Some("wiki"))
        .unwrap()
        .to_string();
    assert!(
        line.starts_with("ok ") && line.contains("3 page(s); 1 journal entr(y/ies) and note(s) wait for the Librarian; the last run at "),
        "{line}"
    );

    // The next run skips the same entry again, so it counts as filed now.
    librarian_scenario(
        &home,
        "true",
        json!({"summary": "Nothing new.", "filed": [],
               "skipped": [{"id": review, "why": "the turn is not over"}], "moved": []}),
    );
    file_and_wait(&home);
    tick(&home);
    assert!(!waits(&home, &review));
    assert_eq!(
        home.run(&["wiki", "file"]).stdout,
        "Nothing waits for the Librarian.\n"
    );
}

#[test]
fn a_run_that_loses_a_page_or_writes_a_token_is_refused_and_the_next_run_gets_why() {
    let home = TestHome::new();
    let dir = wiki(&home);
    // A page of the person, committed by hand.
    std::fs::create_dir_all(dir.join("tools")).unwrap();
    std::fs::write(
        dir.join("tools/make-test.md"),
        page(
            "make-test",
            "How to run the tests.",
            "- `make test` runs the suite.\n",
        ),
    )
    .unwrap();
    std::fs::write(dir.join("_index.md"), index(&["make-test"])).unwrap();
    git(&dir, &["add", "--all"]);
    git(
        &dir,
        &[
            "-c",
            "user.name=user",
            "-c",
            "user.email=user@localhost",
            "commit",
            "-q",
            "-m",
            "A page",
        ],
    );
    let head = git(&dir, &["rev-parse", "HEAD"]);
    let build = add_turn(&home, "build", 40);
    write_entries(&home);

    let leak = page(
        "github",
        "The token of GitHub.",
        &format!("- The token is {}.\n", fake_token()),
    );
    librarian_scenario(
        &home,
        &format!(
            "rm tools/make-test.md && {}",
            write_files(&[
                ("tools/github.md", &leak),
                ("_index.md", &index(&["github"]))
            ])
        ),
        json!({"summary": "Moved a page.", "filed": [build], "skipped": [], "moved": []}),
    );
    let first = file_and_wait(&home);
    tick(&home);
    let failed = event_detail(&home, "librarian-failed").expect("the run is refused");
    let problems = failed["problems"].to_string();
    assert!(
        problems.contains(
            "tools/make-test.md is gone, but the result names no page that took its lines"
        ),
        "{problems}"
    );
    assert!(
        problems.contains("tools/github.md:5: a line looks like"),
        "{problems}"
    );
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), head, "nothing changed");
    assert!(dir.join("tools/make-test.md").is_file());
    assert!(!dir.join("tools/github.md").exists());
    assert!(waits(&home, &build));

    // The next run gets the problems of the failed run in its facts.
    librarian_scenario(
        &home,
        "true",
        json!({"summary": "Nothing to change.", "filed": [build], "skipped": [], "moved": []}),
    );
    let second = file_and_wait(&home);
    assert_ne!(first, second);
    let facts_path = home
        .ctx()
        .paths
        .turn(
            &TicketKey::parse("librarian").unwrap(),
            &TurnId::parse(&second).unwrap(),
        )
        .facts;
    let facts: Value = serde_json::from_str(&std::fs::read_to_string(facts_path).unwrap()).unwrap();
    assert!(
        facts["problems"]
            .to_string()
            .contains("tools/make-test.md is gone"),
        "{facts}"
    );
    tick(&home);
    assert!(!waits(&home, &build));
}

#[test]
fn three_failed_runs_give_one_notice_and_stop_the_tick_until_the_person_starts_a_run() {
    let home = TestHome::new();
    let build = add_turn(&home, "build", 40);
    write_entries(&home);
    librarian_scenario(
        &home,
        &write_files(&[("_schema.md", "changed\n")]),
        json!({"summary": "Changed the schema.", "filed": [build], "skipped": [], "moved": []}),
    );
    for _ in 0..3 {
        file_and_wait(&home);
        tick(&home);
    }
    let needs = home.run(&["needs"]);
    assert!(
        needs
            .stdout
            .contains("The last 3 runs of the Librarian failed"),
        "{needs:?}"
    );
    // The entry waits for a day now, so a run is due, but the tick starts none.
    home.ledger()
        .conn()
        .execute(
            "UPDATE journal SET written = ?2 WHERE turn = ?1",
            [build.as_str(), "2026-01-01T00:00:00Z"],
        )
        .unwrap();
    let before = home.ledger().turns_of_ticket("librarian").unwrap().len();
    tick(&home);
    assert_eq!(
        home.ledger().turns_of_ticket("librarian").unwrap().len(),
        before
    );
    let doctor = home.run(&["doctor"]);
    assert!(
        doctor
            .stdout
            .contains("The last 3 runs failed, so the tick starts no run"),
        "{doctor:?}"
    );
    // The person starts a run by hand, and it files the entry.
    librarian_scenario(
        &home,
        "true",
        json!({"summary": "Nothing to change.", "filed": [build], "skipped": [], "moved": []}),
    );
    file_and_wait(&home);
    tick(&home);
    assert!(!waits(&home, &build));
}

#[test]
fn a_run_merges_over_a_hand_edit_of_the_person() {
    let home = TestHome::new();
    let dir = wiki(&home);
    let build = add_turn(&home, "build", 40);
    write_entries(&home);
    let tool = page(
        "make-test",
        "How to run the tests.",
        &format!("- `make test` runs before each commit. [source: {build} | as-of: 2026-12-01]\n"),
    );
    librarian_scenario(
        &home,
        &write_files(&[
            ("tools/make-test.md", &tool),
            ("_index.md", &index(&["make-test"])),
        ]),
        json!({"summary": "Filed one entry.", "filed": [build], "skipped": [], "moved": []}),
    );
    file_and_wait(&home);

    // While the run waits, the person edits SKILL.md by hand and commits nothing.
    let skill = dir.join("SKILL.md");
    let mut text = std::fs::read_to_string(&skill).unwrap();
    text.push_str("6. Ask the person when two pages disagree.\n");
    std::fs::write(&skill, &text).unwrap();

    tick(&home);
    assert!(event_detail(&home, "librarian-applied").is_some());
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), text);
    assert_eq!(
        std::fs::read_to_string(dir.join("tools/make-test.md")).unwrap(),
        tool
    );
    let subjects = git(&dir, &["log", "--format=%s"]);
    assert!(
        subjects.starts_with("librarian: merge with the edits of the wiki\n"),
        "{subjects}"
    );
    assert!(subjects.contains("The edits of the person"), "{subjects}");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    assert!(!waits(&home, &build));
}

#[test]
fn a_log_over_100_kb_refuses_no_run_and_the_run_drops_its_oldest_lines() {
    let home = TestHome::new();
    let dir = wiki(&home);
    // The log of a busy wiki: more than 100 KB of run lines that Vision wrote.
    let head = std::fs::read_to_string(dir.join("log.md")).unwrap();
    let old: String = (0..120)
        .map(|n| {
            format!(
                "- [2026-12-01T00:00:00Z] run-{n:03}: filed 1 of 1 input(s). {}\n",
                "A fact of the run. ".repeat(45)
            )
        })
        .collect();
    std::fs::write(dir.join("log.md"), format!("{head}{old}")).unwrap();
    git(&dir, &["add", "--all"]);
    git(
        &dir,
        &[
            "-c",
            "user.name=vision",
            "-c",
            "user.email=vision@localhost",
            "commit",
            "-q",
            "-m",
            "A long log",
        ],
    );
    let lint = home.run(&["wiki", "lint"]);
    lint.expect_code(1);
    assert!(lint.stdout.contains("log.md is over 100 KB"), "{lint:?}");

    let build = add_turn(&home, "build", 40);
    write_entries(&home);
    librarian_scenario(
        &home,
        "true",
        json!({"summary": "Nothing to change.", "filed": [build], "skipped": [], "moved": []}),
    );
    let turn = file_and_wait(&home);
    tick(&home);
    assert_eq!(
        event_detail(&home, "librarian-failed"),
        None,
        "no agent edits log.md, so its size refuses no run"
    );
    let applied = event_detail(&home, "librarian-applied").expect("the run is applied");
    assert_eq!(applied["turn"], json!(turn), "{applied}");
    assert!(!waits(&home, &build));

    // Vision dropped the oldest lines. The head and the newest lines stay.
    let log = std::fs::read_to_string(dir.join("log.md")).unwrap();
    assert!(log.len() <= 50 * 1024, "log.md has {} bytes", log.len());
    assert!(log.starts_with(&head), "{log}");
    assert!(!log.contains("run-000:"), "{log}");
    assert!(log.contains("run-119:"), "{log}");
    assert!(
        log.ends_with(&format!(
            "{turn}: filed 1 of 1 input(s). Nothing to change.\n"
        )),
        "{log}"
    );
    home.run(&["wiki", "lint"]).expect_code(0);
    // The git history of the wiki keeps the dropped lines.
    assert!(git(&dir, &["show", "HEAD~1:log.md"]).contains("run-000:"));
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
}

#[test]
fn with_auto_off_the_tick_starts_no_run_but_applies_the_run_of_the_person() {
    let home = TestHome::new();
    home.edit_config(|doc| doc["librarian"]["auto"] = toml_edit::value(false));
    let build = add_turn(&home, "build", 40);
    write_entries(&home);
    // The entry waits for a day, so a run is due.
    home.ledger()
        .conn()
        .execute(
            "UPDATE journal SET written = ?2 WHERE turn = ?1",
            [build.as_str(), "2026-01-01T00:00:00Z"],
        )
        .unwrap();
    tick(&home);
    assert!(home
        .ledger()
        .turns_of_ticket("librarian")
        .unwrap()
        .is_empty());
    let doctor = home.run(&["doctor"]);
    assert!(
        doctor
            .stdout
            .contains("librarian.auto is false, so only `vision wiki file` starts a run"),
        "{doctor:?}"
    );
    librarian_scenario(
        &home,
        "true",
        json!({"summary": "Nothing to change.", "filed": [build], "skipped": [], "moved": []}),
    );
    file_and_wait(&home);
    tick(&home);
    assert!(
        !waits(&home, &build),
        "the tick applies the run of the person"
    );
}
