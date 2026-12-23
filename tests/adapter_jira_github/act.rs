//! act: tracker.describe, tracker.move, git.push, pr.open, ci.run, ci.rerun, deploy,
//! review.reply, review.rerequest, review.resolve, review.minimize, the read verbs, and the
//! reconcile form of each verb.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use vision::adapters::jira_github::adf;

use crate::fixtures::{
    adf_doc, comment, comment_at, issue_comment, jira_issue, pull, reply, review, review_with,
    run_ended, run_open, GitHubWorld, Issue, Pull, Run, HEAD, OTHER, REPO_PATH,
};
use crate::jira_github_support::world::{install, World};
use crate::jira_github_support::{
    all_secrets, assert_no_secret_in_files, git, git_output, header_hash, read_calls, secret,
    secret_forms, secrets_without, AdapterTest, Cut, Outcome, Reply, Repos, BRANCH, KEY,
};

fn issue_path() -> String {
    format!("/rest/api/3/issue/{KEY}")
}

fn transitions_path() -> String {
    format!("/rest/api/3/issue/{KEY}/transitions")
}

/// issue.json as the pipeline writes it from the observe answer.
fn issue_json(description: &str) -> String {
    serde_json::to_string_pretty(&json!({"key": KEY, "tracker_status": "To Do",
        "issue": {"untrusted": {"key": KEY, "description": description}}}))
    .unwrap()
}

fn has(outcome: &Outcome, text: &str) -> bool {
    outcome.detail().contains(text)
}

// tracker.describe ------------------------------------------------------------------------------

const NEW: &str = "## Problem\n\nThe export is **slow**.\n\n- one\n- two";

fn describe_test() -> (AdapterTest, Arc<Mutex<Value>>) {
    let t = AdapterTest::new();
    let description = Arc::new(Mutex::new(adf_doc(&["The old text"])));
    let d = Arc::clone(&description);
    t.server.route("GET", &issue_path(), move |_| {
        Reply::json(
            200,
            Issue {
                description: d.lock().unwrap().clone(),
                ..Issue::default()
            }
            .json(),
        )
    });
    let d = Arc::clone(&description);
    t.server.route("PUT", &issue_path(), move |r| {
        *d.lock().unwrap() = r.body["fields"]["description"].clone();
        Reply::empty(204)
    });
    (t, description)
}

#[test]
fn describe_it_replaces_the_description_and_gives_the_backup() {
    let (t, _d) = describe_test();
    let args = json!({"text": NEW, "seen": issue_json("The old text")});
    let result = t.act("tracker.describe").args(args.clone()).run();
    assert_eq!(result.code, 0, "{result:?}");
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let puts = t.server.calls(Some("PUT"), Some(&issue_path()));
    assert_eq!(puts.len(), 1);
    assert_eq!(
        puts[0].body,
        json!({"fields": {"description": adf::to_adf(NEW)}})
    );
    let docs = result.json["documents"].as_array().unwrap();
    assert_eq!(docs.len(), 1);
    let name = docs[0]["name"].as_str().unwrap();
    let stamp = name
        .strip_prefix("description-backup-DEMO-12-")
        .and_then(|s| s.strip_suffix(".json"))
        .unwrap();
    assert!(
        stamp.len() == 16
            && stamp.as_bytes()[8] == b'T'
            && stamp.ends_with('Z')
            && stamp[..8].bytes().all(|b| b.is_ascii_digit()),
        "{name}"
    );
    let backup: Value = serde_json::from_str(docs[0]["content"].as_str().unwrap()).unwrap();
    assert_eq!(backup["adf"], adf_doc(&["The old text"]));
    assert_eq!(backup["markdown"], "The old text");
    assert!(has(&result, name));
    assert!(has(&result, "The old text"));
    // A second call finds the new text and changes nothing.
    let again = t.act("tracker.describe").args(args).run();
    assert_eq!(again.state(), "confirmed");
    assert_eq!(t.server.count("PUT", &issue_path()), 1);
}

#[test]
fn describe_it_refuses_after_a_person_edited_the_description() {
    let (t, _d) = describe_test();
    let result = t
        .act("tracker.describe")
        .args(json!({"text": NEW, "seen": issue_json("An older text")}))
        .run();
    assert_eq!(result.code, 2, "{result:?}");
    assert!(has(&result, "a person edited the description of DEMO-12"));
    assert!(t.server.calls(Some("PUT"), Some(&issue_path())).is_empty());
}

#[test]
fn describe_the_reconcile_only_reads() {
    let (t, d) = describe_test();
    let args = json!({"text": NEW, "seen": issue_json("The old text")});
    let result = t
        .act("tracker.describe")
        .args(args.clone())
        .reconcile()
        .run();
    assert_eq!(result.state(), "failed");
    *d.lock().unwrap() = adf::to_adf(NEW);
    let result = t.act("tracker.describe").args(args).reconcile().run();
    assert_eq!(result.state(), "confirmed");
    assert!(t.server.calls(Some("PUT"), Some(&issue_path())).is_empty());
}

#[test]
fn describe_missing_arguments_keys_and_secrets_are_named() {
    let (t, _d) = describe_test();
    let result = t.act("tracker.describe").args(json!({"text": NEW})).run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "args.seen"));
    let result = t
        .act("tracker.describe")
        .args(json!({"text": NEW, "seen": issue_json("x")}))
        .config(t.config(json!({"jira_user": null})))
        .run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "jira_user"));
    let result = t
        .act("tracker.describe")
        .args(json!({"text": NEW, "seen": issue_json("x")}))
        .secrets(secrets_without(&["JIRA_TOKEN"]))
        .run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "JIRA_TOKEN"));
    assert!(t.server.calls(Some("PUT"), Some(&issue_path())).is_empty());
}

#[test]
fn describe_a_server_error_after_the_change_is_uncertain_and_a_refusal_is_failed() {
    let (t, _d) = describe_test();
    let args = json!({"text": NEW, "seen": issue_json("The old text")});
    t.server
        .json_route("PUT", &issue_path(), json!({"message": "boom"}), 502);
    let result = t.act("tracker.describe").args(args.clone()).run();
    assert_eq!(result.state(), "uncertain", "{result:?}");
    assert!(has(&result, "HTTP 502"));
    t.server.json_route(
        "PUT",
        &issue_path(),
        json!({"errors": {"description": "Operation value must be an ADF document"}}),
        400,
    );
    let result = t.act("tracker.describe").args(args).run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(has(
        &result,
        "HTTP 400: description: Operation value must be an ADF document"
    ));
}

// tracker.move ----------------------------------------------------------------------------------

fn move_test() -> (AdapterTest, Arc<Mutex<String>>) {
    let t = AdapterTest::new();
    let status = Arc::new(Mutex::new("To Do".to_string()));
    let s = Arc::clone(&status);
    t.server.route("GET", &issue_path(), move |_| {
        Reply::json(
            200,
            Issue {
                status: &s.lock().unwrap(),
                ..Issue::default()
            }
            .json(),
        )
    });
    t.server.json_route(
        "GET",
        &transitions_path(),
        json!({"transitions": [
            {"id": "11", "name": "Start", "to": {"name": "In Progress"}},
            {"id": "21", "name": "Block", "to": {"name": "Blocked"}},
        ]}),
        200,
    );
    let s = Arc::clone(&status);
    t.server.route("POST", &transitions_path(), move |r| {
        let to = match r.body["transition"]["id"].as_str() {
            Some("11") => "In Progress",
            _ => "Blocked",
        };
        *s.lock().unwrap() = to.to_string();
        Reply::empty(204)
    });
    (t, status)
}

#[test]
fn move_a_transition_leads_there() {
    let (t, _s) = move_test();
    let result = t
        .act("tracker.move")
        .args(json!({"status": "in_progress"}))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(
        t.server.calls(Some("POST"), Some(&transitions_path()))[0].body,
        json!({"transition": {"id": "11"}})
    );
    assert!(has(&result, "moved from To Do to In Progress"));
}

#[test]
fn move_the_status_already_holds() {
    let (t, s) = move_test();
    *s.lock().unwrap() = "in progress".into();
    let result = t
        .act("tracker.move")
        .args(json!({"status": "in_progress"}))
        .run();
    assert_eq!(result.state(), "confirmed");
    assert!(t
        .server
        .calls(Some("POST"), Some(&transitions_path()))
        .is_empty());
}

#[test]
fn move_no_transition_leads_there() {
    let (t, _s) = move_test();
    let result = t
        .act("tracker.move")
        .args(json!({"status": "in_review"}))
        .run();
    assert_eq!(result.state(), "failed");
    assert!(has(
        &result,
        "no transition of DEMO-12 leads from To Do to In Review"
    ));
    assert!(has(&result, "Start -> In Progress; Block -> Blocked"));
    assert!(t
        .server
        .calls(Some("POST"), Some(&transitions_path()))
        .is_empty());
}

#[test]
fn move_the_reconcile_only_reads() {
    let (t, s) = move_test();
    let args = json!({"status": "in_progress"});
    assert_eq!(
        t.act("tracker.move")
            .args(args.clone())
            .reconcile()
            .run()
            .state(),
        "failed"
    );
    *s.lock().unwrap() = "In Progress".into();
    assert_eq!(
        t.act("tracker.move").args(args).reconcile().run().state(),
        "confirmed"
    );
    assert!(t
        .server
        .calls(Some("POST"), Some(&transitions_path()))
        .is_empty());
    assert!(t
        .server
        .calls(Some("GET"), Some(&transitions_path()))
        .is_empty());
}

#[test]
fn move_an_unknown_role_names_the_key() {
    let (t, _s) = move_test();
    let result = t
        .act("tracker.move")
        .args(json!({"status": "shipped"}))
        .run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "statuses.shipped"));
}

// git.push --------------------------------------------------------------------------------------

struct Push {
    t: AdapterTest,
    repos: Repos,
    log: std::path::PathBuf,
}

impl Push {
    fn new() -> Push {
        let mut t = AdapterTest::new();
        let repos = Repos::new(&t.path("repos"));
        let log = t.git_spy();
        Push { t, repos, log }
    }

    fn push(&self, reconcile: bool, args: Value, fields: &[(&str, Value)]) -> Outcome {
        let mut call = self
            .t
            .act("git.push")
            .args(args)
            .config(
                self.t
                    .config(json!({"git_remote_url": self.repos.remote.display().to_string()})),
            )
            .field("clone", json!(self.repos.clone.display().to_string()))
            .field("head", json!(self.repos.head));
        for (key, value) in fields {
            call = call.field(key, value.clone());
        }
        if reconcile {
            call = call.reconcile();
        }
        call.run()
    }

    fn pushes(&self) -> usize {
        read_calls(&self.log)
            .iter()
            .filter(|c| c.args.iter().any(|a| a == "push"))
            .count()
    }
}

#[test]
fn push_the_bare_repo_gets_the_branch_with_no_force_and_no_token_in_a_file() {
    let p = Push::new();
    let result = p.push(false, json!({}), &[]);
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(result.json["set"], json!({"head": p.repos.head}));
    assert_eq!(
        p.repos.remote_head(BRANCH).as_deref(),
        Some(p.repos.head.as_str())
    );
    let calls = read_calls(&p.log);
    let pushes: Vec<_> = calls
        .iter()
        .filter(|c| c.args.iter().any(|a| a == "push"))
        .collect();
    assert_eq!(pushes.len(), 1);
    let push = &pushes[0].args;
    for flag in [
        "--force",
        "-f",
        "--force-with-lease",
        "--mirror",
        "--delete",
        "--prune",
    ] {
        assert!(!push.iter().any(|a| a == flag), "{flag}");
    }
    assert_eq!(
        push.last().unwrap(),
        &format!("refs/heads/{BRANCH}:refs/heads/{BRANCH}"),
        "no + in the refspec"
    );
    assert!(push.iter().any(|a| a == "core.hooksPath=/dev/null"));
    let config = &pushes[0].config;
    assert!(
        config.iter().any(|c| c == "http.followRedirects=false"),
        "a redirect never takes the header elsewhere"
    );
    let header = format!(
        "http.{}.extraheader={}",
        p.repos.remote.display(),
        header_hash(secret("FORGE_TOKEN"))
    );
    assert!(
        config.contains(&header),
        "the token goes as one header value in the environment of the call: {config:?}"
    );
    for call in &calls {
        assert!(call.args.iter().any(|a| a == "core.hooksPath=/dev/null"));
        assert!(
            !call
                .env
                .iter()
                .any(|n| ["JIRA_TOKEN", "FORGE_TOKEN", "PR_TOKEN"].contains(&n.as_str())),
            "git never gets a secret under its own name"
        );
        // A command line is visible to each user of the machine, so the header is never on it.
        assert!(
            !call
                .args
                .iter()
                .any(|a| a.contains("extraheader") || a.contains("Authorization")),
            "{:?}",
            call.args
        );
        for form in secret_forms() {
            assert!(
                !call.args.iter().any(|a| a.contains(&form)),
                "a secret is on a command line"
            );
        }
    }
    assert_no_secret_in_files(&[&p.repos.clone, &p.repos.remote, &p.t.home, &p.t.scratch]);
    let config = std::fs::read_to_string(p.repos.clone.join(".git/config")).unwrap();
    assert!(!config.contains("extraheader"));
    assert_eq!(
        std::fs::read_dir(&p.t.scratch).unwrap().count(),
        0,
        "the temporary push repo is gone"
    );
}

#[test]
fn push_a_second_push_and_the_reconcile_only_read() {
    let p = Push::new();
    assert_eq!(p.push(true, json!({}), &[]).state(), "failed");
    assert_eq!(p.push(false, json!({}), &[]).state(), "confirmed");
    assert_eq!(p.push(false, json!({}), &[]).state(), "confirmed");
    assert_eq!(p.push(true, json!({}), &[]).state(), "confirmed");
    assert_eq!(p.pushes(), 1);
}

#[test]
fn push_it_refuses_the_base_branch_another_branch_and_force() {
    let p = Push::new();
    type Case = (Value, Vec<(&'static str, Value)>, &'static str);
    let cases: Vec<Case> = vec![
        (
            json!({}),
            vec![("branch", json!("main"))],
            "the base branch",
        ),
        (
            json!({"branch": "vision/DEMO-13"}),
            vec![],
            "only the branch of the call",
        ),
        (json!({"force": true}), vec![], "never uses force"),
        (
            json!({}),
            vec![("branch", json!("feature/other"))],
            "does not hold the key DEMO-12",
        ),
        (
            json!({}),
            vec![("branch", json!("-vision/DEMO-12"))],
            "not a branch name",
        ),
    ];
    for (args, fields, text) in cases {
        let result = p.push(false, args.clone(), &fields);
        assert_eq!(result.code, 2, "{args} {result:?}");
        assert!(has(&result, text), "{text}: {result:?}");
    }
    assert!(read_calls(&p.log).is_empty(), "a refusal runs no git");
    assert_eq!(p.repos.remote_head(BRANCH), None);
}

/// The open pull request #7 of `branch` in `repo`, with `title`.
fn pull_of(branch: &str, repo: Value, title: &str) -> Value {
    let mut pr = pull(false);
    pr["head"]["ref"] = json!(branch);
    pr["head"]["repo"] = repo;
    pr["title"] = json!(title);
    pr
}

#[test]
fn push_a_branch_without_the_key_needs_its_open_pull_request_with_the_key_in_the_title() {
    // A person started the ticket outside Vision on a branch with another name, and the title of
    // the pull request names the key. The queue gave that branch, and the take kept it.
    const OWN: &str = "feature/quiet-redesign";
    let titled = "[DEMO-12] Export the report";
    let p = Push::new();
    git(&["checkout", "--quiet", "-b", OWN], &p.repos.clone);
    let w = GitHubWorld::new(
        &p.t.server,
        Some(pull_of(OWN, json!({"full_name": "Acme/Widgets"}), titled)),
    );
    let push = |pr: Value| p.push(false, json!({}), &[("branch", json!(OWN)), ("pr", pr)]);
    let result = push(json!(7));
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(
        p.repos.remote_head(OWN).as_deref(),
        Some(p.repos.head.as_str())
    );
    assert_eq!(p.pushes(), 1);

    let ours = json!({"full_name": "acme/widgets"});
    let cases = [
        (
            pull_of(OWN, ours.clone(), "Export the report"),
            "the title has no key",
        ),
        (
            pull_of(OWN, ours.clone(), "[DEMO-123] Export the report"),
            "the title has another key",
        ),
        (
            pull_of("feature/other", ours.clone(), titled),
            "the pull request is of another branch",
        ),
        (
            pull_of(OWN, json!({"full_name": "someone/widgets"}), titled),
            "the branch is in a fork",
        ),
        (pull_of(OWN, Value::Null, titled), "the fork is gone"),
    ];
    for (pr, why) in cases {
        w.lock().pr = Some(pr);
        let result = push(json!(7));
        assert_eq!(result.code, 2, "{why}: {result:?}");
        assert!(
            has(
                &result,
                "git.push refuses the branch feature/quiet-redesign: it does not hold the key DEMO-12"
            ),
            "{why}: {result:?}"
        );
    }
    w.lock().pr = Some(pull_of(OWN, ours, titled));
    let result = push(Value::Null);
    assert_eq!(result.code, 2, "a call with no pull request: {result:?}");
    assert_eq!(p.pushes(), 1, "a refusal runs no push");
}

#[test]
fn push_a_branch_that_moved_on_the_remote_is_never_forced() {
    let p = Push::new();
    assert_eq!(p.push(false, json!({}), &[]).state(), "confirmed");
    let other = person_clone(&p);
    let theirs = push_by_hand(&other, &[("x.txt", "x\n")], "someone else");
    p.repos.write(&[("y.txt", "y\n")]);
    let mine = p.repos.commit("mine");
    // The call has no last_head: no push of Vision shows that nobody rewrote the branch.
    let result = p.push(false, json!({}), &[("head", json!(mine))]);
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(has(&result, "never forces a push"));
    assert!(
        has(&result, "Vision never pushed this branch before"),
        "{result:?}"
    );
    assert!(result.json.get("conflict").is_none(), "no agent merges it");
    assert_eq!(
        p.repos.remote_head(BRANCH).as_deref(),
        Some(theirs.as_str())
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &p.repos.clone), mine);
}

