//! The journal of the turns (section 16): the entry of a turn, the mark that it waits for the
//! Librarian (section 17), the search, and the commands.

mod common;

use common::{Home, Run};
use serde_json::{json, Value};
use vision::ledger::questions::NewQuestion;
use vision::ledger::turns::{NewTurn, TurnEnd};
use vision::ledger::{Event, Ledger, TicketRow};
use vision::paths::{TicketKey, TurnId};
use vision::util::time;

const SECRET_VALUE: &str = "journal-fake-secret-5f6e7d8c";
const SECRET_ENV: (&str, &str) = ("DEMO_TOKEN_SOURCE", SECRET_VALUE);

fn edit_config(home: &Home, change: impl FnOnce(&mut toml_edit::DocumentMut)) {
    let path = home.path("config.toml");
    let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(&path).unwrap().parse().unwrap();
    change(&mut doc);
    std::fs::write(&path, doc.to_string()).unwrap();
}

/// A home with one secret, whose value comes from [`SECRET_ENV`].
fn home_with_secret() -> Home {
    let home = Home::init();
    edit_config(&home, |doc| {
        let mut secret = toml_edit::InlineTable::new();
        secret.insert("env", SECRET_ENV.0.into());
        doc["secrets"]["DEMO_TOKEN"] = toml_edit::value(secret);
    });
    home
}

fn run(home: &Home, args: &[&str]) -> Run {
    home.run_with(args, &[SECRET_ENV])
}

fn ledger(home: &Home) -> Ledger {
    Ledger::open(&home.path("ledger.sqlite")).unwrap()
}

/// The stream of a turn: a test that fails, a commit, and the same test that passes.
fn stream_with_a_fix() -> String {
    let call = |id: &str, command: &str| {
        json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}}]}})
        .to_string()
    };
    let answer = |id: &str, content: &str, is_error: bool| {
        json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error}]}})
        .to_string()
    };
    [
        json!({"type": "system", "subtype": "init", "session_id": "s", "tools": [], "mcp_servers": []}).to_string(),
        json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "e1", "name": "Edit", "input": {"file_path": "/clone/calc.py"}}]}})
        .to_string(),
        call("b1", "python3 -m unittest test_calc"),
        answer(
            "b1",
            &format!("Exit code 1\nE\nERROR: test_subtract (test_calc.SubtractTest)\nNameError: name 'subtract' is not defined\ntoken {SECRET_VALUE}"),
            true,
        ),
        call("b2", "git add calc.py && git commit -m 'Add subtract'"),
        answer("b2", "[vision/DEMO-12 9f3e21c] Add subtract\n 1 file changed", false),
        call("b3", "python3 -m unittest test_calc"),
        answer("b3", "OK", false),
    ]
    .join("\n")
}

/// Adds a ticket row when it is missing, and one ended turn with its folder, its result, and
/// its stream. Gives the turn id.
#[allow(clippy::too_many_arguments)]
fn add_turn(
    home: &Home,
    key: &str,
    step: &str,
    n: u32,
    started: &str,
    ended: Option<&str>,
    result: Value,
    stream: &str,
) -> String {
    let ledger = ledger(home);
    let ticket = TicketKey::parse(key).unwrap();
    // A ticket with no step: the pipeline leaves it alone.
    if !ticket.is_reserved() && ledger.ticket(key).unwrap().is_none() {
        ledger
            .put_ticket(&TicketRow {
                key: key.into(),
                title: Some("Export the report".into()),
                ..TicketRow::default()
            })
            .unwrap();
    }
    let id = TurnId::new(time::parse_rfc3339(started).unwrap(), &ticket, step, n)
        .unwrap()
        .to_string();
    ledger
        .insert_turn(&NewTurn {
            id: &id,
            ticket: key,
            agent: "builder",
            step,
            kind: "worker",
            session: &format!("session-{id}"),
            resumes: None,
            model: "claude-opus-5-5",
            effort: "xhigh",
            started,
            role_hash: "role",
        })
        .unwrap();
    if let Some(ended) = ended {
        ledger
            .end_turn(
                &id,
                &TurnEnd {
                    status: "done".into(),
                    reason: "result".into(),
                    ended: ended.into(),
                    cost_usd: Some(0.5),
                    ..TurnEnd::default()
                },
            )
            .unwrap();
    }
    let turn = home.paths().turn(&ticket, &TurnId::parse(&id).unwrap());
    std::fs::create_dir_all(&turn.dir).unwrap();
    std::fs::write(&turn.result, result.to_string()).unwrap();
    std::fs::write(&turn.stream, stream).unwrap();
    id
}