/// A clone of the remote on the branch of the ticket, as the checkout of a person.
fn person_clone(p: &Push) -> std::path::PathBuf {
    let other = p.t.path("other");
    git(
        &[
            "clone",
            "--quiet",
            "--branch",
            BRANCH,
            p.repos.remote.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
        p.t.tmp.path(),
    );
    other
}

/// A commit of the person in `dir` with `files`, and its push: a push by hand.
fn push_by_hand(dir: &std::path::Path, files: &[(&str, &str)], message: &str) -> String {
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    git(&["add", "-A"], dir);
    git(&["commit", "--quiet", "-m", message], dir);
    git(&["push", "--quiet", "origin", BRANCH], dir);
    git(&["rev-parse", "HEAD"], dir)
}

#[test]
fn push_a_branch_with_a_push_by_hand_gives_its_tip_to_the_agent_of_the_step() {
    let p = Push::new();
    let first = p.repos.head.clone();
    assert_eq!(p.push(false, json!({}), &[]).state(), "confirmed");
    let other = person_clone(&p);
    let theirs = push_by_hand(&other, &[("x.txt", "x\n")], "someone else");
    p.repos.write(&[("y.txt", "y\n")]);
    let mine = p.repos.commit("mine");
    let fields = [("head", json!(mine)), ("last_head", json!(first))];

    // A change in the work tree keeps a plain failure, and nothing moves.
    p.repos.write(&[("app.py", "changed\n")]);
    let dirty = p.push(false, json!({}), &fields);
    assert_eq!(dirty.state(), "failed", "{dirty:?}");
    assert!(has(&dirty, "never forces a push"), "{dirty:?}");
    assert!(
        has(&dirty, "The work tree of the clone has 1 change(s)"),
        "{dirty:?}"
    );
    assert!(dirty.json.get("conflict").is_none(), "{dirty:?}");
    git(&["checkout", "--quiet", "--", "app.py"], &p.repos.clone);

    let result = p.push(false, json!({}), &fields);
    assert_eq!(result.state(), "failed", "{result:?}");
    assert_eq!(
        result.json["conflict"], true,
        "the agent of the step merges it"
    );
    assert!(
        has(&result, "has 1 commit that the clone does not have"),
        "{result:?}"
    );
    let reference = format!("refs/vision/push/{BRANCH}");
    assert_eq!(
        git(&["rev-parse", &reference], &p.repos.clone),
        theirs,
        "the tip waits in the clone, so the agent needs no network"
    );
    let doc = &result.json["documents"][0];
    assert_eq!(doc["name"], "push-merge.md");
    let text = doc["content"].as_str().unwrap();
    for part in [
        format!("git merge --no-ff {reference}"),
        format!("The last head that Vision pushed: `{first}`"),
        "someone else".to_string(),
        "None, so git can probably merge with no conflict.".to_string(),
        "- `x.txt`".to_string(),
    ] {
        assert!(text.contains(&part), "{part}: {text}");
    }
    // Nothing moved: the remote, the branch of the clone, and its work tree.
    assert_eq!(
        p.repos.remote_head(BRANCH).as_deref(),
        Some(theirs.as_str())
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &p.repos.clone), mine);
    assert_eq!(git(&["status", "--porcelain"], &p.repos.clone), "");
    // The fetch of the tip keeps the token off each command line and off the files of the clone.
    for call in read_calls(&p.log) {
        assert!(call.args.iter().any(|a| a == "core.hooksPath=/dev/null"));
        assert!(
            !call
                .args
                .iter()
                .any(|a| a.contains("extraheader") || a.contains("Authorization")),
            "{:?}",
            call.args
        );
    }
    assert_no_secret_in_files(&[&p.repos.clone, &p.repos.remote, &p.t.home, &p.t.scratch]);

    // The agent merges the tip and commits, as the document says. The next push holds the tip,
    // so it is a fast-forward, and no push has a `+` or a force.
    git(
        &["merge", "--quiet", "--no-ff", "--no-edit", &reference],
        &p.repos.clone,
    );
    let merge = git(&["rev-parse", "HEAD"], &p.repos.clone);
    let pushed = p.push(
        false,
        json!({}),
        &[("head", json!(merge)), ("last_head", json!(first))],
    );
    assert_eq!(pushed.state(), "confirmed", "{pushed:?}");
    assert_eq!(p.repos.remote_head(BRANCH).as_deref(), Some(merge.as_str()));
    for call in read_calls(&p.log)
        .iter()
        .filter(|c| c.args.iter().any(|a| a == "push"))
    {
        assert_eq!(
            call.args.last().unwrap(),
            &format!("refs/heads/{BRANCH}:refs/heads/{BRANCH}")
        );
        assert!(!call.args.iter().any(|a| a.starts_with("--force")));
    }
}

#[test]
fn push_the_document_for_the_agent_names_the_files_that_both_sides_changed() {
    let p = Push::new();
    let first = p.repos.head.clone();
    assert_eq!(p.push(false, json!({}), &[]).state(), "confirmed");
    let other = person_clone(&p);
    push_by_hand(
        &other,
        &[("app.py", "def add(a, b):\n    return b + a\n")],
        "theirs",
    );
    p.repos
        .write(&[("app.py", "def add(a, b):\n    return a + b + 0\n")]);
    let mine = p.repos.commit("mine");
    let result = p.push(
        false,
        json!({}),
        &[("head", json!(mine)), ("last_head", json!(first))],
    );
    assert_eq!(result.json["conflict"], true, "{result:?}");
    let text = result.json["documents"][0]["content"].as_str().unwrap();
    let both = text
        .split("## Files that both sides changed since the merge base")
        .nth(1)
        .unwrap();
    assert!(both.trim_start().starts_with("- `app.py`"), "{text}");
    assert_eq!(git(&["rev-parse", "HEAD"], &p.repos.clone), mine);
}

#[test]
fn push_a_branch_that_someone_rewrote_never_goes_to_the_agent() {
    let p = Push::new();
    let first = p.repos.head.clone();
    assert_eq!(p.push(false, json!({}), &[]).state(), "confirmed");
    // The person drops the commit of Vision and forces a new history.
    let other = person_clone(&p);
    git(&["reset", "--quiet", "--hard", &p.repos.base], &other);
    std::fs::write(other.join("x.txt"), "x\n").unwrap();
    git(&["add", "-A"], &other);
    git(&["commit", "--quiet", "-m", "rewritten"], &other);
    git(&["push", "--quiet", "--force", "origin", BRANCH], &other);
    let rewritten = git(&["rev-parse", "HEAD"], &other);
    p.repos.write(&[("y.txt", "y\n")]);
    let mine = p.repos.commit("mine");
    let result = p.push(
        false,
        json!({}),
        &[("head", json!(mine)), ("last_head", json!(first))],
    );
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(result.json.get("conflict").is_none(), "no agent merges it");
    assert!(has(&result, "never forces a push"));
    assert!(
        has(
            &result,
            &format!(
                "does not hold {}, the last head that Vision pushed, so someone rewrote it",
                &first[..12]
            )
        ),
        "{result:?}"
    );
    assert_eq!(
        p.repos.remote_head(BRANCH).as_deref(),
        Some(rewritten.as_str())
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &p.repos.clone), mine);
}

#[test]
fn push_with_no_commit_of_its_own_moves_the_clone_forward_and_the_reconcile_finds_it() {
    let p = Push::new();
    let first = p.repos.head.clone();
    assert_eq!(p.push(false, json!({}), &[]).state(), "confirmed");
    let other = person_clone(&p);
    let theirs = push_by_hand(&other, &[("x.txt", "x\n")], "someone else");
    let result = p.push(false, json!({}), &[("last_head", json!(first))]);
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(result.json["set"], json!({"head": theirs}));
    assert_eq!(git(&["rev-parse", "HEAD"], &p.repos.clone), theirs);
    assert_eq!(
        p.repos.remote_head(BRANCH).as_deref(),
        Some(theirs.as_str())
    );
    assert_eq!(
        git(&["log", "--merges", "--format=%H"], &p.repos.clone),
        "",
        "no merge commit"
    );
    // An executor that stopped during the call asks again with reconcile, with the head of the
    // first call: the clone is at the tip, and the tip holds that head.
    let again = p.push(true, json!({}), &[("head", json!(first))]);
    assert_eq!(again.state(), "confirmed", "{again:?}");
    assert_eq!(again.json["set"], json!({"head": theirs}));
    // A clone at another commit is no proof.
    git(&["reset", "--quiet", "--hard", &first], &p.repos.clone);
    let back = p.push(true, json!({}), &[("head", json!(first))]);
    assert_eq!(back.state(), "failed", "{back:?}");
    assert!(has(&back, "the push did not happen"), "{back:?}");
}

#[test]
fn push_the_clone_must_be_on_the_branch_of_the_call() {
    let p = Push::new();
    git(&["checkout", "--quiet", "main"], &p.repos.clone);
    let result = p.push(false, json!({}), &[]);
    assert_eq!(result.code, 2, "{result:?}");
    assert!(has(&result, "the clone is on 'main'"));
}

#[test]
fn push_the_remote_must_be_https_or_local() {
    let p = Push::new();
    let result =
        p.t.act("git.push")
            .field("clone", json!(p.repos.clone.display().to_string()))
            .field("head", json!(p.repos.head))
            .config(p.t.config(json!({"git_remote_url": "http://example.com/acme/widgets.git"})))
            .run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "git_remote_url"));
}

// pr.open ---------------------------------------------------------------------------------------

const PR_TEXT: &str = "# Export the report\n\nThe export now makes a CSV file.\n\nCloses DEMO-12.";

fn pr_test() -> (AdapterTest, GitHubWorld) {
    let t = AdapterTest::new();
    let w = GitHubWorld::new(&t.server, None);
    let st = Arc::clone(&w.state);
    t.server
        .route("POST", &format!("{REPO_PATH}/pulls"), move |_| {
            let pr = pull(true);
            st.lock().unwrap().pr = Some(pr.clone());
            Reply::json(201, pr)
        });
    (t, w)
}

#[test]
fn pr_a_new_draft_pull_request_with_the_token_of_the_person() {
    let (t, _w) = pr_test();
    let result = t
        .act("pr.open")
        .args(json!({"text": PR_TEXT}))
        .field("head", json!(HEAD))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(result.json["set"], json!({"pr": 7, "head": HEAD}));
    assert_eq!(result.json["external_id"], "7");
    let post = &t
        .server
        .calls(Some("POST"), Some(&format!("{REPO_PATH}/pulls")))[0];
    assert_eq!(
        post.body,
        json!({"title": "Export the report", "head": BRANCH, "base": "main",
               "body": "The export now makes a CSV file.\n\nCloses DEMO-12.", "draft": true})
    );
    assert_eq!(
        post.headers["authorization"],
        format!("Bearer {}", secret("PR_TOKEN"))
    );
}

#[test]
fn pr_without_the_token_of_the_person_the_forge_token_opens_it() {
    let (t, _w) = pr_test();
    let result = t
        .act("pr.open")
        .args(json!({"text": PR_TEXT}))
        .secrets(secrets_without(&["PR_TOKEN"]))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let post = &t
        .server
        .calls(Some("POST"), Some(&format!("{REPO_PATH}/pulls")))[0];
    assert_eq!(
        post.headers["authorization"],
        format!("Bearer {}", secret("FORGE_TOKEN"))
    );
}

#[test]
fn pr_an_existing_pull_request_is_returned() {
    let (t, w) = pr_test();
    w.lock().pr = Some(pull(true));
    let result = t.act("pr.open").args(json!({"text": PR_TEXT})).run();
    assert_eq!(result.state(), "confirmed");
    assert_eq!(result.json["set"]["pr"], 7);
    assert!(t
        .server
        .calls(Some("POST"), Some(&format!("{REPO_PATH}/pulls")))
        .is_empty());
}

#[test]
fn pr_an_empty_text_confirms_an_open_pull_request_and_opens_no_new_one() {
    // A ticket taken from outside Vision has no pr.md, so `{doc?:pr.md}` gives an empty text.
    let (t, w) = pr_test();
    let empty = json!({"text": ""});
    let result = t.act("pr.open").args(empty.clone()).run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(&result, &format!("no pull request is open for {BRANCH}"))
            && has(&result, "write pr.md in the ticket folder"),
        "{result:?}"
    );
    w.lock().pr = Some(pull(true));
    let result = t.act("pr.open").args(empty).run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(result.json["set"]["pr"], 7);
    assert!(t
        .server
        .calls(Some("POST"), Some(&format!("{REPO_PATH}/pulls")))
        .is_empty());
}

#[test]
fn pr_the_reconcile_only_reads() {
    let (t, w) = pr_test();
    let args = json!({"text": PR_TEXT});
    assert_eq!(
        t.act("pr.open")
            .args(args.clone())
            .reconcile()
            .run()
            .state(),
        "failed"
    );
    w.lock().pr = Some(pull(true));
    assert_eq!(
        t.act("pr.open").args(args).reconcile().run().state(),
        "confirmed"
    );
    assert!(t
        .server
        .calls(Some("POST"), Some(&format!("{REPO_PATH}/pulls")))
        .is_empty());
}

#[test]
fn pr_a_refused_pull_request_is_failed() {
    let (t, _w) = pr_test();
    t.server.json_route(
        "POST",
        &format!("{REPO_PATH}/pulls"),
        json!({"message": "Validation Failed", "errors": [{"message": "No commits between main and x"}]}),
        422,
    );
    let result = t.act("pr.open").args(json!({"text": PR_TEXT})).run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(has(&result, "HTTP 422"));
    assert!(has(&result, "No commits between"));
}

// ci.run ----------------------------------------------------------------------------------------

fn dispatch_path() -> String {
    format!("{REPO_PATH}/actions/workflows/ci.yml/dispatches")
}

fn ci_test() -> (AdapterTest, GitHubWorld, Arc<Mutex<bool>>) {
    let t = AdapterTest::new();
    let w = GitHubWorld::new(&t.server, Some(pull(true)));
    let start_run = Arc::new(Mutex::new(true));
    let (st, start) = (Arc::clone(&w.state), Arc::clone(&start_run));
    t.server.route("POST", &dispatch_path(), move |_| {
        if *start.lock().unwrap() {
            st.lock().unwrap().runs.push(run_open(41, "queued"));
        }
        Reply::empty(204)
    });
    (t, w, start_run)
}

#[test]
fn ci_run_the_new_run_shows_up() {
    let (t, _w, _s) = ci_test();
    let result = t.act("ci.run").field("head", json!(HEAD)).run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(result.json["external_id"], "run-41");
    assert_eq!(
        t.server.calls(Some("POST"), Some(&dispatch_path()))[0].body,
        json!({"ref": BRANCH})
    );
}

#[test]
fn ci_run_no_run_shows_up() {
    let (t, _w, start) = ci_test();
    *start.lock().unwrap() = false;
    let result = t
        .act("ci.run")
        .field("head", json!(HEAD))
        .config(t.config(json!({"ci_find_seconds": 1})))
        .run();
    assert_eq!(result.state(), "uncertain", "{result:?}");
    assert!(has(&result, "no run at"));
    assert_eq!(t.server.count("POST", &dispatch_path()), 1);
}

#[test]
fn ci_run_a_run_of_the_head_is_used_and_nothing_starts() {
    let (t, w, _s) = ci_test();
    w.lock().runs = vec![Run::new(40).conclusion(Some("failure")).json()];
    let result = t.act("ci.run").field("head", json!(HEAD)).run();
    assert_eq!(result.state(), "confirmed");
    assert_eq!(result.json["external_id"], "run-40");
    assert!(t
        .server
        .calls(Some("POST"), Some(&dispatch_path()))
        .is_empty());
}

#[test]
fn ci_run_a_branch_that_is_not_pushed_is_failed() {
    let (t, w, _s) = ci_test();
    w.lock().branch_sha = Some(OTHER.into());
    let result = t.act("ci.run").field("head", json!(HEAD)).run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "push it first"));
    assert!(t
        .server
        .calls(Some("POST"), Some(&dispatch_path()))
        .is_empty());
}

#[test]
fn ci_run_the_reconcile_with_no_time_of_the_start_only_reads() {
    let (t, w, _s) = ci_test();
    assert_eq!(
        t.act("ci.run")
            .field("head", json!(HEAD))
            .reconcile()
            .run()
            .state(),
        "uncertain"
    );
    w.lock().runs = vec![Run::new(41).json()];
    assert_eq!(
        t.act("ci.run")
            .field("head", json!(HEAD))
            .reconcile()
            .run()
            .state(),
        "confirmed"
    );
    assert!(t
        .server
        .calls(Some("POST"), Some(&dispatch_path()))
        .is_empty());
}

/// The time `minutes` ago, as the core writes `started`.
fn minutes_ago(minutes: i64) -> String {
    vision::util::time::rfc3339(vision::util::time::now() - ::time::Duration::minutes(minutes))
}

/// The reconcile of `ci.run`, with `started` and the stored external id of the operation.
fn ci_reconcile(t: &AdapterTest, started: &str, external_id: Option<&str>) -> Outcome {
    t.act("ci.run")
        .field("head", json!(HEAD))
        .field("started", json!(started))
        .field("external_id", json!(external_id))
        .config(t.config(json!({"ci_find_seconds": 1})))
        .reconcile()
        .run()
}

#[test]
fn ci_run_the_reconcile_starts_the_workflow_again_10_minutes_after_a_start_with_no_run() {
    let (t, _w, _s) = ci_test();
    let soon = ci_reconcile(&t, &minutes_ago(9), None);
    assert_eq!(soon.state(), "uncertain", "{soon:?}");
    assert_eq!(t.server.count("POST", &dispatch_path()), 0);

    let late = ci_reconcile(&t, &minutes_ago(11), None);
    assert_eq!(late.state(), "confirmed", "{late:?}");
    assert_eq!(late.json["external_id"], "run-41");
    assert!(has(&late, "start 2 of 3"), "{late:?}");
    assert_eq!(
        t.server.calls(Some("POST"), Some(&dispatch_path()))[0].body,
        json!({"ref": BRANCH})
    );
}

#[test]
fn ci_run_the_reconcile_counts_its_starts_and_fails_10_minutes_after_the_third() {
    let (t, _w, start) = ci_test();
    *start.lock().unwrap() = false;
    let second = ci_reconcile(&t, &minutes_ago(30), None);
    assert_eq!(second.state(), "uncertain", "{second:?}");
    let id = second.json["external_id"].as_str().unwrap().to_string();
    assert!(id.starts_with("start-2-"), "{id}");
    assert_eq!(t.server.count("POST", &dispatch_path()), 1);

    // The id keeps the time of the last start, and the next start waits 10 minutes after it.
    let soon = ci_reconcile(&t, &minutes_ago(30), Some(&id));
    assert_eq!(soon.state(), "uncertain", "{soon:?}");
    assert_eq!(soon.json["external_id"], Value::Null);
    assert_eq!(t.server.count("POST", &dispatch_path()), 1);

    let third = ci_reconcile(
        &t,
        &minutes_ago(30),
        Some(&format!("start-2-{}", minutes_ago(11))),
    );
    assert_eq!(third.state(), "uncertain", "{third:?}");
    assert!(third.json["external_id"]
        .as_str()
        .unwrap()
        .starts_with("start-3-"));
    assert_eq!(t.server.count("POST", &dispatch_path()), 2);

    let last = ci_reconcile(
        &t,
        &minutes_ago(30),
        Some(&format!("start-3-{}", minutes_ago(11))),
    );
    assert_eq!(last.state(), "failed", "{last:?}");
    assert!(has(&last, "after 3 starts"), "{last:?}");
    assert_eq!(t.server.count("POST", &dispatch_path()), 2);
}

#[test]
fn ci_run_a_start_of_the_reconcile_that_github_answers_with_a_server_error_counts_too() {
    let (t, _w, _s) = ci_test();
    t.server.json_route(
        "POST",
        &dispatch_path(),
        json!({"message": "Server Error"}),
        500,
    );
    let result = ci_reconcile(&t, &minutes_ago(11), None);
    assert_eq!(result.state(), "uncertain", "{result:?}");
    assert!(has(&result, "HTTP 500"), "{result:?}");
    assert!(result.json["external_id"]
        .as_str()
        .unwrap()
        .starts_with("start-2-"));
}

#[test]
fn ci_run_the_reconcile_starts_nothing_for_a_merged_pull_request() {
    let (t, w, _s) = ci_test();
    w.lock().pr = Some(done_pull(true));
    let result = t
        .act("ci.run")
        .field("head", json!(HEAD))
        .field("pr", json!(7))
        .field("started", json!(minutes_ago(11)))
        .reconcile()
        .run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(&result, "is merged, so ci.run does not write"),
        "{result:?}"
    );
    assert_eq!(t.server.count("POST", &dispatch_path()), 0);
}

#[test]
fn ci_run_a_workflow_with_no_dispatch_trigger_is_failed() {
    let (t, _w, _s) = ci_test();
    t.server.json_route(
        "POST",
        &dispatch_path(),
        json!({"message": "Workflow does not have 'workflow_dispatch' trigger"}),
        422,
    );
    let result = t.act("ci.run").field("head", json!(HEAD)).run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "workflow_dispatch"));
}

// A write to a pull request that is done -------------------------------------------------------

/// The pull request #7, merged or closed with no merge.
fn done_pull(merged: bool) -> Value {
    Pull {
        draft: false,
        state: "closed".into(),
        merged,
        ..Pull::default()
    }
    .json()
}

#[test]
fn a_write_to_a_merged_pull_request_is_refused_and_sends_nothing() {
    let (t, w, verdicts) = reply_test();
    w.lock().pr = Some(done_pull(true));
    let reply = || {
        t.act("review.reply")
            .args(json!({ "verdicts": verdicts }))
            .field("pr", json!(7))
    };
    let result = reply().run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(
            &result,
            "the pull request #7 is merged, so review.reply does not write to it or to its branch"
        ),
        "{result:?}"
    );
    assert!(reply_posts(&t).is_empty());
    assert_eq!(
        reply().reconcile().run().state(),
        "failed",
        "the reconcile only reads, and no reply is there"
    );

    let (t, w, _s) = ci_test();
    w.lock().pr = Some(done_pull(true));
    let result = t
        .act("ci.run")
        .field("head", json!(HEAD))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(&result, "is merged, so ci.run does not write"),
        "{result:?}"
    );
    assert_eq!(t.server.count("POST", &dispatch_path()), 0);

    let p = Push::new();
    let w = GitHubWorld::new(&p.t.server, Some(done_pull(true)));
    let result = p.push(false, json!({}), &[("pr", json!(7))]);
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(&result, "is merged, so git.push does not write"),
        "{result:?}"
    );
    assert_eq!(p.pushes(), 0);
    assert_eq!(
        p.repos.remote_head(BRANCH),
        None,
        "the branch is not made again"
    );

    w.lock().pr = Some(done_pull(false));
    let result = p.push(false, json!({}), &[("pr", json!(7))]);
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(&result, "the pull request #7 is closed, so git.push"),
        "{result:?}"
    );
    assert_eq!(p.pushes(), 0);
}

#[test]
fn a_write_to_an_open_or_unknown_pull_request_runs() {
    let p = Push::new();
    let _w = GitHubWorld::new(&p.t.server, Some(pull(false)));
    let result = p.push(false, json!({}), &[("pr", json!(7))]);
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(p.pushes(), 1);

    let p = Push::new();
    let _w = GitHubWorld::new(&p.t.server, None);
    let result = p.push(false, json!({}), &[("pr", json!(7))]);
    assert_eq!(
        result.state(),
        "confirmed",
        "GitHub does not know #7, so the guard has nothing to refuse: {result:?}"
    );
}

// review.reply ----------------------------------------------------------------------------------

fn reply_test() -> (AdapterTest, GitHubWorld, String) {
    let t = AdapterTest::new();
    let w = GitHubWorld::new(&t.server, Some(pull(false)));
    w.lock().comments = vec![
        comment(10, "lead", "Rename this"),
        comment(20, "lead", "Why a loop?"),
        reply(21, "lead", "Still?", 20),
    ];
    w.add_reply_route(&t.server);
    let verdicts = json!([
        {"comment_id": 10, "verdict": "valid", "fix_commit": "abc1234", "reply": "Renamed in abc1234."},
        {"comment_id": "21", "verdict": "incorrect", "fix_commit": null, "reply": "The loop reads one page."},
        {"comment_id": 30, "verdict": "question", "fix_commit": null, "reply": ""},
    ])
    .to_string();
    (t, w, verdicts)
}

fn reply_posts(t: &AdapterTest) -> Vec<crate::jira_github_support::Record> {
    t.server
        .calls(Some("POST"), None)
        .into_iter()
        .filter(|c| c.path.ends_with("/replies"))
        .collect()
}

#[test]
fn reply_two_runs_post_each_reply_once() {
    let (t, _w, verdicts) = reply_test();
    let call = || {
        t.act("review.reply")
            .args(json!({ "verdicts": verdicts }))
            .field("pr", json!(7))
            .run()
    };
    let result = call();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let posts: Vec<(String, Value)> = reply_posts(&t)
        .into_iter()
        .map(|p| (p.path, p.body))
        .collect();
    assert_eq!(
        posts,
        [
            (
                format!("{REPO_PATH}/pulls/7/comments/10/replies"),
                json!({"body": "Renamed in abc1234."})
            ),
            (
                format!("{REPO_PATH}/pulls/7/comments/20/replies"),
                json!({"body": "The loop reads one page."})
            ),
        ],
        "a reply to a reply goes to the root of its thread"
    );
    let again = call();
    assert_eq!(again.state(), "confirmed", "{again:?}");
    assert!(has(&again, "skipped [10, 21]"), "{again:?}");
    assert_eq!(reply_posts(&t).len(), 2);
}

#[test]
fn reply_the_reconcile_only_reads() {
    let (t, _w, verdicts) = reply_test();
    let call = |reconcile: bool| {
        let c = t
            .act("review.reply")
            .args(json!({ "verdicts": verdicts }))
            .field("pr", json!(7));
        if reconcile {
            c.reconcile().run()
        } else {
            c.run()
        }
    };
    assert_eq!(call(true).state(), "failed");
    call(false);
    assert_eq!(call(true).state(), "confirmed");
    assert_eq!(reply_posts(&t).len(), 2);
}

#[test]
fn reply_a_missing_comment_is_failed_after_the_others() {
    let (t, _w, _v) = reply_test();
    let verdicts = json!([{"comment_id": 10, "verdict": "valid", "reply": "Done."},
                          {"comment_id": 99, "verdict": "valid", "reply": "Done too."}])
    .to_string();
    let result = t
        .act("review.reply")
        .args(json!({ "verdicts": verdicts }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "no comment [99]"));
}

#[test]
fn reply_own_logins_is_needed() {
    let (t, _w, verdicts) = reply_test();
    let result = t
        .act("review.reply")
        .args(json!({ "verdicts": verdicts }))
        .field("pr", json!(7))
        .config(t.config(json!({"own_logins": null})))
        .run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "own_logins"));
}

#[test]
fn reply_verdicts_in_a_code_fence_and_bad_rows() {
    let (t, _w, verdicts) = reply_test();
    let fenced = format!("```json\n{verdicts}\n```");
    let result = t
        .act("review.reply")
        .args(json!({ "verdicts": fenced }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let bad = json!([{"verdict": "valid", "reply": "x"}]).to_string();
    let result = t
        .act("review.reply")
        .args(json!({ "verdicts": bad }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "comment_id"));
}

fn kinds_test() -> (AdapterTest, GitHubWorld, String) {
    let t = AdapterTest::new();
    let w = GitHubWorld::new(&t.server, Some(pull(false)));
    {
        let mut s = w.lock();
        s.comments = vec![comment(10, "lead", "Rename this")];
        s.reviews = vec![review_with(
            40,
            "lead",
            "CHANGES_REQUESTED",
            "Please rename the export.\nAnd keep CSV.",
        )];
        s.issue_comments = vec![issue_comment(
            60,
            "other",
            "Add a note <!-- vision-reply review 40 --> to the README.",
        )];
    }
    w.add_reply_route(&t.server);
    let verdicts = json!([
        {"comment_id": 10, "kind": "inline", "verdict": "valid", "reply": "Renamed."},
        {"comment_id": 40, "kind": "review", "verdict": "valid", "reply": "(Claude) Renamed, and CSV stays."},
        {"comment_id": 60, "verdict": "out-of-scope", "reply": "That belongs to a later ticket."},
    ])
    .to_string();
    (t, w, verdicts)
}

fn kind_posts(t: &AdapterTest) -> Vec<crate::jira_github_support::Record> {
    t.server
        .calls(Some("POST"), None)
        .into_iter()
        .filter(|c| c.path.ends_with("/replies") || c.path.ends_with("/issues/7/comments"))
        .collect()
}

#[test]
fn reply_kinds_each_kind_gets_its_reply_once() {
    let (t, _w, verdicts) = kinds_test();
    let issue_comments = format!("{REPO_PATH}/issues/7/comments");
    let call = || {
        t.act("review.reply")
            .args(json!({ "verdicts": verdicts }))
            .field("pr", json!(7))
            .run()
    };
    let result = call();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let posts = kind_posts(&t);
    let paths: Vec<&str> = posts.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            format!("{REPO_PATH}/pulls/7/comments/10/replies").as_str(),
            issue_comments.as_str(),
            issue_comments.as_str()
        ]
    );
    assert_eq!(posts[0].body, json!({"body": "Renamed."}));
    // The form of the skill resolve-review: the tag, the comment, then the verdict, with no
    // quote before it, so that a bot that reviews again reads the verdict.
    assert_eq!(
        posts[1].body["body"],
        "(Claude) Re-review #40: Renamed, and CSV stays.\n\n<!-- vision-reply review 40 -->"
    );
    assert_eq!(
        posts[2].body["body"],
        "Re #60: That belongs to a later ticket.\n\n<!-- vision-reply conversation 60 -->",
        "a reply with no tag names its comment too, and the mark in the comment of another login changes nothing"
    );
    let again = call();
    assert_eq!(again.state(), "confirmed", "{again:?}");
    assert!(has(&again, "skipped [10, 40, 60]"), "{again:?}");
    assert_eq!(kind_posts(&t).len(), 3);
    // The rows of the job comments agree: nothing waits now.
    let result = t
        .job("comments")
        .field("pr", json!(7))
        .secrets(crate::jira_github_support::all_secrets())
        .run();
    let rows: Value =
        serde_json::from_str(result.json["documents"][0]["content"].as_str().unwrap()).unwrap();
    assert_eq!(rows, json!([]));
}

#[test]
fn reply_kinds_a_reply_quotes_nothing_so_it_calls_nobody() {
    let (t, w, _v) = kinds_test();
    w.lock().issue_comments = vec![issue_comment(
        61,
        "other",
        "@lead and @acme/team: is a@b.c right?",
    )];
    let verdicts =
        json!([{"comment_id": 61, "kind": "conversation", "verdict": "question", "reply": "Yes."}])
            .to_string();
    let result = t
        .act("review.reply")
        .args(json!({ "verdicts": verdicts }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let body = kind_posts(&t)[0].body["body"].as_str().unwrap().to_string();
    assert_eq!(
        body, "Re #61: Yes.\n\n<!-- vision-reply conversation 61 -->",
        "the reply copies no text of the comment"
    );
    assert!(
        !body.contains('@'),
        "a mention copied from the comment would notify the person a second time"
    );
}

#[test]
fn reply_kinds_the_reconcile_only_reads() {
    let (t, _w, verdicts) = kinds_test();
    let call = |reconcile: bool| {
        let c = t
            .act("review.reply")
            .args(json!({ "verdicts": verdicts }))
            .field("pr", json!(7));
        if reconcile {
            c.reconcile().run()
        } else {
            c.run()
        }
    };
    let result = call(true);
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "[10, 40, 60]"), "{result:?}");
    call(false);
    let result = call(true);
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(kind_posts(&t).len(), 3);
}