fn minutes_ago(minutes: i64) -> String {
    time::rfc3339(time::now() - ::time::Duration::minutes(minutes))
}

fn result_with_notes() -> Value {
    json!({"kind": "result", "summary": format!("Added subtract to calc.py. The secret {SECRET_VALUE} stays out."),
    "notes": [
        {"kind": "problem", "text": "test_subtract failed with a NameError.", "files": ["test_calc.py"]},
        {"kind": "fix", "text": "Define subtract in calc.py.", "files": ["calc.py"], "commit": "9f3e21c"},
        {"kind": "command", "text": "python3 -m unittest test_calc runs one test file."}
    ]})
}

/// A result in the form of now: what the turn learned as Markdown, and its decisions.
fn result_with_learned() -> Value {
    json!({"kind": "result", "summary": "Added subtract to calc.py.",
    "learned": "- `test_subtract` failed with a NameError, because calc.py had no subtract. Defining it fixed the test (commit 9f3e21c).\n- `python3 -m unittest test_calc` runs one test file.",
    "decisions": [
        {"question": "Where does the test of a new function go?", "choice": "test_calc.py, next to the other tests",
         "why": "Each test of calc.py lives there.", "applies_when": "A ticket adds a function to calc.py."}
    ]})
}

fn entry_text(home: &Home, key: &str, id: &str) -> String {
    home.read(&format!("journal/{key}/{id}.md"))
}