#[test]
fn reply_kinds_an_id_of_two_kinds_needs_its_kind() {
    let (t, w, _v) = kinds_test();
    w.lock().issue_comments.push(issue_comment(
        10,
        "other",
        "The same id, in the conversation.",
    ));
    let verdicts = json!([{"comment_id": 10, "verdict": "valid", "reply": "Renamed."}]).to_string();
    let result = t
        .act("review.reply")
        .args(json!({ "verdicts": verdicts }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(has(&result, "name comments of more than one kind"));
    assert!(kind_posts(&t).is_empty());
    let verdicts =
        json!([{"comment_id": 10, "kind": "conversation", "verdict": "valid", "reply": "Done."}])
            .to_string();
    let result = t
        .act("review.reply")
        .args(json!({ "verdicts": verdicts }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let paths: Vec<String> = kind_posts(&t).into_iter().map(|p| p.path).collect();
    assert_eq!(paths, [format!("{REPO_PATH}/issues/7/comments")]);
}

// ci.rerun --------------------------------------------------------------------------------------

fn rerun_path() -> String {
    format!("{REPO_PATH}/actions/runs/41/rerun-failed-jobs")
}

fn rerun_test() -> (AdapterTest, GitHubWorld, Arc<Mutex<bool>>) {
    let t = AdapterTest::new();
    let w = GitHubWorld::new(&t.server, Some(pull(true)));
    w.lock().runs = vec![run_ended(41, "failure")];
    let starts = Arc::new(Mutex::new(true));
    let st = Arc::clone(&w.state);
    t.server
        .route("GET", &format!("{REPO_PATH}/actions/runs/41"), move |_| {
            Reply::json(200, st.lock().unwrap().runs[0].clone())
        });
    let (st, go) = (Arc::clone(&w.state), Arc::clone(&starts));
    t.server.route("POST", &rerun_path(), move |_| {
        if *go.lock().unwrap() {
            st.lock().unwrap().runs[0] = Run::new(41)
                .status("queued")
                .conclusion(None)
                .attempt(2)
                .json();
        }
        Reply::json(201, json!({}))
    });
    (t, w, starts)
}

#[test]
fn rerun_the_failed_jobs_run_again() {
    let (t, _w, _s) = rerun_test();
    let result = t.act("ci.rerun").field("head", json!(HEAD)).run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert!(has(&result, "attempt 2"));
    assert_eq!(result.json["external_id"], "run-41");
    assert_eq!(t.server.count("POST", &rerun_path()), 1);
}

#[test]
fn rerun_with_an_env_runs_the_failed_jobs_of_the_run_at_the_tip_of_its_branch() {
    let (t, w, _s) = rerun_test();
    let tip = "d".repeat(40);
    // The head of the ticket is green; the push of the deploy made a red run at the tip.
    w.lock().runs = vec![Run::new(41).sha(&tip).conclusion(Some("failure")).json()];
    t.server.json_route(
        "GET",
        &format!("{REPO_PATH}/git/ref/heads/staging"),
        json!({"object": {"sha": tip}}),
        200,
    );
    let config = t.config(json!({"envs": [{"name": "staging", "branch": "staging"}]}));
    let result = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .args(json!({"env": "staging"}))
        .config(config.clone())
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(result.json["external_id"], "run-41");
    assert_eq!(t.server.count("POST", &rerun_path()), 1);

    // No run at the tip, and an env that `envs` does not list.
    w.lock().runs = vec![run_ended(41, "failure")];
    let none = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .args(json!({"env": "staging"}))
        .config(config)
        .run();
    assert_eq!(none.state(), "failed", "{none:?}");
    assert!(
        has(&none, "(the tip of staging), so nothing runs again"),
        "{none:?}"
    );
    let unknown = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .args(json!({"env": "prod"}))
        .run();
    assert_eq!(unknown.state(), "failed", "{unknown:?}");
    assert!(has(&unknown, "needs the env prod in `envs`"), "{unknown:?}");
    assert_eq!(t.server.count("POST", &rerun_path()), 1);
}

#[test]
fn rerun_a_green_or_running_run_needs_nothing() {
    let (t, w, _s) = rerun_test();
    for state in [Run::new(41).json(), run_open(41, "in_progress")] {
        w.lock().runs = vec![state];
        assert_eq!(
            t.act("ci.rerun").field("head", json!(HEAD)).run().state(),
            "confirmed"
        );
    }
    assert!(t.server.calls(Some("POST"), Some(&rerun_path())).is_empty());
}

#[test]
fn rerun_no_run_and_a_rerun_that_does_not_start() {
    let (t, w, starts) = rerun_test();
    w.lock().runs = vec![];
    let result = t.act("ci.rerun").field("head", json!(HEAD)).run();
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "nothing runs again"));
    w.lock().runs = vec![run_ended(41, "failure")];
    *starts.lock().unwrap() = false;
    let result = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .config(t.config(json!({"ci_find_seconds": 1})))
        .run();
    assert_eq!(result.state(), "uncertain", "{result:?}");
}

#[test]
fn rerun_the_reconcile_only_reads() {
    let (t, w, _s) = rerun_test();
    assert_eq!(
        t.act("ci.rerun")
            .field("head", json!(HEAD))
            .reconcile()
            .run()
            .state(),
        "failed"
    );
    w.lock().runs = vec![Run::new(41).conclusion(Some("failure")).attempt(2).json()];
    assert_eq!(
        t.act("ci.rerun")
            .field("head", json!(HEAD))
            .reconcile()
            .run()
            .state(),
        "confirmed"
    );
    assert!(t.server.calls(Some("POST"), Some(&rerun_path())).is_empty());
}

#[test]
fn rerun_an_uncertain_answer_names_the_attempt_and_the_reconcile_reads_it() {
    let (t, w, starts) = rerun_test();
    *starts.lock().unwrap() = false;
    let first = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .config(t.config(json!({"ci_find_seconds": 0.5})))
        .run();
    assert_eq!(first.state(), "uncertain", "{first:?}");
    assert_eq!(first.json["external_id"], "run-41-attempt-1");
    // The reconcile reads the run of the external id, and a new attempt is the rerun.
    w.lock().runs[0] = Run::new(41).conclusion(Some("failure")).attempt(2).json();
    let runs_41 = format!("{REPO_PATH}/actions/runs/41");
    let reads = t.server.count("GET", &runs_41);
    let result = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .field("external_id", json!("run-41-attempt-1"))
        .field("started", json!("2026-11-02T11:00:00Z"))
        .reconcile()
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert!(has(&result, "attempt 2, and the call found attempt 1"));
    let result = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .field("external_id", json!("run-41-attempt-2"))
        .reconcile()
        .run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert_eq!(t.server.count("GET", &runs_41), reads + 2);
    assert!(
        t.server
            .calls(Some("GET"), Some(&format!("{REPO_PATH}/actions/runs")))
            .len()
            <= 1,
        "the reconcile needs no search for the run"
    );
    assert_eq!(t.server.count("POST", &rerun_path()), 1);
}

#[test]
fn rerun_a_rerun_that_a_person_started_by_hand_before_the_call_is_not_this_operation() {
    let (t, w, _s) = rerun_test();
    // The first call ended with no answer, so the reconcile has only the time of the call.
    w.lock().runs = vec![Run::new(41)
        .conclusion(Some("failure"))
        .attempt(2)
        .started_at("2026-11-02T10:30:00Z")
        .json()];
    let result = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .field("external_id", Value::Null)
        .field("started", json!("2026-11-02T11:00:00Z"))
        .reconcile()
        .run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(has(
        &result,
        "before the call at 2026-11-02T11:00:00Z: a person ran it by hand"
    ));
    w.lock().runs = vec![Run::new(41)
        .status("queued")
        .conclusion(None)
        .attempt(3)
        .started_at("2026-11-02T11:00:04Z")
        .json()];
    let result = t
        .act("ci.rerun")
        .field("head", json!(HEAD))
        .field("external_id", Value::Null)
        .field("started", json!("2026-11-02T11:00:00Z"))
        .reconcile()
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert!(has(&result, "after the call"));
    assert!(t.server.calls(Some("POST"), Some(&rerun_path())).is_empty());
}

// The base branch -------------------------------------------------------------------------------

const BASE_TEXT: &str = "# Export the report\n\nThe body.";

#[test]
fn base_ref_gives_the_base_of_a_pull_request() {
    let (mut t, _w) = pr_test();
    t.base_ref = "origin/release/2.0".into();
    let result = t
        .act("pr.open")
        .args(json!({"text": BASE_TEXT}))
        .field("head", json!(HEAD))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(
        t.server
            .calls(Some("POST"), Some(&format!("{REPO_PATH}/pulls")))[0]
            .body["base"],
        "release/2.0"
    );
}

#[test]
fn base_branch_overrides_base_ref() {
    let (t, _w) = pr_test();
    let result = t
        .act("pr.open")
        .args(json!({"text": BASE_TEXT}))
        .field("head", json!(HEAD))
        .config(t.config(json!({"base_branch": "develop"})))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(
        t.server
            .calls(Some("POST"), Some(&format!("{REPO_PATH}/pulls")))[0]
            .body["base"],
        "develop"
    );
}

#[test]
fn git_push_never_pushes_the_base_branch_of_base_ref() {
    let (mut t, _w) = pr_test();
    t.base_ref = "origin/trunk".into();
    let result = t
        .act("git.push")
        .field("branch", json!("trunk"))
        .field("head", json!(HEAD))
        .run();
    assert_eq!(result.code, 2, "{result:?}");
    assert!(has(&result, "the base branch"));
    let result = t
        .act("pr.open")
        .args(json!({"text": BASE_TEXT}))
        .field("branch", json!("trunk"))
        .run();
    assert_eq!(result.code, 2, "{result:?}");
    assert!(t
        .server
        .calls(Some("POST"), Some(&format!("{REPO_PATH}/pulls")))
        .is_empty());
}

// deploy ----------------------------------------------------------------------------------------

fn merges_path() -> String {
    format!("{REPO_PATH}/merges")
}

fn deploy_test() -> (AdapterTest, Arc<Mutex<String>>, Arc<Mutex<Reply>>) {
    let t = AdapterTest::new();
    let status = Arc::new(Mutex::new("diverged".to_string()));
    let s = Arc::clone(&status);
    t.server.route(
        "GET",
        &format!("{REPO_PATH}/compare/staging...{HEAD}"),
        move |_| Reply::json(200, json!({"status": *s.lock().unwrap()})),
    );
    let merge = Arc::new(Mutex::new(Reply::json(201, json!({"sha": "c".repeat(40)}))));
    let m = Arc::clone(&merge);
    t.server
        .route("POST", &merges_path(), move |_| m.lock().unwrap().clone());
    (t, status, merge)
}

fn deploy(t: &AdapterTest, env: &str, reconcile: bool) -> Outcome {
    let config = t.config(json!({"envs": [{"name": "staging", "branch": "staging"},
                                          {"name": "prod", "branch": "main"}]}));
    let call = t
        .act("deploy")
        .args(json!({ "env": env }))
        .field("head", json!(HEAD))
        .config(config);
    if reconcile {
        call.reconcile().run()
    } else {
        call.run()
    }
}

#[test]
fn deploy_201_merges_the_head() {
    let (t, _s, _m) = deploy_test();
    let result = deploy(&t, "staging", false);
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert!(has(&result, "(201)"));
    let post = &t.server.calls(Some("POST"), Some(&merges_path()))[0];
    assert_eq!(
        post.body,
        json!({"base": "staging", "head": HEAD,
               "commit_message": format!("Merge DEMO-12 ({}) into staging", &HEAD[..12])})
    );
}

#[test]
fn deploy_204_means_the_branch_holds_the_head() {
    let (t, _s, m) = deploy_test();
    *m.lock().unwrap() = Reply::empty(204);
    let result = deploy(&t, "staging", false);
    assert_eq!(result.state(), "confirmed");
    assert!(has(&result, "(204)"));
}

#[test]
fn deploy_409_is_a_conflict() {
    let (t, _s, m) = deploy_test();
    *m.lock().unwrap() = Reply::json(409, json!({"message": "Merge conflict"}));
    let result = deploy(&t, "staging", false);
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "conflict"));
    // With no clone, no merge can start: the failure is for the person, as before.
    assert_eq!(result.json.get("conflict"), None, "{result:?}");
    assert!(has(&result, "Merge it by hand"));
}

#[test]
fn deploy_a_branch_that_holds_the_head_and_the_reconcile() {
    let (t, s, _m) = deploy_test();
    assert_eq!(deploy(&t, "staging", true).state(), "failed");
    *s.lock().unwrap() = "behind".into();
    assert_eq!(deploy(&t, "staging", false).state(), "confirmed");
    assert_eq!(deploy(&t, "staging", true).state(), "confirmed");
    assert!(t
        .server
        .calls(Some("POST"), Some(&merges_path()))
        .is_empty());
}

#[test]
fn deploy_an_unknown_env_and_the_base_branch() {
    let (t, _s, _m) = deploy_test();
    let result = deploy(&t, "qa", false);
    assert_eq!(result.state(), "failed");
    assert!(has(&result, "the env qa in `envs`"));
    let result = deploy(&t, "prod", false);
    assert_eq!(result.code, 2, "{result:?}");
    assert!(has(&result, "only into a staging branch"));
    assert!(t
        .server
        .calls(Some("POST"), Some(&merges_path()))
        .is_empty());
}

/// A clone and its bare remote where the head of the ticket and the branch staging change the
/// same lines of app.py, so the head does not merge into staging. The fake GitHub answers 409
/// to the merge, and its compare reads the bare remote.
struct Conflict {
    t: AdapterTest,
    repos: Repos,
    tip: String,
}

/// app.py with the function of staging and the function of the ticket.
const BOTH: &str = "def add(a, b):\n    return a + b\n\n\ndef mul(a, b):\n    return a * b\n\n\ndef sub(a, b):\n    return a - b\n";

/// A file of staging with no conflict.
const NOTES: &str = "Staging notes.\n";

/// The identity of the commits of a session, as the runner gives it to `act` in `git`.
const BOT_NAME: &str = "app[bot]";
const BOT_EMAIL: &str = "7+app[bot]@users.noreply.github.com";

impl Conflict {
    fn new() -> Conflict {
        Conflict::on_staging(&[
            (
                "app.py",
                "def add(a, b):\n    return a + b\n\n\ndef mul(a, b):\n    return a * b\n",
            ),
            ("notes.md", NOTES),
        ])
    }

    /// staging changes only notes.md, so git merges the head with no conflict. The fake GitHub
    /// still answers 409, as GitHub does for some merges that git makes, such as a merge of two
    /// branches that share more than one merge base.
    fn clean() -> Conflict {
        Conflict::on_staging(&[("notes.md", NOTES)])
    }

    /// staging as main with `files`.
    fn on_staging(files: &[(&str, &str)]) -> Conflict {
        let t = AdapterTest::new();
        let repos = Repos::new(&t.path("repos"));
        let remote = repos.remote.display().to_string();
        git(
            &["checkout", "--quiet", "-b", "staging", "main"],
            &repos.clone,
        );
        repos.write(files);
        let tip = repos.commit("the work of staging");
        git(
            &["push", "--quiet", &remote, "staging:refs/heads/staging"],
            &repos.clone,
        );
        git(&["checkout", "--quiet", BRANCH], &repos.clone);
        git(&["branch", "--quiet", "-D", "staging"], &repos.clone);
        // A Vision clone ignores its .vision folder.
        std::fs::write(repos.clone.join(".git/info/exclude"), "/.vision/\n").unwrap();
        t.server.route("POST", &merges_path(), |_| {
            Reply::json(409, json!({"message": "Merge conflict"}))
        });
        let (bare, head) = (repos.remote.clone(), repos.head.clone());
        t.server.route(
            "GET",
            &format!("{REPO_PATH}/compare/staging...{head}"),
            move |_| {
                let tip = git(&["rev-parse", "refs/heads/staging"], &bare);
                let holds = git_output(
                    &["merge-base", "--is-ancestor", &head, "refs/heads/staging"],
                    &bare,
                )
                .status
                .success();
                let status = if tip == head {
                    "identical"
                } else if holds {
                    "behind"
                } else {
                    "diverged"
                };
                Reply::json(200, json!({ "status": status }))
            },
        );
        Conflict { t, repos, tip }
    }

    fn call(&self, verb: &str) -> Outcome {
        let config = self.t.config(json!({
            "git_remote_url": self.repos.remote.display().to_string(),
            "envs": [{"name": "staging", "branch": "staging"}],
        }));
        self.t
            .act(verb)
            .args(json!({"env": "staging"}))
            .config(config)
            .field("clone", json!(self.repos.clone.display().to_string()))
            .field("head", json!(self.repos.head))
            .field("git", json!({"name": BOT_NAME, "email": BOT_EMAIL}))
            .run()
    }

    fn folder(&self) -> std::path::PathBuf {
        self.repos.clone.join(".vision/merge/staging")
    }

    /// Writes app.py in the merge folder, as Merger does. Its sandbox cannot write the git
    /// folder of the worktree, so it neither stages nor commits.
    fn resolve(&self, text: &str) {
        std::fs::write(self.folder().join("app.py"), text).unwrap();
    }

    /// Another ticket lands on staging with `files`, from a clone of its own. Gives the new tip.
    fn lands_on_staging(&self, files: &[(&str, &str)]) -> String {
        let team = self.t.path("team");
        let remote = self.repos.remote.display().to_string();
        let work = team.display().to_string();
        git(
            &["clone", "--quiet", "-b", "staging", &remote, &work],
            &self.repos.clone,
        );
        for (name, text) in files {
            std::fs::write(team.join(name), text).unwrap();
        }
        git(&["add", "-A"], &team);
        git(&["commit", "--quiet", "-m", "another ticket"], &team);
        git(&["push", "--quiet", "origin", "staging"], &team);
        git(&["rev-parse", "HEAD"], &team)
    }

    /// The refs of the resolved merges that wait for a new tip.
    fn resolved_refs(&self) -> String {
        git(
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/vision/resolved",
            ],
            &self.repos.clone,
        )
    }

    /// Commits the merge in the merge folder by hand, as a person can.
    fn commit_by_hand(&self) {
        git(&["add", "app.py"], &self.folder());
        git(&["commit", "--quiet", "--no-edit"], &self.folder());
    }
}

#[test]
fn deploy_a_conflict_starts_the_merge_in_a_worktree_of_the_clone_and_names_it() {
    let c = Conflict::new();
    let result = c.call("deploy");
    assert_eq!(result.state(), "failed", "{result:?}");
    assert_eq!(result.json["conflict"], json!(true), "{result:?}");
    assert!(
        has(
            &result,
            "The merge waits in .vision/merge/staging with a conflict in app.py"
        ),
        "{result:?}"
    );
    let doc = &result.json["documents"][0];
    assert_eq!(doc["name"], "deploy-conflict.md");
    let content = doc["content"].as_str().unwrap();
    for part in [
        c.tip.as_str(),
        c.repos.head.as_str(),
        "- `app.py`",
        "Merge folder: `.vision/merge/staging`",
        "Merge message: `Merge DEMO-12 (",
        "Do not stage or commit",
    ] {
        assert!(content.contains(part), "{part} in:\n{content}");
    }
    // The worktree is at the tip of staging, the merge of the head waits there, and app.py
    // holds the markers.
    let folder = c.folder();
    assert_eq!(git(&["rev-parse", "HEAD"], &folder), c.tip);
    assert_eq!(git(&["rev-parse", "MERGE_HEAD"], &folder), c.repos.head);
    assert!(std::fs::read_to_string(folder.join("app.py"))
        .unwrap()
        .contains("<<<<<<< "));
    assert_eq!(
        git(&["rev-parse", "refs/vision/deploy/staging"], &c.repos.clone),
        c.tip
    );
    // The clone keeps its branch, its head, and its clean work tree.
    assert_eq!(
        git(&["symbolic-ref", "--short", "HEAD"], &c.repos.clone),
        BRANCH
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &c.repos.clone), c.repos.head);
    assert_eq!(git(&["status", "--porcelain"], &c.repos.clone), "");
    assert_no_secret_in_files(&[&c.repos.clone, &c.repos.remote, &c.t.home, &c.t.scratch]);
    // A second deploy starts the merge again in a new worktree, in the place of the old one.
    assert_eq!(c.call("deploy").json["conflict"], json!(true));
    let list = git(&["worktree", "list", "--porcelain"], &c.repos.clone);
    assert_eq!(list.matches("worktree ").count(), 2, "{list}");
}

#[test]
fn deploy_merge_commits_the_resolved_files_and_pushes_the_merge_as_a_fast_forward() {
    let c = Conflict::new();
    assert_eq!(c.call("deploy").json["conflict"], json!(true));
    // Merger only edits the file. A scratch file of its turn stays out of the merge.
    c.resolve(BOTH);
    std::fs::write(c.folder().join("scratch.txt"), "notes of the turn\n").unwrap();
    let result = c.call("deploy.merge");
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let merge = c
        .repos
        .remote_head("staging")
        .expect("staging on the remote");
    assert!(
        has(&result, &format!("pushed the merge {}", &merge[..12])),
        "{result:?}"
    );
    assert_eq!(
        git(
            &["rev-list", "--parents", "-n", "1", &merge],
            &c.repos.remote
        ),
        format!("{merge} {} {}", c.tip, c.repos.head)
    );
    // The commit has the merge message and the identity of the call, and only the files of
    // the merge.
    assert_eq!(
        git(
            &["log", "-1", "--format=%an <%ae>|%cn <%ce>|%s", &merge],
            &c.repos.remote
        ),
        format!(
            "{BOT_NAME} <{BOT_EMAIL}>|{BOT_NAME} <{BOT_EMAIL}>|Merge DEMO-12 ({}) into staging",
            &c.repos.head[..12]
        )
    );
    assert_eq!(
        git(&["show", &format!("{merge}:app.py")], &c.repos.remote),
        BOTH.trim_end()
    );
    assert_eq!(
        git(&["ls-tree", "--name-only", &merge], &c.repos.remote),
        "app.py\nnotes.md"
    );
    assert!(!c.folder().exists());
    assert!(!git(&["worktree", "list"], &c.repos.clone).contains(".vision/merge"));
    assert_no_secret_in_files(&[&c.repos.clone, &c.repos.remote, &c.t.home, &c.t.scratch]);
    // Now staging holds the head: a second call and the reconcile only read.
    assert_eq!(c.call("deploy.merge").state(), "confirmed");
    assert_eq!(c.call("deploy").state(), "confirmed");
}

#[test]
fn deploy_merge_pushes_a_merge_that_a_person_committed_by_hand() {
    let c = Conflict::new();
    assert_eq!(c.call("deploy").json["conflict"], json!(true));
    c.resolve(BOTH);
    c.commit_by_hand();
    let merge = git(&["rev-parse", "HEAD"], &c.folder());
    let result = c.call("deploy.merge");
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(
        c.repos.remote_head("staging").as_deref(),
        Some(merge.as_str())
    );
    assert!(!c.folder().exists());
}

#[test]
fn deploy_merge_refuses_no_merge_a_marker_a_change_with_no_conflict_and_a_branch_that_moved() {
    let c = Conflict::new();
    let none = c.call("deploy.merge");
    assert_eq!(none.state(), "failed", "{none:?}");
    assert!(
        has(&none, "no merge waits in .vision/merge/staging"),
        "{none:?}"
    );
    // A move of the branch takes the merge folder away, so a merge that is gone is a moved
    // branch too: the step of `moved` starts the merge again.
    assert_eq!(none.json["moved"], json!(true), "{none:?}");
    c.call("deploy");
    let marked = std::fs::read_to_string(c.folder().join("app.py")).unwrap();
    // Merger left the markers in the file of the list: nothing is staged or committed.
    let open = c.call("deploy.merge");
    assert_eq!(open.state(), "failed", "{open:?}");
    assert!(
        has(&open, "still holds a conflict marker at app.py:"),
        "{open:?}"
    );
    assert_eq!(open.json.get("moved"), None, "{open:?}");
    assert_eq!(git(&["rev-parse", "MERGE_HEAD"], &c.folder()), c.repos.head);
    assert_eq!(git(&["rev-parse", "HEAD"], &c.folder()), c.tip);
    // Merger resolved the file, but it also changed a file with no conflict.
    c.resolve(BOTH);
    std::fs::write(c.folder().join("notes.md"), "Other notes.\n").unwrap();
    let other = c.call("deploy.merge");
    assert_eq!(other.state(), "failed", "{other:?}");
    assert!(
        has(&other, "changes notes.md, which had no conflict"),
        "{other:?}"
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &c.folder()), c.tip);
    std::fs::write(c.folder().join("notes.md"), NOTES).unwrap();
    // A merge that a person committed by hand with a marker left.
    c.resolve(&marked);
    c.commit_by_hand();
    let result = c.call("deploy.merge");
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(&result, "still holds a conflict marker at app.py:"),
        "{result:?}"
    );
    assert_eq!(
        c.repos.remote_head("staging").as_deref(),
        Some(c.tip.as_str())
    );
    // Another ticket lands on staging after the merge started.
    c.call("deploy");
    c.resolve(BOTH);
    let tree = format!("{}^{{tree}}", c.tip);
    let other = git(
        &["commit-tree", &tree, "-p", &c.tip, "-m", "another ticket"],
        &c.repos.remote,
    );
    git(
        &["update-ref", "refs/heads/staging", &other],
        &c.repos.remote,
    );
    let result = c.call("deploy.merge");
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(has(&result, "staging moved from"), "{result:?}");
    assert_eq!(result.json["moved"], json!(true), "{result:?}");
    assert_eq!(
        c.repos.remote_head("staging").as_deref(),
        Some(other.as_str())
    );
    assert!(!c.folder().exists(), "a merge of an old tip goes away");
}

#[test]
fn deploy_reuses_the_resolved_merge_after_the_branch_moved_and_pushes_it_with_no_turn() {
    let c = Conflict::new();
    assert_eq!(c.call("deploy").json["conflict"], json!(true));
    c.resolve(BOTH);
    let first = c.lands_on_staging(&[("other.md", "Another ticket.\n")]);
    let lost = c.call("deploy.merge");
    assert_eq!(lost.json["moved"], json!(true), "{lost:?}");
    // The new tip changes no file with a conflict, so the conflict is the same one: deploy
    // takes the resolution and pushes the merge.
    let result = c.call("deploy");
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert!(
        has(&result, "with the resolution of the merge"),
        "{result:?}"
    );
    let merge = c.repos.remote_head("staging").unwrap();
    assert_eq!(
        git(
            &["rev-list", "--parents", "-n", "1", &merge],
            &c.repos.remote
        ),
        format!("{merge} {first} {}", c.repos.head)
    );
    assert_eq!(
        git(&["show", &format!("{merge}:app.py")], &c.repos.remote),
        BOTH.trim_end()
    );
    assert_eq!(
        git(&["ls-tree", "--name-only", &merge], &c.repos.remote),
        "app.py\nnotes.md\nother.md"
    );
    // Nothing stays: no merge folder, no ref of the resolution, and no rerere cache, which
    // turns rerere on for each git call in each clone that shares the git folder.
    assert!(!c.folder().exists());
    assert_eq!(c.resolved_refs(), "");
    assert!(!c.repos.clone.join(".git/rr-cache").exists());
    assert_no_secret_in_files(&[&c.repos.clone, &c.repos.remote, &c.t.home, &c.t.scratch]);
}

#[test]
fn deploy_reuses_a_resolution_that_deletes_the_file() {
    let c = Conflict::new();
    assert_eq!(c.call("deploy").json["conflict"], json!(true));
    std::fs::remove_file(c.folder().join("app.py")).unwrap();
    c.lands_on_staging(&[("other.md", "Another ticket.\n")]);
    assert_eq!(c.call("deploy.merge").json["moved"], json!(true));
    let result = c.call("deploy");
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let merge = c.repos.remote_head("staging").unwrap();
    assert_eq!(
        git(&["ls-tree", "--name-only", &merge], &c.repos.remote),
        "notes.md\nother.md"
    );
}

#[test]
fn deploy_gives_a_conflict_that_changed_to_the_agent_again() {
    let c = Conflict::new();
    assert_eq!(c.call("deploy").json["conflict"], json!(true));
    c.resolve(BOTH);
    // The other ticket changes app.py itself, so the old resolution does not hold its work.
    let tip = c.lands_on_staging(&[(
        "app.py",
        "def add(a, b):\n    return a + b\n\n\ndef mul(a, b):\n    return b * a\n",
    )]);
    assert_eq!(c.call("deploy.merge").json["moved"], json!(true));
    let result = c.call("deploy");
    assert_eq!(result.json["conflict"], json!(true), "{result:?}");
    assert!(std::fs::read_to_string(c.folder().join("app.py"))
        .unwrap()
        .contains("<<<<<<< "));
    assert_eq!(
        c.repos.remote_head("staging").as_deref(),
        Some(tip.as_str())
    );
}

#[test]
fn deploy_does_not_reuse_a_merge_by_hand_that_changed_a_file_with_no_conflict() {
    let c = Conflict::new();
    assert_eq!(c.call("deploy").json["conflict"], json!(true));
    c.resolve(BOTH);
    // The conflict files alone would lose this change of the person.
    std::fs::write(c.folder().join("notes.md"), "Notes by hand.\n").unwrap();
    git(&["add", "notes.md"], &c.folder());
    c.commit_by_hand();
    let tip = c.lands_on_staging(&[("other.md", "Another ticket.\n")]);
    assert_eq!(c.call("deploy.merge").json["moved"], json!(true));
    let result = c.call("deploy");
    assert_eq!(result.json["conflict"], json!(true), "{result:?}");
    assert_eq!(
        c.repos.remote_head("staging").as_deref(),
        Some(tip.as_str())
    );
}

#[test]
fn deploy_a_merge_that_github_refuses_and_git_makes_waits_for_a_check_and_deploy_merge_pushes_it() {
    let c = Conflict::clean();
    let result = c.call("deploy");
    // GitHub refused the merge, but git merged each file: the merge waits for the check of an
    // agent, as a conflict does, and the ticket does not stop for the person.
    assert_eq!(result.state(), "failed", "{result:?}");
    assert_eq!(result.json["conflict"], json!(true), "{result:?}");
    assert!(
        has(&result, "git merges it with no conflict")
            && has(&result, "waits in .vision/merge/staging"),
        "{result:?}"
    );
    let doc = &result.json["documents"][0];
    assert_eq!(doc["name"], "deploy-conflict.md");
    let content = doc["content"].as_str().unwrap();
    for part in [
        c.tip.as_str(),
        c.repos.head.as_str(),
        "Merge folder: `.vision/merge/staging`",
        "No file has a conflict",
        "Change no file",
    ] {
        assert!(content.contains(part), "{part} in:\n{content}");
    }
    let folder = c.folder();
    assert_eq!(git(&["rev-parse", "HEAD"], &folder), c.tip);
    assert_eq!(git(&["rev-parse", "MERGE_HEAD"], &folder), c.repos.head);
    // The agent only reads. A scratch file of its turn stays out of the merge.
    std::fs::write(folder.join("scratch.txt"), "notes of the turn\n").unwrap();
    let result = c.call("deploy.merge");
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let merge = c
        .repos
        .remote_head("staging")
        .expect("staging on the remote");
    assert_eq!(
        git(
            &["rev-list", "--parents", "-n", "1", &merge],
            &c.repos.remote
        ),
        format!("{merge} {} {}", c.tip, c.repos.head)
    );
    assert_eq!(
        git(
            &["log", "-1", "--format=%an <%ae>|%s", &merge],
            &c.repos.remote
        ),
        format!(
            "{BOT_NAME} <{BOT_EMAIL}>|Merge DEMO-12 ({}) into staging",
            &c.repos.head[..12]
        )
    );
    assert_eq!(
        git(&["show", &format!("{merge}:app.py")], &c.repos.remote),
        git(
            &["show", &format!("{}:app.py", c.repos.head)],
            &c.repos.clone
        )
    );
    assert_eq!(
        git(&["ls-tree", "--name-only", &merge], &c.repos.remote),
        "app.py\nnotes.md"
    );
    assert!(!c.folder().exists());
}

#[test]
fn deploy_merge_refuses_a_change_in_a_merge_with_no_conflict_and_a_merge_with_no_list() {
    let c = Conflict::clean();
    assert_eq!(c.call("deploy").json["conflict"], json!(true));
    let merged = std::fs::read_to_string(c.folder().join("app.py")).unwrap();
    // git merged app.py with no conflict, so a change of it is not the work of the merge.
    std::fs::write(
        c.folder().join("app.py"),
        "def add(a, b):\n    return b + a\n",
    )
    .unwrap();
    let result = c.call("deploy.merge");
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(&result, "changes app.py, which had no conflict"),
        "{result:?}"
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &c.folder()), c.tip);
    assert_eq!(
        c.repos.remote_head("staging").as_deref(),
        Some(c.tip.as_str())
    );
    // With no list of its files, nothing tells a merge with no conflict from a merge whose list
    // is gone, so deploy.merge commits nothing.
    std::fs::write(c.folder().join("app.py"), merged).unwrap();
    let list = git(
        &["rev-parse", "--git-path", "vision-conflicts"],
        &c.folder(),
    );
    let list = if std::path::Path::new(&list).is_absolute() {
        std::path::PathBuf::from(list)
    } else {
        c.folder().join(list)
    };
    std::fs::remove_file(list).unwrap();
    let result = c.call("deploy.merge");
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        has(&result, "the list of its files with a conflict is gone"),
        "{result:?}"
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &c.folder()), c.tip);
}