#[test]
fn rebuild_writes_one_entry_for_each_turn_of_a_ticket_and_masks_each_secret() {
    let home = home_with_secret();
    let build = add_turn(
        &home,
        "DEMO-12",
        "build",
        1,
        &minutes_ago(30),
        Some(&minutes_ago(20)),
        result_with_notes(),
        &stream_with_a_fix(),
    );
    // A card of the turn with the answer of the person.
    let mut l = ledger(&home);
    let ids = l
        .add_questions(
            &[NewQuestion {
                ticket: "DEMO-12",
                turn: &build,
                card: &json!({"text": "CSV or XLSX?", "options": [{"label": "CSV"}, {"label": "XLSX"}]}).to_string(),
                created: &minutes_ago(19),
            }],
            &Event::now("tick", "intake").ticket("DEMO-12"),
        )
        .unwrap();
    l.conn()
        .execute(
            "UPDATE questions SET state = 'answered', decision = 'D-0001', answer = ?2 WHERE id = ?1",
            rusqlite::params![
                ids[0],
                json!({"choice": 0, "text": "CSV", "by": "user", "why": "Finance imports CSV.", "when": ""}).to_string()
            ],
        )
        .unwrap();
    let plan = add_turn(
        &home,
        "DEMO-12",
        "plan",
        1,
        &minutes_ago(60),
        Some(&minutes_ago(50)),
        json!({"kind": "result", "summary": "Planned the export."}),
        "",
    );
    let curator = add_turn(
        &home,
        "curator",
        "curate",
        1,
        &minutes_ago(40),
        Some(&minutes_ago(39)),
        json!({"changes": []}),
        "",
    );
    let running = add_turn(
        &home,
        "DEMO-12",
        "review",
        1,
        &minutes_ago(5),
        None,
        json!(null),
        "",
    );

    let out = run(&home, &["journal", "rebuild"]);
    out.expect_code(0);
    assert!(
        out.stdout.starts_with("2 entr(y/ies) written, 0 unchanged, 2 turn(s) with no entry, 0 failed. The journal holds 2 entr(y/ies)"),
        "{out:?}"
    );
    assert!(!home.path(&format!("journal/curator/{curator}.md")).exists());
    assert!(!home.path(&format!("journal/DEMO-12/{running}.md")).exists());

    let text = entry_text(&home, "DEMO-12", &build);
    assert!(!text.contains(SECRET_VALUE), "the secret is masked: {text}");
    assert!(text.contains("[secret DEMO_TOKEN]"), "{text}");
    assert!(text.starts_with(&format!("---\nid: {build}\nticket: DEMO-12\nstep: build\nagent: builder\nmodel: claude-opus-5-5\n")), "{text}");
    assert!(text.contains("\noutcome: result\n"), "{text}");
    assert!(text.contains("\nfiles: [/clone/calc.py]\n"), "{text}");
    assert!(text.contains("\ncost: 0.5000\n"), "{text}");
    assert!(
        text.contains("\n## Summary\n\nAdded subtract to calc.py."),
        "{text}"
    );
    assert!(text.contains("\n## Notes\n\n- problem: test_subtract failed with a NameError. (files: test_calc.py)\n- fix: Define subtract in calc.py. (files: calc.py; commit: 9f3e21c)\n- command: python3 -m unittest test_calc runs one test file.\n"), "{text}");
    assert!(text.contains("\n## Errors and fixes\n\n- `python3 -m unittest test_calc` failed (exit 1): ERROR: test_subtract (test_calc.SubtractTest) | NameError: name 'subtract' is not defined Passed later, after the commit 9f3e21c.\n"), "{text}");
    assert!(text.contains(&format!("\n## Answers\n\n- {} (D-0001): CSV or XLSX? Answer: CSV (by user). Why: Finance imports CSV.\n", ids[0])), "{text}");
    assert!(
        text.contains("\n## Outcome\n\n- status done, reason result, result result\n"),
        "{text}"
    );
    assert!(!text.contains("## Gate results"), "{text}");

    let plan_text = entry_text(&home, "DEMO-12", &plan);
    assert!(!plan_text.contains("## Notes"), "{plan_text}");
    assert!(!plan_text.contains("## Errors and fixes"), "{plan_text}");

    // A second run writes the same files.
    let again = run(&home, &["journal", "rebuild"]);
    again.expect_code(0);
    assert!(
        again
            .stdout
            .starts_with("0 entr(y/ies) written, 2 unchanged"),
        "{again:?}"
    );
    assert_eq!(entry_text(&home, "DEMO-12", &build), text);

    // Show and the local search.
    let show = run(&home, &["journal", "show", &build]);
    show.expect_code(0);
    assert_eq!(show.stdout, text);
    run(&home, &["journal", "show", "20261116T143000Z-NONE-1-x-1"]).expect_code(1);
    let found = run(
        &home,
        &["journal", "search", "NameError subtract", "--json"],
    );
    found.expect_code(0);
    let found: Value = serde_json::from_str(&found.stdout).unwrap();
    assert_eq!(found["hits"][0]["id"], json!(build));
    assert_eq!(found["hits"].as_array().unwrap().len(), 1, "{found}");
    let plain = run(&home, &["journal", "search", "builder"]);
    plain.expect_code(0);
    assert!(plain.stdout.starts_with("2 entr(y/ies):\n"), "{plain:?}");
    // Both entries hold the word, and the newest comes first.
    let build_at = plain.stdout.find(&build).unwrap();
    let plan_at = plain.stdout.find(&plan).unwrap();
    assert!(build_at < plan_at, "{plain:?}");

    // With no value of the secret, no entry is written: the masking needs it.
    let bare = home.run(&["journal", "rebuild"]);
    assert_eq!(bare.code, 1, "{bare:?}");
    assert!(bare.stderr.contains("DEMO_TOKEN"), "{bare:?}");
}