#[test]
fn deploy_a_refused_merge_into_a_tip_that_holds_the_head_asks_for_the_step_again() {
    let c = Conflict::clean();
    // Another merge put the head on staging, and the compare of GitHub does not show it yet.
    let tree = format!("{}^{{tree}}", c.repos.head);
    let merged = git(
        &[
            "commit-tree",
            &tree,
            "-p",
            &c.tip,
            "-p",
            &c.repos.head,
            "-m",
            "another merge",
        ],
        &c.repos.clone,
    );
    let remote = c.repos.remote.display().to_string();
    git(
        &[
            "push",
            "--quiet",
            &remote,
            &format!("{merged}:refs/heads/staging"),
        ],
        &c.repos.clone,
    );
    c.t.server.route(
        "GET",
        &format!("{REPO_PATH}/compare/staging...{}", c.repos.head),
        |_| Reply::json(200, json!({"status": "diverged"})),
    );
    let result = c.call("deploy");
    assert_eq!(result.state(), "failed", "{result:?}");
    assert_eq!(result.json.get("conflict"), None, "{result:?}");
    assert!(
        has(
            &result,
            &format!(
                "staging is at {} now, and it holds {} already. Run the step again",
                &merged[..12],
                &c.repos.head[..12]
            )
        ),
        "{result:?}"
    );
    assert!(!c.folder().exists());
}

// env-fix and deploy.fix ------------------------------------------------------------------------

/// A test that only staging has. It fails, so the run at the tip of staging is red.
const RED_TEST: &str = "def test_mul():\n    assert 2 * 3 == 5\n";
const GREEN_TEST: &str = "def test_mul():\n    assert 2 * 3 == 6\n";

/// A clone and its bare remote with a branch staging whose CI is red at its tip, because of a
/// test that another branch brought. The fake GitHub reads the tip of staging from the bare
/// remote and answers a red run at that tip, with the log of its failed job.
struct StagingFix {
    t: AdapterTest,
    repos: Repos,
    tip: String,
    _world: GitHubWorld,
}

impl StagingFix {
    fn new() -> StagingFix {
        let t = AdapterTest::new();
        let repos = Repos::new(&t.path("repos"));
        let remote = repos.remote.display().to_string();
        git(
            &["checkout", "--quiet", "-b", "staging", "main"],
            &repos.clone,
        );
        repos.write(&[("test_mul.py", RED_TEST)]);
        let tip = repos.commit("a test of another branch");
        git(
            &["push", "--quiet", &remote, "staging:refs/heads/staging"],
            &repos.clone,
        );
        git(&["checkout", "--quiet", BRANCH], &repos.clone);
        git(&["branch", "--quiet", "-D", "staging"], &repos.clone);
        // A Vision clone ignores its .vision folder. local.cfg is a generated file of the
        // project that git ignores, and the tests need it.
        std::fs::write(
            repos.clone.join(".git/info/exclude"),
            "/.vision/\nlocal.cfg\n",
        )
        .unwrap();
        std::fs::write(repos.clone.join("local.cfg"), "db = test\n").unwrap();
        let bare = repos.remote.clone();
        t.server.route(
            "GET",
            &format!("{REPO_PATH}/git/ref/heads/staging"),
            move |_| {
                let tip = git(&["rev-parse", "refs/heads/staging"], &bare);
                Reply::json(200, json!({"object": {"sha": tip}}))
            },
        );
        let world = GitHubWorld::new(&t.server, None);
        world.lock().runs = vec![Run::new(41).sha(&tip).conclusion(Some("failure")).json()];
        t.server.json_route(
            "GET",
            &format!("{REPO_PATH}/actions/runs/41/jobs"),
            json!({"total_count": 1, "jobs": [
                {"id": 5, "name": "test", "conclusion": "failure",
                 "steps": [{"name": "Run tests", "conclusion": "failure"}]},
            ]}),
            200,
        );
        let url = t.server.url.clone();
        t.server.route(
            "GET",
            &format!("{REPO_PATH}/actions/jobs/5/logs"),
            move |_| Reply::empty(302).header("Location", &format!("{url}/storage/log-5")),
        );
        t.server.route("GET", "/storage/log-5", |_| {
            Reply::text(200, "FAILED test_mul.py::test_mul - assert 6 == 5\n")
        });
        StagingFix {
            t,
            repos,
            tip,
            _world: world,
        }
    }

    fn config(&self) -> Value {
        self.t.config(json!({
            "git_remote_url": self.repos.remote.display().to_string(),
            "envs": [{"name": "staging", "branch": "staging"}],
        }))
    }

    fn clone_text(&self) -> Value {
        json!(self.repos.clone.display().to_string())
    }

    /// The job env-fix, with `links` in its table.
    fn job(&self, links: Value) -> Outcome {
        self.t
            .job("env-fix")
            .args(json!({"env": "staging"}))
            .config(self.config())
            .field("clone", self.clone_text())
            .field("head", json!(self.repos.head))
            .field("base_ref", json!("main"))
            .field("table", json!({"links": links, "timeout": 900}))
            .secrets(all_secrets())
            .run()
    }

    /// deploy.fix with the text of ci-fix.md.
    fn fix(&self, text: &str) -> Outcome {
        self.t
            .act("deploy.fix")
            .args(json!({"env": "staging", "text": text}))
            .config(self.config())
            .field("clone", self.clone_text())
            .field("head", json!(self.repos.head))
            .field("git", json!({"name": BOT_NAME, "email": BOT_EMAIL}))
            .run()
    }

    fn folder(&self) -> std::path::PathBuf {
        self.repos.clone.join(".vision/fix/staging")
    }

    /// Writes a file in the fix folder, as Builder does. Its sandbox cannot write the git
    /// folder of the worktree, so it neither stages nor commits.
    fn edit(&self, name: &str, text: &str) {
        std::fs::write(self.folder().join(name), text).unwrap();
    }
}

#[test]
fn env_fix_makes_the_fix_folder_at_the_tip_of_the_env_branch_and_says_what_to_do() {
    let f = StagingFix::new();
    let result = f.job(json!(["local.cfg", "app.py", "missing.cfg", "../up.cfg"]));
    assert_eq!(result.code, 0, "{result:?}");
    let doc = &result.json["documents"][0];
    assert_eq!(doc["name"], "env-fix.md");
    let content = doc["content"].as_str().unwrap();
    for part in [
        "# The CI of staging is red at the tip that holds DEMO-12",
        &format!("- Tip of that branch: `{}`", f.tip),
        &format!("- Head of the ticket: `{}`", f.repos.head),
        "- Run: 41 (red, attempt 1): https://github.example/acme/widgets/actions/runs/41",
        "- Fix folder: `.vision/fix/staging`",
        "## Files that the change of DEMO-12 touches\n\n- `app.py`",
        "`local.cfg`",
        "`app.py`: the branch has its own",
        "`missing.cfg`: the clone has none",
        "`../up.cfg`: not a plain relative path",
        "`Fixed in: branch`",
        "`Fixed in: staging`",
        "`Fixed in: none`",
        "do not stage, commit, or push",
    ] {
        assert!(content.contains(part), "{part} in:\n{content}");
    }
    let log = &result.json["documents"][1];
    assert_eq!(log["name"], "ci-log.txt");
    let log = log["content"].as_str().unwrap();
    assert!(log.contains("The run 41 of ci.yml"), "{log}");
    assert!(log.contains("FAILED test_mul.py::test_mul"), "{log}");
    // The worktree is at the tip of staging, with the ignored file of the clone as a link.
    let folder = f.folder();
    assert_eq!(git(&["rev-parse", "HEAD"], &folder), f.tip);
    assert_eq!(
        std::fs::read_to_string(folder.join("test_mul.py")).unwrap(),
        RED_TEST
    );
    assert!(folder
        .join("local.cfg")
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(git(&["status", "--porcelain"], &folder), "");
    assert_eq!(
        git(&["rev-parse", "refs/vision/fix/staging"], &f.repos.clone),
        f.tip
    );
    // The clone keeps its branch, its head, and its clean work tree.
    assert_eq!(
        git(&["symbolic-ref", "--short", "HEAD"], &f.repos.clone),
        BRANCH
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &f.repos.clone), f.repos.head);
    assert_eq!(git(&["status", "--porcelain"], &f.repos.clone), "");
    assert_no_secret_in_files(&[&f.repos.clone, &f.repos.remote, &f.t.home, &f.t.scratch]);
    // A second run makes the folder again, in the place of the old one.
    f.edit("test_mul.py", GREEN_TEST);
    assert_eq!(f.job(json!([])).code, 0);
    assert_eq!(
        std::fs::read_to_string(f.folder().join("test_mul.py")).unwrap(),
        RED_TEST
    );
    let list = git(&["worktree", "list", "--porcelain"], &f.repos.clone);
    assert_eq!(list.matches("worktree ").count(), 2, "{list}");
}

#[test]
fn env_fix_with_a_green_run_at_the_tip_answers_moved_and_leaves_no_fix_folder() {
    let f = StagingFix::new();
    // The red run at the tip gives the folder and the documents of a fix.
    let result = f.job(json!([]));
    assert_eq!(result.code, 0, "{result:?}");
    assert_eq!(result.json["ok"], true);
    assert_eq!(result.json.get("moved"), None, "{result:?}");
    assert!(f.folder().is_dir());
    // The run at the tip is green now, such as after one more try, so nothing is left to fix.
    f._world.lock().runs = vec![Run::new(41).sha(&f.tip).conclusion(Some("success")).json()];
    let result = f.job(json!([]));
    assert_eq!(result.code, 0, "{result:?}");
    assert_eq!(result.json["ok"], true, "{result:?}");
    assert_eq!(result.json["moved"], true, "{result:?}");
    assert_eq!(result.json.get("documents"), None, "{result:?}");
    let detail = result.json["detail"].as_str().unwrap();
    assert!(
        detail.contains("the run 41 at the tip") && detail.contains("of staging is green"),
        "{detail}"
    );
    assert!(!f.folder().exists());
    let list = git(&["worktree", "list", "--porcelain"], &f.repos.clone);
    assert_eq!(list.matches("worktree ").count(), 1, "{list}");
}

#[test]
fn env_fix_with_no_ended_run_and_no_failed_job_at_the_tip_answers_moved() {
    let f = StagingFix::new();
    // Another push moved the tip, and its run 42 has one good job and one job with no end yet.
    f.t.server.json_route(
        "GET",
        &format!("{REPO_PATH}/actions/runs/42/jobs"),
        json!({"total_count": 2, "jobs": [
            {"id": 6, "name": "lint", "conclusion": "success", "steps": []},
            {"id": 7, "name": "test", "conclusion": null, "steps": []},
        ]}),
        200,
    );
    let run = |status: &str| {
        Run::new(42)
            .sha(&f.tip)
            .status(status)
            .conclusion(None)
            .json()
    };
    for (runs, part) in [
        (
            vec![run("queued")],
            "of staging still runs with no failed job",
        ),
        (
            vec![run("in_progress")],
            "of staging still runs with no failed job",
        ),
        // GitHub did not list the run of the push yet.
        (vec![], "of staging has no run of ci.yml yet"),
    ] {
        f._world.lock().runs = runs;
        let result = f.job(json!([]));
        assert_eq!(result.code, 0, "{result:?}");
        assert_eq!(result.json["ok"], true, "{result:?}");
        assert_eq!(result.json["moved"], true, "{result:?}");
        assert_eq!(result.json.get("documents"), None, "{result:?}");
        let detail = result.json["detail"].as_str().unwrap();
        assert!(detail.contains(part), "{detail}");
        assert!(!f.folder().exists());
    }
}

#[test]
fn env_fix_with_a_failed_job_in_a_run_that_still_runs_makes_the_fix_folder() {
    let f = StagingFix::new();
    // The job 5 of the run 41 failed already, so its log says what to fix.
    f._world.lock().runs = vec![Run::new(41)
        .sha(&f.tip)
        .status("in_progress")
        .conclusion(None)
        .json()];
    let result = f.job(json!([]));
    assert_eq!(result.code, 0, "{result:?}");
    assert_eq!(result.json.get("moved"), None, "{result:?}");
    let log = result.json["documents"][1]["content"].as_str().unwrap();
    assert!(log.contains("FAILED test_mul.py::test_mul"), "{log}");
    assert!(f.folder().is_dir());
}

#[test]
fn env_fix_in_one_clone_keeps_the_fix_folder_of_another_clone_of_the_repository() {
    // Two clones can share one git folder: the second is a worktree of the first. git takes a
    // relative path as the end of the path of any worktree of the repository, so a relative
    // `.vision/fix/staging` in the first clone named the folder of the second one.
    let f = StagingFix::new();
    let other = f.t.path("other-clone");
    let other_text = other.display().to_string();
    git(
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            &other_text,
            "HEAD",
        ],
        &f.repos.clone,
    );
    let job = |clone: &std::path::Path| {
        f.t.job("env-fix")
            .args(json!({"env": "staging"}))
            .config(f.config())
            .field("clone", json!(clone.display().to_string()))
            .field("head", json!(f.repos.head))
            .field("base_ref", json!("main"))
            .field("table", json!({"links": [], "timeout": 900}))
            .secrets(all_secrets())
            .run()
    };
    let result = job(&other);
    assert_eq!(result.code, 0, "{result:?}");
    let theirs = other.join(".vision/fix/staging");
    std::fs::write(theirs.join("test_mul.py"), GREEN_TEST).unwrap();
    let result = job(&f.repos.clone);
    assert_eq!(result.code, 0, "{result:?}");
    // Each clone keeps its own folder, and the edit of the other one stays.
    assert_eq!(
        std::fs::read_to_string(theirs.join("test_mul.py")).unwrap(),
        GREEN_TEST
    );
    assert_eq!(git(&["rev-parse", "HEAD"], &f.folder()), f.tip);
    let list = git(&["worktree", "list", "--porcelain"], &f.repos.clone);
    assert_eq!(list.matches("worktree ").count(), 4, "{list}");
    // A second run in the first clone changes only its own folder.
    let result = job(&f.repos.clone);
    assert_eq!(result.code, 0, "{result:?}");
    assert_eq!(
        std::fs::read_to_string(theirs.join("test_mul.py")).unwrap(),
        GREEN_TEST
    );
    let list = git(&["worktree", "list", "--porcelain"], &f.repos.clone);
    assert_eq!(list.matches("worktree ").count(), 4, "{list}");
}

#[test]
fn deploy_fix_commits_the_edits_of_the_fix_folder_and_pushes_them_as_a_fast_forward() {
    let f = StagingFix::new();
    assert_eq!(f.job(json!(["local.cfg"])).code, 0);
    f.edit("test_mul.py", GREEN_TEST);
    let result = f.fix("# Commit: test: the mul test expects 6\n\nFixed in: staging\n");
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let fix = f
        .repos
        .remote_head("staging")
        .expect("staging on the remote");
    assert!(
        has(
            &result,
            &format!("pushed the fix {} to staging", &fix[..12])
        ),
        "{result:?}"
    );
    assert!(has(&result, "test_mul.py"), "{result:?}");
    assert_eq!(
        result.json["external_id"],
        json!(format!("deploy-fix-staging-{fix}"))
    );
    // One commit on the tip, with the first line of the text, the identity of the call, and
    // only the edit: the link to the ignored file stays out.
    assert_eq!(
        git(&["rev-list", "--parents", "-n", "1", &fix], &f.repos.remote),
        format!("{fix} {}", f.tip)
    );
    assert_eq!(
        git(
            &["log", "-1", "--format=%an <%ae>|%s", &fix],
            &f.repos.remote
        ),
        format!("{BOT_NAME} <{BOT_EMAIL}>|test: the mul test expects 6")
    );
    assert_eq!(
        git(&["show", &format!("{fix}:test_mul.py")], &f.repos.remote),
        GREEN_TEST.trim_end()
    );
    assert_eq!(
        git(&["ls-tree", "--name-only", &fix], &f.repos.remote),
        "app.py\ntest_mul.py"
    );
    assert!(!f.folder().exists());
    assert!(!git(&["worktree", "list"], &f.repos.clone).contains(".vision/fix"));
    assert_no_secret_in_files(&[&f.repos.clone, &f.repos.remote, &f.t.home, &f.t.scratch]);

    // The reconcile finds the fix by the commit of the external id.
    f.t.server.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/staging...{fix}"),
        json!({"status": "identical"}),
        200,
    );
    let found =
        f.t.act("deploy.fix")
            .args(json!({"env": "staging", "text": "x"}))
            .config(f.config())
            .field("clone", f.clone_text())
            .field("head", json!(f.repos.head))
            .field("external_id", json!(format!("deploy-fix-staging-{fix}")))
            .reconcile()
            .run();
    assert_eq!(found.state(), "confirmed", "{found:?}");
    let lost =
        f.t.act("deploy.fix")
            .args(json!({"env": "staging", "text": "x"}))
            .config(f.config())
            .field("clone", f.clone_text())
            .field("head", json!(f.repos.head))
            .reconcile()
            .run();
    assert_eq!(lost.state(), "failed", "{lost:?}");
}