#[test]
fn the_tick_writes_an_entry_that_waits_for_the_librarian_and_only_a_new_filed_part_waits_again() {
    let home = home_with_secret();
    let id = add_turn(
        &home,
        "DEMO-12",
        "build",
        1,
        &minutes_ago(10),
        Some(&minutes_ago(2)),
        result_with_learned(),
        &stream_with_a_fix(),
    );
    run(&home, &["tick"]).expect_code(0);
    let path = home.path(&format!("journal/DEMO-12/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\n## Learned\n\n- `test_subtract` failed with a NameError, because calc.py had no subtract. Defining it fixed the test (commit 9f3e21c).\n- `python3 -m unittest test_calc` runs one test file.\n"), "{text}");
    assert!(text.contains("\n## Decisions\n\n- Where does the test of a new function go?\n  - Choice: test_calc.py, next to the other tests\n  - Why: Each test of calc.py lives there.\n  - Applies when: A ticket adds a function to calc.py.\n"), "{text}");
    assert!(!text.contains("## Notes"), "{text}");
    let row = ledger(&home).journal_row(&id).unwrap().unwrap();
    assert!(row.waits_for_wiki(), "{row:?}");

    // One fresh entry is not enough for a run of the Librarian.
    let doctor = run(&home, &["doctor", "--json"]);
    let report: Value = serde_json::from_str(&doctor.stdout).unwrap();
    let test = |name: &str| {
        report["tests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["test"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(test("journal")["detail"], "1 entr(y/ies)", "{report}");
    assert_eq!(
        test("wiki")["detail"],
        "0 page(s); 1 journal entr(y/ies) and note(s) wait for the Librarian; no run yet",
        "{report}"
    );

    // The Librarian filed the entry: a tick with no change leaves it filed.
    let hash = row.hash_for_wiki().unwrap().to_string();
    ledger(&home)
        .set_entry_filed(&id, &hash, &time::now_rfc3339())
        .unwrap();
    run(&home, &["tick"]).expect_code(0);
    assert!(!ledger(&home)
        .journal_row(&id)
        .unwrap()
        .unwrap()
        .waits_for_wiki());

    // A fact of the ledger after the turn rewrites the entry. The Librarian files none of the
    // parts that changed, so the entry does not wait for it again.
    ledger(&home).set_end_fact(&id, "held").unwrap();
    run(&home, &["tick"]).expect_code(0);
    let new_text = std::fs::read_to_string(&path).unwrap();
    assert_ne!(new_text, text);
    assert!(new_text.contains("\noutcome: held\n"), "{new_text}");
    assert!(new_text.contains("\n- end facts: held\n"), "{new_text}");
    let row = ledger(&home).journal_row(&id).unwrap().unwrap();
    assert_ne!(row.hash, Some(hash.clone()));
    assert!(!row.waits_for_wiki(), "{row:?}");

    // An answer of the person rewrites a part that the Librarian files, so the entry waits
    // for it again.
    let mut l = ledger(&home);
    let ids = l
        .add_questions(
            &[NewQuestion {
                ticket: "DEMO-12",
                turn: &id,
                card: &json!({"text": "CSV or XLSX?", "options": [{"label": "CSV"}, {"label": "XLSX"}]}).to_string(),
                created: &minutes_ago(1),
            }],
            &Event::now("tick", "intake").ticket("DEMO-12"),
        )
        .unwrap();
    l.conn()
        .execute(
            "UPDATE questions SET state = 'answered', answer = ?2 WHERE id = ?1",
            rusqlite::params![
                ids[0],
                json!({"choice": 0, "text": "CSV", "by": "user", "why": "Finance imports CSV.", "when": ""}).to_string()
            ],
        )
        .unwrap();
    run(&home, &["journal", "rebuild"]).expect_code(0);
    let answered = std::fs::read_to_string(&path).unwrap();
    assert!(answered.contains("\n## Answers\n"), "{answered}");
    assert!(ledger(&home)
        .journal_row(&id)
        .unwrap()
        .unwrap()
        .waits_for_wiki());

    let found = run(&home, &["journal", "search", "9f3e21c", "--json"]);
    found.expect_code(0);
    let found: Value = serde_json::from_str(&found.stdout).unwrap();
    assert_eq!(found["hits"][0]["id"], json!(id), "{found}");
}

#[test]
fn an_entry_that_the_wiki_got_before_migration_9_stays_filed_after_a_rewrite() {
    let home = home_with_secret();
    let id = add_turn(
        &home,
        "DEMO-12",
        "build",
        1,
        &minutes_ago(10),
        Some(&minutes_ago(2)),
        result_with_learned(),
        &stream_with_a_fix(),
    );
    run(&home, &["tick"]).expect_code(0);
    // A row of an older write: no wiki_hash, and the wiki got the whole text.
    ledger(&home)
        .conn()
        .execute(
            "UPDATE journal SET wiki_hash = NULL, filed_hash = hash, filed = '2026-12-01T00:00:00Z' WHERE turn = ?1",
            [&id],
        )
        .unwrap();
    assert!(!ledger(&home)
        .journal_row(&id)
        .unwrap()
        .unwrap()
        .waits_for_wiki());
    ledger(&home).set_end_fact(&id, "held").unwrap();
    run(&home, &["tick"]).expect_code(0);
    let row = ledger(&home).journal_row(&id).unwrap().unwrap();
    assert!(row.wiki_hash.is_some(), "{row:?}");
    assert_eq!(row.filed_hash, row.wiki_hash);
    assert_eq!(row.filed.as_deref(), Some("2026-12-01T00:00:00Z"));
    assert!(!row.waits_for_wiki(), "{row:?}");
}

#[test]
fn the_doctor_counts_the_entries_and_the_index_commands_are_gone() {
    let home = home_with_secret();
    let doctor = run(&home, &["doctor"]);
    let line = doctor
        .stdout
        .lines()
        .find(|l| l.contains(" journal "))
        .unwrap()
        .to_string();
    assert!(line.starts_with("ok "), "{line}");
    assert!(line.ends_with(" 0 entr(y/ies)"), "{line}");
    assert!(!doctor.stdout.contains("MemPalace"), "{}", doctor.stdout);
    let archive = doctor
        .stdout
        .lines()
        .find(|l| l.contains(" archive "))
        .unwrap()
        .to_string();
    assert!(archive.starts_with("ok "), "{archive}");
    assert!(
        archive.ends_with("off (archive.dir and archive.bucket are empty)"),
        "{archive}"
    );
    let gone = run(&home, &["journal", "reindex"]);
    gone.expect_code(1);
    assert!(
        gone.stderr.contains("unrecognized subcommand 'reindex'"),
        "{gone:?}"
    );
    let empty = run(&home, &["journal", "search", "anything"]);
    empty.expect_code(0);
    assert!(empty.stdout.starts_with("No entry fits"), "{empty:?}");
}

#[test]
fn a_tick_with_no_value_of_a_secret_writes_no_entry_and_says_so_once() {
    let home = home_with_secret();
    for n in 1..=2 {
        add_turn(
            &home,
            "DEMO-12",
            "build",
            n,
            &minutes_ago(10 + i64::from(n)),
            Some(&minutes_ago(2)),
            result_with_notes(),
            "",
        );
    }
    home.run(&["tick"]).expect_code(0);
    assert!(!home.path("journal/DEMO-12").exists());
    let log = home.read("log/vision.log");
    assert_eq!(
        log.matches("so no entry is written").count(),
        1,
        "one line for the tick: {log}"
    );
    // With the value, the next tick writes both.
    run(&home, &["tick"]).expect_code(0);
    assert_eq!(
        std::fs::read_dir(home.path("journal/DEMO-12"))
            .unwrap()
            .count(),
        2
    );
}