#[test]
fn deploy_fix_with_no_message_names_the_ticket_and_the_branch() {
    let f = StagingFix::new();
    assert_eq!(f.job(json!([])).code, 0);
    f.edit("test_mul.py", GREEN_TEST);
    assert_eq!(f.fix("Fixed in: staging\n").state(), "confirmed");
    let fix = f.repos.remote_head("staging").unwrap();
    assert_eq!(
        git(&["log", "-1", "--format=%s", &fix], &f.repos.remote),
        "Fix the CI of staging for DEMO-12"
    );
}

#[test]
fn deploy_fix_refuses_no_folder_no_change_a_marker_a_branch_that_moved_and_the_base_branch() {
    let f = StagingFix::new();
    let none = f.fix("test: fix");
    assert_eq!(none.state(), "failed", "{none:?}");
    assert!(
        has(&none, "no fix waits in .vision/fix/staging"),
        "{none:?}"
    );
    // A move of the branch takes the fix folder away, so a fix that is gone is a moved branch
    // too: the step of `moved` lets the fix start again.
    assert_eq!(none.json["moved"], json!(true), "{none:?}");

    assert_eq!(f.job(json!([])).code, 0);
    let same = f.fix("test: fix");
    assert_eq!(same.state(), "failed", "{same:?}");
    assert!(
        has(&same, "has no change, so nothing goes to staging"),
        "{same:?}"
    );
    assert_eq!(same.json.get("moved"), None, "{same:?}");

    f.edit(
        "test_mul.py",
        "<<<<<<< HEAD\nx = 1\n=======\nx = 2\n>>>>>>> other\n",
    );
    let marker = f.fix("test: fix");
    assert_eq!(marker.state(), "failed", "{marker:?}");
    assert!(
        has(&marker, "conflict marker at test_mul.py:1"),
        "{marker:?}"
    );
    assert_eq!(
        git(&["diff", "--cached", "--name-only"], &f.folder()),
        "",
        "a refused fix leaves nothing staged"
    );

    // Another push lands on staging while the fix waits: no force, and the folder goes.
    f.edit("test_mul.py", GREEN_TEST);
    let remote = f.repos.remote.display().to_string();
    git(
        &["checkout", "--quiet", "-b", "other", &f.tip],
        &f.repos.clone,
    );
    f.repos.write(&[("other.md", "Another push.\n")]);
    let moved_to = f.repos.commit("another push");
    git(
        &["push", "--quiet", &remote, "other:refs/heads/staging"],
        &f.repos.clone,
    );
    git(&["checkout", "--quiet", BRANCH], &f.repos.clone);
    let moved = f.fix("test: fix");
    assert_eq!(moved.state(), "failed", "{moved:?}");
    assert!(has(&moved, "staging moved from"), "{moved:?}");
    assert_eq!(moved.json["moved"], json!(true), "{moved:?}");
    assert_eq!(
        f.repos.remote_head("staging").as_deref(),
        Some(moved_to.as_str())
    );
    assert!(!f.folder().exists());

    // The base branch is never an env branch to fix.
    let config = f.t.config(json!({
        "git_remote_url": remote,
        "envs": [{"name": "prod", "branch": "main"}],
    }));
    let base =
        f.t.act("deploy.fix")
            .args(json!({"env": "prod", "text": "x"}))
            .config(config)
            .field("clone", f.clone_text())
            .field("head", json!(f.repos.head))
            .run();
    assert!(has(&base, "pushes only a staging branch"), "{base:?}");
}

// review.rerequest ------------------------------------------------------------------------------

fn request_path() -> String {
    format!("{REPO_PATH}/pulls/7/requested_reviewers")
}

fn rerequest_test() -> (AdapterTest, GitHubWorld) {
    let t = AdapterTest::new();
    let w = GitHubWorld::new(&t.server, Some(pull(false)));
    w.lock().reviews = vec![
        review(1, "lead", "APPROVED"),
        review(2, "lead", "CHANGES_REQUESTED"),
        review(3, "outsider", "CHANGES_REQUESTED"),
    ];
    let st = Arc::clone(&w.state);
    t.server.route("POST", &request_path(), move |r| {
        let requested: Vec<String> = r.body["reviewers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let pr = Pull {
            draft: false,
            requested,
            ..Pull::default()
        }
        .json();
        st.lock().unwrap().pr = Some(pr.clone());
        Reply::json(201, pr)
    });
    (t, w)
}

#[test]
fn rerequest_it_asks_each_reviewer_who_asked_for_changes_once() {
    let (t, _w) = rerequest_test();
    let result = t.act("review.rerequest").field("pr", json!(7)).run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    // The approver and the other reviewer: a change request of each one stops the ticket.
    assert_eq!(
        t.server.calls(Some("POST"), Some(&request_path()))[0].body,
        json!({"reviewers": ["lead", "outsider"]})
    );
    let again = t.act("review.rerequest").field("pr", json!(7)).run();
    assert_eq!(again.state(), "confirmed");
    assert_eq!(t.server.count("POST", &request_path()), 1);
}

#[test]
fn rerequest_never_asks_an_app_because_an_app_reviews_each_push_by_itself() {
    let (t, w) = rerequest_test();
    w.lock().reviews = vec![
        review(1, "review-bot[bot]", "CHANGES_REQUESTED"),
        review(2, "outsider", "CHANGES_REQUESTED"),
    ];
    let result = t.act("review.rerequest").field("pr", json!(7)).run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(
        t.server.calls(Some("POST"), Some(&request_path()))[0].body,
        json!({"reviewers": ["outsider"]})
    );
    assert!(
        result
            .detail()
            .contains("no request goes to review-bot[bot]"),
        "{}",
        result.detail()
    );

    // Only the app asks for changes: no request at all, and the reconcile agrees.
    {
        let mut s = w.lock();
        s.reviews = vec![review(1, "review-bot[bot]", "CHANGES_REQUESTED")];
        s.pr = Some(pull(false));
    }
    let only = t.act("review.rerequest").field("pr", json!(7)).run();
    assert_eq!(only.state(), "confirmed", "{only:?}");
    assert_eq!(t.server.count("POST", &request_path()), 1);
    assert_eq!(
        t.act("review.rerequest")
            .field("pr", json!(7))
            .reconcile()
            .run()
            .state(),
        "confirmed"
    );
}

#[test]
fn rerequest_no_reviewer_asked_for_changes() {
    let (t, w) = rerequest_test();
    w.lock().reviews = vec![review(1, "lead", "APPROVED")];
    let result = t.act("review.rerequest").field("pr", json!(7)).run();
    assert_eq!(result.state(), "confirmed");
    assert!(t
        .server
        .calls(Some("POST"), Some(&request_path()))
        .is_empty());
}

#[test]
fn rerequest_the_reconcile_only_reads() {
    let (t, w) = rerequest_test();
    assert_eq!(
        t.act("review.rerequest")
            .field("pr", json!(7))
            .reconcile()
            .run()
            .state(),
        "failed"
    );
    // Only the approver is asked again: the other reviewer still waits for a request.
    w.lock().pr = Some(
        Pull {
            draft: false,
            requested: vec!["lead".into()],
            ..Pull::default()
        }
        .json(),
    );
    assert_eq!(
        t.act("review.rerequest")
            .field("pr", json!(7))
            .reconcile()
            .run()
            .state(),
        "failed"
    );
    w.lock().pr = Some(
        Pull {
            draft: false,
            requested: vec!["lead".into(), "outsider".into()],
            ..Pull::default()
        }
        .json(),
    );
    assert_eq!(
        t.act("review.rerequest")
            .field("pr", json!(7))
            .reconcile()
            .run()
            .state(),
        "confirmed"
    );
    assert!(t
        .server
        .calls(Some("POST"), Some(&request_path()))
        .is_empty());
}

// Read verbs ------------------------------------------------------------------------------------

fn reads_test() -> AdapterTest {
    let t = AdapterTest::new();
    t.server.json_route(
        "GET",
        &issue_path(),
        Issue {
            description: adf_doc(&["Make it **work**"]),
            comments: vec![("Sam", "ok")],
            ..Issue::default()
        }
        .json(),
        200,
    );
    t.server.json_route(
        "POST",
        "/rest/api/3/search/jql",
        json!({"issues": [jira_issue("DEMO-3", "Other")], "isLast": true}),
        200,
    );
    let w = GitHubWorld::new(&t.server, Some(pull(false)));
    {
        let mut s = w.lock();
        s.reviews = vec![review(1, "lead", "COMMENTED")];
        s.comments = vec![comment(10, "lead", "Why?")];
        s.runs = vec![run_ended(41, "failure")];
    }
    t.server.json_route(
        "GET",
        &format!("{REPO_PATH}/actions/runs/41"),
        run_ended(41, "failure"),
        200,
    );
    t.server.json_route(
        "GET",
        &format!("{REPO_PATH}/actions/runs/41/jobs"),
        json!({"jobs": []}),
        200,
    );
    t
}

fn doc_of(result: &Outcome) -> (String, String) {
    assert_eq!(result.code, 0, "{result:?}");
    let docs = result.json["documents"].as_array().unwrap();
    assert_eq!(docs.len(), 1);
    (
        docs[0]["name"].as_str().unwrap().to_string(),
        docs[0]["content"].as_str().unwrap().to_string(),
    )
}

#[test]
fn read_jira_issue() {
    let t = reads_test();
    let (name, content) = doc_of(&t.act("jira.issue").read().run());
    assert_eq!(name, "issue-DEMO-12.json");
    let data: Value = serde_json::from_str(&content).unwrap();
    assert_eq!(
        data["issue"]["untrusted"]["description"],
        "Make it \\*\\*work\\*\\*"
    );
    assert_eq!(data["issue"]["untrusted"]["comments"][0]["text"], "ok");
    let result = t
        .act("jira.issue")
        .args(json!({"key": "DEMO-1/../x"}))
        .read()
        .run();
    assert_eq!(result.code, 1);
}

/// The first bytes of a PNG and of a JPEG: the part that the check of the kind reads.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF\0";

fn attachment(id: &str, name: &str, mime: &str, size: usize) -> Value {
    json!({"id": id, "filename": name, "mimeType": mime, "size": size,
           "created": "2026-12-08T11:56:11.434-0800"})
}

/// The issue with a screenshot, a text file, an image that is too large, and a photo that is a
/// JPEG although Jira says image/png. Only the two images have content. Jira sends the content
/// of an attachment itself only with `redirect=false`. Else it sends a redirect to its media host.
fn attachments_test() -> AdapterTest {
    let t = AdapterTest::new();
    t.server.json_route(
        "GET",
        &issue_path(),
        Issue {
            attachments: vec![
                attachment("10001", "Screenshot 1.png", "image/png", PNG.len()),
                attachment("10002", "notes.txt", "text/plain", 5),
                attachment("10003", "huge.png", "image/png", 5 * 1024 * 1024),
                attachment("10004", "photo.png", "image/png", JPEG.len()),
            ],
            ..Issue::default()
        }
        .json(),
        200,
    );
    for (id, bytes) in [("10001", PNG), ("10004", JPEG)] {
        t.server.route(
            "GET",
            &format!("/rest/api/3/attachment/content/{id}"),
            move |r| {
                if r.query.get("redirect").map(String::as_str) == Some("false") {
                    Reply::bytes(200, "image/png", bytes)
                } else {
                    Reply::empty(303).header("Location", "https://media.example/file")
                }
            },
        );
    }
    t
}

fn images_of(result: &Outcome) -> Vec<(String, Vec<u8>)> {
    assert_eq!(result.code, 0, "{result:?}");
    result.json["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            assert!(d.get("content").is_none(), "an image has no text: {d}");
            let bytes = vision::util::base64::decode(d["base64"].as_str().unwrap()).unwrap();
            (d["name"].as_str().unwrap().to_string(), bytes)
        })
        .collect()
}

#[test]
fn the_issue_lists_its_attachments() {
    let t = attachments_test();
    let (_, content) = doc_of(&t.act("jira.issue").read().run());
    let data: Value = serde_json::from_str(&content).unwrap();
    let attachments = &data["issue"]["untrusted"]["attachments"];
    assert_eq!(attachments.as_array().unwrap().len(), 4, "{attachments}");
    assert_eq!(
        attachments[0],
        json!({"id": "10001", "name": "Screenshot 1.png", "type": "image/png",
               "size": PNG.len(), "created": "2026-12-08T11:56:11.434-0800"})
    );
    assert_eq!(attachments[1]["name"], "notes.txt");
}

#[test]
fn read_tracker_attachments() {
    let t = attachments_test();
    let result = t.act("tracker.attachments").read().run();
    assert_eq!(
        images_of(&result),
        [
            ("attachment-10001.png".to_string(), PNG.to_vec()),
            ("attachment-10004.jpg".to_string(), JPEG.to_vec()),
        ],
        "the bytes give the kind, not the type of Jira"
    );
    let detail = result.json["detail"].as_str().unwrap();
    assert!(detail.contains("huge.png"), "{detail}");
    for id in ["10002", "10003"] {
        let path = format!("/rest/api/3/attachment/content/{id}");
        assert_eq!(
            t.server.count("GET", &path),
            0,
            "{id} is not an image to fetch"
        );
    }

    // args.ids names the images that the ticket folder lacks. An id that the issue does not
    // have gets no call.
    let t = attachments_test();
    let result = t
        .act("tracker.attachments")
        .args(json!({"ids": ["10004", "99"]}))
        .read()
        .run();
    assert_eq!(
        images_of(&result),
        [("attachment-10004.jpg".to_string(), JPEG.to_vec())]
    );
    assert_eq!(
        t.server
            .count("GET", "/rest/api/3/attachment/content/10001"),
        0
    );
    let bad = t
        .act("tracker.attachments")
        .args(json!({"ids": "10001"}))
        .read()
        .run();
    assert_eq!(bad.code, 1, "{bad:?}");
    assert!(bad.stderr.contains("args.ids"), "{bad:?}");
}

#[test]
fn an_attachment_that_is_no_image_gives_no_document() {
    let t = AdapterTest::new();
    t.server.json_route(
        "GET",
        &issue_path(),
        Issue {
            attachments: vec![attachment("10001", "fake.png", "image/png", 4)],
            ..Issue::default()
        }
        .json(),
        200,
    );
    t.server
        .route("GET", "/rest/api/3/attachment/content/10001", |_| {
            Reply::bytes(200, "image/png", b"<svg")
        });
    let result = t.act("tracker.attachments").read().run();
    assert!(images_of(&result).is_empty());
    let detail = result.json["detail"].as_str().unwrap();
    assert!(detail.contains("fake.png"), "{detail}");
}

#[test]
fn read_jira_search() {
    let t = reads_test();
    let (name, content) = doc_of(
        &t.act("jira.search")
            .args(json!({"jql": "project = DEMO", "limit": 500}))
            .read()
            .run(),
    );
    assert_eq!(name, "jira-search.json");
    let data: Value = serde_json::from_str(&content).unwrap();
    assert_eq!(data["issues"]["untrusted"][0]["key"], "DEMO-3");
    let body = &t.server.calls(Some("POST"), Some("/rest/api/3/search/jql"))[0].body;
    assert_eq!(
        (&body["jql"], &body["maxResults"]),
        (&json!("project = DEMO"), &json!(50))
    );
    assert_eq!(t.act("jira.search").args(json!({})).read().run().code, 1);
}

#[test]
fn read_github_pr() {
    let t = reads_test();
    let (name, content) = doc_of(&t.act("github.pr").read().field("pr", json!(7)).run());
    assert_eq!(name, "pr-7.json");
    let data: Value = serde_json::from_str(&content).unwrap();
    assert_eq!(data["pr"]["number"], 7);
    assert_eq!(data["review_state"], "comments");
    assert_eq!(data["untrusted"]["threads"][0][0]["text"], "Why?");
}

#[test]
fn read_ci_log() {
    let t = reads_test();
    let (name, content) = doc_of(&t.act("ci.log").read().field("head", json!(HEAD)).run());
    assert_eq!(name, format!("ci-log-{}.txt", &HEAD[..12]));
    assert!(content.contains("The run 41 of ci.yml"), "{content}");
    let (name, _content) = doc_of(
        &t.act("ci.log")
            .args(json!({"run": 41}))
            .read()
            .field("head", json!(HEAD))
            .run(),
    );
    assert_eq!(name, "ci-log-41.txt");
}

#[test]
fn read_review_read_gives_the_first_review_of_a_login_after_a_time() {
    let t = AdapterTest::new();
    let w = GitHubWorld::new(&t.server, Some(pull(false)));
    {
        let mut s = w.lock();
        let at = |r: Value, when: &str| {
            let mut r = r;
            r["submitted_at"] = json!(when);
            r["commit_id"] = json!(HEAD);
            r
        };
        s.reviews = vec![
            at(
                review(1, "review-bot[bot]", "COMMENTED"),
                "2026-11-02T09:00:00Z",
            ),
            at(review(2, "lead", "COMMENTED"), "2026-11-02T11:00:00Z"),
            at(
                review(4, "review-bot[bot]", "COMMENTED"),
                "2026-11-02T13:00:00Z",
            ),
            at(
                review(3, "review-bot[bot]", "COMMENTED"),
                "2026-11-02T12:00:00Z",
            ),
        ];
        let mut first = comment_at(
            30,
            "review-bot[bot]",
            "**[P1] A nil user**\n\nMore.",
            None,
            "app/a.rb",
            Some(12),
        );
        first["pull_request_review_id"] = json!(3);
        first["html_url"] = json!("https://github.example/acme/widgets/pull/7#discussion_r30");
        let mut reply = comment_at(31, "lead", "agreed", Some(30), "app/a.rb", Some(12));
        reply["pull_request_review_id"] = json!(3);
        let mut other = comment_at(
            40,
            "review-bot[bot]",
            "**[P0] Old**",
            None,
            "app/b.rb",
            Some(1),
        );
        other["pull_request_review_id"] = json!(1);
        s.comments = vec![first, reply, other];
    }
    let read = |after: &str| {
        t.act("review.read")
            .args(json!({"reviewer": "review-bot[bot]", "after": after}))
            .read()
            .field("pr", json!(7))
            .run()
    };
    let (name, content) = doc_of(&read("2026-11-02T10:00:00Z"));
    assert_eq!(name, "review.json");
    let data: Value = serde_json::from_str(&content).unwrap();
    assert_eq!(
        data["review"]["id"], 3,
        "the first one after the time: {data}"
    );
    assert_eq!(data["review"]["submitted_at"], "2026-11-02T12:00:00Z");
    let comments = data["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 1, "a reply and another review are left out");
    assert_eq!(comments[0]["path"], "app/a.rb");
    assert_eq!(comments[0]["line"], 12);
    assert_eq!(comments[0]["untrusted"], "**[P1] A nil user**\n\nMore.");
    assert!(comments[0]["url"]
        .as_str()
        .unwrap()
        .ends_with("discussion_r30"));
    let (_, none) = doc_of(&read("2026-11-02T14:00:00Z"));
    let none: Value = serde_json::from_str(&none).unwrap();
    assert_eq!(none["review"], Value::Null);
    let bad = t
        .act("review.read")
        .args(json!({"reviewer": "review-bot[bot]", "after": "yesterday"}))
        .read()
        .run();
    assert_eq!(bad.code, 1);
    assert!(bad.stderr.contains("args.after"), "{bad:?}");
}

#[test]
fn read_an_unknown_read_verb() {
    let t = reads_test();
    let result = t.act("jira.delete").read().run();
    assert_eq!(result.code, 1);
    assert!(result.stderr.contains("has no read verb"), "{result:?}");
}

#[test]
fn an_unknown_verb_fails() {
    let t = AdapterTest::new();
    let result = t.act("pr.merge").run();
    assert_eq!(result.code, 1);
    assert!(
        result.stderr.contains("has no verb 'pr.merge'"),
        "{result:?}"
    );
}

// review.resolve and review.minimize ------------------------------------------------------------

/// A world with the pull request #7 of the branch of the ticket, and comments of bots and of
/// people: an inline thread of a bot with a reply of the bot of Vision (10, 11), an inline
/// comment of a person (20), a thread of a bot of `bot_logins` with a reply of a person (30,
/// 31), a review of a bot (40), a conversation comment of a bot (60), and one of a person (61).
fn settle_test() -> (AdapterTest, Arc<Mutex<World>>) {
    let t = AdapterTest::new();
    let repos = Repos::new(&t.path("repos"));
    git(
        &[
            "push",
            "--quiet",
            repos.remote.to_str().unwrap(),
            &format!("{BRANCH}:refs/heads/{BRANCH}"),
        ],
        &repos.clone,
    );
    let mut world = World::new(
        &repos.remote,
        Some(secret("JIRA_TOKEN")),
        Some(secret("FORGE_TOKEN")),
        Some("bot@example.invalid"),
    );
    assert_eq!(world.open_pull(BRANCH), 7);
    let control = |world: &mut World, action: &str, body: Value| {
        let reply = world.control(action, body.as_object().unwrap());
        assert_eq!(reply.status, 201, "{action} {body}");
    };
    for (id, login, root) in [
        (10, "review-bot[bot]", None),
        (11, "vision-bot", Some(10)),
        (20, "lead", None),
        (30, "checker", None),
        (31, "lead", Some(30)),
    ] {
        let mut body = json!({"number": 7, "id": id, "login": login, "body": format!("Comment {id}"),
                              "path": "app.py", "line": 3});
        if let Some(root) = root {
            body["in_reply_to"] = json!(root);
        }
        control(&mut world, "comment", body);
    }
    control(
        &mut world,
        "review",
        json!({"number": 7, "id": 40, "login": "review-bot[bot]", "state": "COMMENTED", "body": "Two findings."}),
    );
    for (id, login) in [(60, "review-bot[bot]"), (61, "lead")] {
        control(
            &mut world,
            "issue_comment",
            json!({"number": 7, "id": id, "login": login, "body": format!("Note {id}")}),
        );
    }
    let world = Arc::new(Mutex::new(world));
    install(&t.server, Arc::clone(&world));
    (t, world)
}

/// The rows of the Shepherd: each one settles its comment but 12, which has no `settle`.
fn settle_verdicts() -> String {
    json!([
        {"comment_id": 10, "kind": "inline", "verdict": "valid", "reply": "Fixed.", "settle": true},
        {"comment_id": 20, "kind": "inline", "verdict": "valid", "reply": "Fixed.", "settle": true},
        {"comment_id": 30, "kind": "inline", "verdict": "already-done", "reply": "Done.", "settle": "outdated"},
        {"comment_id": 40, "kind": "review", "verdict": "valid", "reply": "Both fixed.", "settle": "resolved"},
        {"comment_id": 60, "kind": "conversation", "verdict": "valid", "reply": "Fixed.", "settle": true},
        {"comment_id": 61, "kind": "conversation", "verdict": "question", "reply": "Which one?", "settle": true},
        {"comment_id": 12, "verdict": "incorrect", "reply": "No."},
    ])
    .to_string()
}

/// The GraphQL mutations that the world got, oldest first.
fn mutations(world: &Arc<Mutex<World>>) -> Vec<Value> {
    world
        .lock()
        .unwrap()
        .log
        .iter()
        .filter(|e| {
            e["path"] == "/graphql"
                && e["body"]["query"]
                    .as_str()
                    .is_some_and(|q| q.starts_with("mutation"))
        })
        .cloned()
        .collect()
}

fn settle_call(t: &AdapterTest, verb: &str, reconcile: bool) -> Outcome {
    let call = t
        .act(verb)
        .args(json!({ "verdicts": settle_verdicts() }))
        .field("pr", json!(7))
        .config(t.config(json!({"bot_logins": ["Checker"]})));
    if reconcile {
        call.reconcile().run()
    } else {
        call.run()
    }
}

#[test]
fn resolve_resolves_only_the_threads_of_bots() {
    let (t, world) = settle_test();
    let result = settle_call(&t, "review.resolve", false);
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let detail = result.detail();
    assert!(
        detail.starts_with(
            "on #7: resolved the threads of [10], and skipped [], which are resolved already"
        ),
        "{detail}"
    );
    assert!(
        detail.contains("Refused, because only a thread or a comment of a bot is touched: the thread of 20: its author lead is not a bot; the thread of 30: lead wrote in it and is not a bot"),
        "a reply of a person keeps the thread of a bot open: {detail}"
    );
    assert_eq!(
        world.lock().unwrap().resolved,
        BTreeSet::from([10]),
        "the reply of the bot of Vision in its thread does not stop it"
    );
    let calls = mutations(&world);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["body"]["variables"], json!({"id": "PRRT_10"}));
    assert_eq!(calls[0]["auth"], "forge");
    // A second run resolves nothing again.
    let again = settle_call(&t, "review.resolve", false);
    assert_eq!(again.state(), "confirmed", "{again:?}");
    assert!(again.detail().contains("skipped [10]"), "{again:?}");
    assert_eq!(mutations(&world).len(), 1);
}

#[test]
fn resolve_the_reconcile_only_reads() {
    let (t, world) = settle_test();
    let before = settle_call(&t, "review.resolve", true);
    assert_eq!(before.state(), "failed", "{before:?}");
    assert!(
        before
            .detail()
            .contains("open threads of the comments [10]"),
        "{before:?}"
    );
    assert!(mutations(&world).is_empty(), "a reconcile only reads");
    settle_call(&t, "review.resolve", false);
    let after = settle_call(&t, "review.resolve", true);
    assert_eq!(after.state(), "confirmed", "{after:?}");
    assert!(
        after
            .detail()
            .starts_with("each settled bot thread on #7 is resolved"),
        "{after:?}"
    );
    assert_eq!(mutations(&world).len(), 1);
}

#[test]
fn resolve_a_missing_inline_comment_is_failed_after_the_others() {
    let (t, world) = settle_test();
    let verdicts = json!([
        {"comment_id": 10, "kind": "inline", "verdict": "valid", "settle": true},
        {"comment_id": 99, "kind": "inline", "verdict": "valid", "settle": true},
        {"comment_id": 98, "verdict": "valid", "settle": true},
    ])
    .to_string();
    let result = t
        .act("review.resolve")
        .args(json!({ "verdicts": verdicts }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        result.detail().contains("resolved the threads of [10]")
            && result
                .detail()
                .contains("has no review thread of the comments [99]"),
        "a row with no kind and no inline comment is left out: {result:?}"
    );
    assert_eq!(world.lock().unwrap().resolved, BTreeSet::from([10]));
}

#[test]
fn minimize_hides_only_the_comments_of_bots_with_their_classifier() {
    let (t, world) = settle_test();
    let result = settle_call(&t, "review.minimize", false);
    assert_eq!(result.state(), "confirmed", "{result:?}");
    let detail = result.detail();
    assert!(
        detail.starts_with(
            "on #7: hid the comments [10, 30, 40, 60], and skipped [], which are hidden already"
        ),
        "{detail}"
    );
    assert!(
        detail.contains("Refused, because only a thread or a comment of a bot is touched: the inline 20: its author lead is not a bot; the conversation 61: its author lead is not a bot"),
        "{detail}"
    );
    let hidden = world.lock().unwrap().minimized.clone();
    assert_eq!(
        hidden,
        BTreeMap::from([
            ("PRRC_10".to_string(), "resolved".to_string()),
            ("PRRC_30".to_string(), "outdated".to_string()),
            ("PRR_40".to_string(), "resolved".to_string()),
            ("IC_60".to_string(), "resolved".to_string()),
        ]),
        "a login of bot_logins counts as a bot, in any case"
    );
    assert!(mutations(&world).iter().all(|m| m["auth"] == "forge"));
    let again = settle_call(&t, "review.minimize", false);
    assert_eq!(again.state(), "confirmed", "{again:?}");
    assert!(
        again.detail().contains("skipped [10, 30, 40, 60]"),
        "{again:?}"
    );
    assert_eq!(mutations(&world).len(), 4);
}

#[test]
fn minimize_the_reconcile_only_reads_and_a_bot_needs_its_name() {
    let (t, world) = settle_test();
    let before = settle_call(&t, "review.minimize", true);
    assert_eq!(before.state(), "failed", "{before:?}");
    assert!(
        before
            .detail()
            .contains("still shows the comments [10, 30, 40, 60]"),
        "{before:?}"
    );
    assert!(mutations(&world).is_empty());
    settle_call(&t, "review.minimize", false);
    let after = settle_call(&t, "review.minimize", true);
    assert_eq!(after.state(), "confirmed", "{after:?}");
    // With no bot_logins, the login checker is a person.
    let (t, world) = settle_test();
    let result = t
        .act("review.minimize")
        .args(json!({ "verdicts": settle_verdicts() }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert!(
        result
            .detail()
            .contains("the inline 30: its author checker is not a bot"),
        "{result:?}"
    );
    assert!(!world.lock().unwrap().minimized.contains_key("PRRC_30"));
}

#[test]
fn minimize_a_query_with_no_answer_runs_once_more() {
    // The first query asks which comments are hidden. One late answer to it failed the verb
    // before its first write, and the ticket waited for the person.
    let (t, world) = settle_test();
    let late = Reply::json(200, json!({})).delayed(std::time::Duration::from_millis(2500));
    t.server.once("POST", "/graphql", late);
    let result = t
        .act("review.minimize")
        .args(json!({ "verdicts": settle_verdicts() }))
        .field("pr", json!(7))
        .config(t.config(json!({"bot_logins": ["Checker"], "http_timeout": 2})))
        .run();
    assert_eq!(result.state(), "confirmed", "{result:?}");
    assert_eq!(mutations(&world).len(), 4, "each write runs one time");
}

#[test]
fn a_write_with_no_answer_never_runs_again() {
    // The server can have done the write, so only the reconcile finds out.
    let faults = [
        Reply::json(503, json!({"message": "Server Error"})),
        Reply::json(200, json!({})).cut(Cut::Answer),
        Reply::json(200, json!({"a": 1})).cut(Cut::Body),
    ];
    for fault in faults {
        // A mutation of GraphQL.
        let (t, world) = settle_test();
        let broken = fault.clone();
        t.server.route("POST", "/graphql", move |record| {
            let query = record.body["query"].as_str().unwrap();
            if query.starts_with("mutation") {
                return broken.clone();
            }
            world.lock().unwrap().handle(record, "forge").unwrap()
        });
        let result = settle_call(&t, "review.minimize", false);
        assert_ne!(result.state(), "confirmed", "{fault:?}: {result:?}");
        let writes = t.server.calls(Some("POST"), Some("/graphql"));
        let writes = writes
            .iter()
            .filter(|r| r.body["query"].as_str().unwrap().starts_with("mutation"));
        assert_eq!(writes.count(), 1, "{fault:?}");

        // A POST of REST.
        let (t, _w, verdicts) = reply_test();
        let path = format!("{REPO_PATH}/pulls/7/comments/10/replies");
        t.server.once("POST", &path, fault.clone());
        let result = t
            .act("review.reply")
            .args(json!({ "verdicts": verdicts }))
            .field("pr", json!(7))
            .run();
        assert_ne!(result.state(), "confirmed", "{fault:?}: {result:?}");
        assert_eq!(t.server.count("POST", &path), 1, "{fault:?}");

        // A PUT.
        let (t, _d) = describe_test();
        t.server.once("PUT", &issue_path(), fault.clone());
        let result = t
            .act("tracker.describe")
            .args(json!({"text": NEW, "seen": issue_json("The old text")}))
            .run();
        assert_ne!(result.state(), "confirmed", "{fault:?}: {result:?}");
        assert_eq!(t.server.count("PUT", &issue_path()), 1, "{fault:?}");
    }
}

#[test]
fn settle_rows_and_missing_comments_are_named() {
    let (t, _world) = settle_test();
    let bad = json!([{"comment_id": 10, "settle": "later"}]).to_string();
    for verb in ["review.resolve", "review.minimize"] {
        let result = t
            .act(verb)
            .args(json!({ "verdicts": bad }))
            .field("pr", json!(7))
            .run();
        assert_eq!(result.state(), "failed", "{verb}: {result:?}");
        assert!(
            result
                .detail()
                .contains("row 1 of verdicts.json has settle 'later': use true"),
            "{verb}: {result:?}"
        );
        let none = t.act(verb).field("pr", json!(7)).run();
        assert_eq!(none.state(), "failed");
        assert!(
            none.detail()
                .contains(&format!("{verb} needs args.verdicts")),
            "{none:?}"
        );
    }
    let missing = json!([
        {"comment_id": 60, "settle": true},
        {"comment_id": 99, "settle": true},
    ])
    .to_string();
    let result = t
        .act("review.minimize")
        .args(json!({ "verdicts": missing }))
        .field("pr", json!(7))
        .run();
    assert_eq!(result.state(), "failed", "{result:?}");
    assert!(
        result.detail().contains("hid the comments [60]")
            && result.detail().contains("has no comment [99]"),
        "{result:?}"
    );
}
