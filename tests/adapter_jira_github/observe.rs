//! observe: the queue, and one ticket with each review state and each CI state.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::fixtures::{
    adf_doc, comment, issue_comment, jira_issue, pull, reply, review, review_with, run, run_ended,
    run_open, GitHubWorld, Issue, Pull, Run, HEAD, OTHER, REPO_PATH,
};
use crate::jira_github_support::{
    secret, secrets_without, AdapterTest, Cut, Outcome, Reply, BRANCH, KEY,
};

const SEARCH: &str = "/rest/api/3/search/jql";

fn queue_test() -> AdapterTest {
    let t = AdapterTest::new();
    t.server.queue(
        "POST",
        SEARCH,
        vec![
            Reply::json(
                200,
                json!({"issues": [jira_issue("DEMO-1", "Free one"), jira_issue("DEMO-2", "Has a branch")],
                       "nextPageToken": "page-2"}),
            ),
            Reply::json(
                200,
                json!({"issues": [jira_issue("DEMO-3", "Has a pull request")], "isLast": true}),
            ),
        ],
    );
    t.server.json_route(
        "GET",
        &format!("{REPO_PATH}/branches"),
        json!([{"name": "main"}, {"name": "feature/demo-2-export"}, {"name": "vision/DEMO-12"}]),
        200,
    );
    t.server.json_route(
        "GET",
        &format!("{REPO_PATH}/pulls"),
        json!([{"number": 4, "title": "DEMO-3: add the export", "head": {"ref": "export"}}]),
        200,
    );
    t
}

#[test]
fn queue_eligible_and_not_eligible_issues() {
    let t = queue_test();
    let result = t.observe(json!({"what": "queue"}));
    assert_eq!(result.code, 0, "{result:?}");
    let tickets = result.json["tickets"].as_array().unwrap();
    let keys: Vec<&str> = tickets.iter().map(|t| t["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["DEMO-1", "DEMO-2", "DEMO-3"]);
    assert_eq!(
        tickets[0],
        json!({"key": "DEMO-1", "title": "Free one", "status": "To Do", "eligible": true, "reason": ""})
    );
    assert_eq!(tickets[1]["eligible"], false);
    assert!(tickets[1]["reason"]
        .as_str()
        .unwrap()
        .contains("the branch feature/demo-2-export already has DEMO-2"));
    assert_eq!(tickets[2]["eligible"], false);
    assert!(tickets[2]["reason"]
        .as_str()
        .unwrap()
        .contains("the pull request #4 already has DEMO-3"));
    // A ticket that is in progress outside Vision names its branch, and its open pull request
    // when it has one: the branch of the pull request wins.
    assert_eq!(tickets[1]["branch"], "feature/demo-2-export");
    assert_eq!(tickets[1].get("pr"), None);
    assert_eq!(
        (&tickets[2]["branch"], &tickets[2]["pr"]),
        (&json!("export"), &json!(4))
    );
    // vision/DEMO-12 does not hold DEMO-1: a key matches only as a whole.
    let searches = t.server.calls(Some("POST"), Some(SEARCH));
    assert_eq!(searches.len(), 2);
    assert_eq!(
        searches[0].body["jql"],
        "project = DEMO AND status = \"To Do\""
    );
    assert_eq!(searches[0].body["fields"], json!(["summary", "status"]));
    assert!(searches[0].body.get("nextPageToken").is_none());
    assert_eq!(searches[1].body["nextPageToken"], "page-2");
    let auth = &searches[0].headers["authorization"];
    assert!(auth.starts_with("Basic "), "{auth}");
    let gh = &t
        .server
        .calls(Some("GET"), Some(&format!("{REPO_PATH}/branches")))[0]
        .headers;
    assert_eq!(
        gh["authorization"],
        format!("Bearer {}", secret("FORGE_TOKEN"))
    );
    assert_eq!(gh["accept"], "application/vnd.github+json");
    assert_eq!(gh["x-github-api-version"], "2022-11-28");
    assert_eq!(
        t.server
            .calls(Some("GET"), Some(&format!("{REPO_PATH}/pulls")))[0]
            .query["state"],
        "open"
    );
}

#[test]
fn queue_a_missing_key_and_a_missing_secret_are_named() {
    let t = queue_test();
    let result =
        t.observe(json!({"what": "queue", "config": t.config(json!({"queue_jql": null}))}));
    assert_eq!(result.code, 1);
    assert!(result.stderr.contains("queue_jql"), "{result:?}");
    let result = t.observe_with(json!({"what": "queue"}), &secrets_without(&["JIRA_TOKEN"]));
    assert_eq!(result.code, 1);
    assert!(result.stderr.contains("JIRA_TOKEN"), "{result:?}");
    assert!(
        t.server.calls(None, None).is_empty(),
        "nothing is called without the secret"
    );
}

#[test]
fn queue_a_token_never_travels_in_clear_text() {
    let t = queue_test();
    let result = t.observe(json!({"what": "queue",
        "config": t.config(json!({"jira_url": "http://example.atlassian.net"}))}));
    assert_eq!(result.code, 1);
    assert!(result.stderr.contains("jira_url"), "{result:?}");
    assert!(result.stderr.contains("https://"), "{result:?}");
}

fn ticket_test() -> (AdapterTest, GitHubWorld) {
    let t = AdapterTest::new();
    let description = json!({"type": "doc", "version": 1, "content": [
        {"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": "Goal"}]},
        {"type": "paragraph", "content": [{"type": "text", "text": "Export "},
                                          {"type": "text", "text": "fast", "marks": [{"type": "strong"}]}]},
    ]});
    let issue = Issue {
        description,
        status: "In Progress",
        comments: vec![("Sam", "Please keep CSV")],
        parent: Some("DEMO-1"),
        ..Issue::default()
    }
    .json();
    t.server
        .json_route("GET", &format!("/rest/api/3/issue/{KEY}"), issue, 200);
    t.server.json_route(
        "GET",
        "/rest/api/3/issue/DEMO-1",
        json!({"key": "DEMO-1", "fields": {"summary": "Reports", "description": adf_doc(&["The epic"])}}),
        200,
    );
    let world = GitHubWorld::new(&t.server, Some(pull(true)));
    (t, world)
}

fn observe_ticket(t: &AdapterTest, pr: Value, config: Value) -> Value {
    let result = t.observe(
        json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": pr,
                                  "clone": null, "config": t.config(config)}),
    );
    assert_eq!(result.code, 0, "{result:?}");
    result.json
}

fn state_of(t: &AdapterTest) -> String {
    observe_ticket(t, json!(7), json!({}))["review"]["state"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn ticket_the_issue_and_the_shape_of_the_answer() {
    let (t, _w) = ticket_test();
    let facts = observe_ticket(&t, json!(7), json!({}));
    let keys: Vec<&String> = facts.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["ci", "envs", "issue", "pr", "review", "tracker_status"]
    );
    let issue = &facts["issue"];
    assert_eq!(issue["key"], KEY);
    assert_eq!(issue["title"], "Export the report");
    assert_eq!(issue["description"], "## Goal\n\nExport **fast**");
    assert_eq!(issue["status"], "In Progress");
    assert_eq!(
        issue["parent"],
        json!({"key": "DEMO-1", "title": "Reports", "description": "The epic"})
    );
    assert_eq!(issue["comments"][0]["author"], "Sam");
    assert_eq!(issue["comments"][0]["text"], "Please keep CSV");
    assert_eq!(facts["tracker_status"], "In Progress");
    let pr = &facts["pr"];
    for key in [
        "number",
        "draft",
        "head",
        "merged",
        "closed",
        "conflict",
        "approved_by",
        "changes_requested",
        "comments_waiting",
    ] {
        assert!(pr.get(key).is_some(), "{key}");
    }
    assert_eq!(
        (&pr["number"], &pr["draft"], &pr["head"]),
        (&json!(7), &json!(true), &json!(HEAD))
    );
    assert_eq!(facts["ci"], json!({"head": HEAD, "state": "none"}));
    assert_eq!(facts["envs"], json!({}));
    let fields = t
        .server
        .calls(Some("GET"), Some(&format!("/rest/api/3/issue/{KEY}")))[0]
        .query["fields"]
        .clone();
    assert!(fields.split(',').any(|f| f == "description"), "{fields}");
}

#[test]
fn ticket_each_review_state() {
    let (t, w) = ticket_test();
    // Run each case in order, changing the world between them.
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        s.reviews = vec![];
        s.comments = vec![];
    }
    assert_eq!(state_of(&t), "waiting");
    w.lock().reviews = vec![review(1, "outsider", "APPROVED")];
    assert_eq!(state_of(&t), "waiting", "only approvers count");
    w.lock().reviews = vec![review(1, "lead", "APPROVED")];
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "approved");
    assert_eq!(facts["pr"]["approved_by"], json!(["lead"]));
    w.lock()
        .reviews
        .push(review(2, "lead", "CHANGES_REQUESTED"));
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "changes");
    assert_eq!(facts["pr"]["changes_requested"], true);
    assert_eq!(facts["pr"]["approved_by"], json!([]));
    w.lock().pr = Some(
        Pull {
            draft: false,
            requested: vec!["lead".into()],
            ..Pull::default()
        }
        .json(),
    );
    assert_eq!(state_of(&t), "waiting", "the review is asked again");
    w.lock().comments = vec![
        comment(10, "lead", "Rename this"),
        reply(11, "vision-bot", "Done", 10),
        comment(12, "lead", "And this?"),
    ];
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "comments");
    assert_eq!(
        facts["pr"]["comments_waiting"], 1,
        "the answered thread does not wait"
    );
    w.lock().pr = Some(
        Pull {
            draft: false,
            state: "closed".into(),
            merged: true,
            ..Pull::default()
        }
        .json(),
    );
    assert_eq!(state_of(&t), "merged");
    w.lock().pr = Some(
        Pull {
            draft: false,
            state: "closed".into(),
            ..Pull::default()
        }
        .json(),
    );
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "closed");
    assert_eq!(facts["pr"]["closed"], true);
    {
        let mut s = w.lock();
        s.pr = Some(
            Pull {
                draft: false,
                mergeable_state: "dirty".into(),
                ..Pull::default()
            }
            .json(),
        );
        s.comments = vec![];
    }
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["pr"]["conflict"], true);
    assert_eq!(
        facts["review"]["state"], "changes",
        "the changes of lead come before the conflict"
    );
}

#[test]
fn ticket_a_conflict_with_the_base_is_its_own_state_in_its_order() {
    let (t, w) = ticket_test();
    let dirty = |state: &str, merged: bool| {
        Pull {
            draft: false,
            mergeable_state: "dirty".into(),
            state: state.into(),
            merged,
            ..Pull::default()
        }
        .json()
    };
    // merged, closed, comments, changes, conflict, approved, waiting
    {
        let mut s = w.lock();
        s.pr = Some(dirty("open", false));
        s.reviews = vec![];
        s.comments = vec![];
    }
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["pr"]["conflict"], true);
    assert_eq!(facts["review"]["state"], "conflict");
    w.lock().reviews = vec![review(1, "lead", "APPROVED")];
    assert_eq!(state_of(&t), "conflict", "a conflict comes before approved");
    w.lock()
        .reviews
        .push(review(2, "lead", "CHANGES_REQUESTED"));
    assert_eq!(state_of(&t), "changes", "changes come before a conflict");
    {
        let mut s = w.lock();
        s.reviews = vec![review(1, "lead", "APPROVED")];
        s.comments = vec![comment(10, "lead", "Rename this")];
    }
    assert_eq!(
        state_of(&t),
        "comments",
        "a comment comes before a conflict"
    );
    {
        let mut s = w.lock();
        s.comments = vec![];
        s.pr = Some(
            Pull {
                draft: false,
                mergeable: Some(json!(false)),
                ..Pull::default()
            }
            .json(),
        );
    }
    assert_eq!(state_of(&t), "conflict", "mergeable false is a conflict");
    w.lock().pr = Some(dirty("closed", true));
    assert_eq!(state_of(&t), "merged");
    w.lock().pr = Some(dirty("closed", false));
    assert_eq!(state_of(&t), "closed");
    // GitHub has not computed it yet: no conflict.
    w.lock().pr = Some(
        Pull {
            draft: false,
            mergeable: Some(Value::Null),
            mergeable_state: "unknown".into(),
            ..Pull::default()
        }
        .json(),
    );
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["pr"]["conflict"], false);
    assert_eq!(facts["review"]["state"], "approved");
}

/// The answer of GitHub to the compare of the branch with its base: `behind` commits of the
/// base that the branch lacks, and the commit date of the oldest of them.
fn compare_answer(behind: i64, oldest: Option<&str>) -> Value {
    let nodes: Vec<Value> = oldest
        .into_iter()
        .map(|at| json!({"committedDate": at}))
        .collect();
    json!({"data": {"repository": {"ref": {"compare": {
        "aheadBy": behind, "commits": {"nodes": nodes}}}}}})
}

/// The time `hours` hours before now, in RFC 3339.
fn hours_ago(hours: i64) -> String {
    vision::util::time::rfc3339(vision::util::time::now() - ::time::Duration::hours(hours))
}

#[test]
fn ticket_the_branch_of_an_open_pull_request_is_fresh_until_it_lacks_old_work_of_its_base() {
    let (t, w) = ticket_test();
    let answer = Arc::new(Mutex::new(Reply::json(200, compare_answer(0, None))));
    let reply = Arc::clone(&answer);
    t.server
        .route("POST", "/graphql", move |_| reply.lock().unwrap().clone());
    let look = |reply: Reply, config: Value| {
        *answer.lock().unwrap() = reply;
        let pr = observe_ticket(&t, json!(7), config)["pr"].clone();
        (
            pr["behind"].clone(),
            pr["behind_since"].clone(),
            pr["fresh"].clone(),
        )
    };
    // A branch that lacks nothing is fresh.
    assert_eq!(
        look(Reply::json(200, compare_answer(0, None)), json!({})),
        (json!(0), Value::Null, json!(true))
    );
    let call = t
        .server
        .calls(Some("POST"), Some("/graphql"))
        .pop()
        .unwrap();
    assert_eq!(
        call.body["variables"],
        json!({"owner": "acme", "name": "widgets",
               "branch": format!("refs/heads/{BRANCH}"), "base": "main"})
    );
    // The oldest commit that the branch lacks is 30 hours old: older than 24 hours.
    let old = hours_ago(30);
    assert_eq!(
        look(Reply::json(200, compare_answer(3, Some(&old))), json!({})),
        (json!(3), json!(old), json!(false))
    );
    // fresh_hours of the configuration moves the line.
    assert_eq!(
        look(
            Reply::json(200, compare_answer(3, Some(&old))),
            json!({"fresh_hours": 48})
        ),
        (json!(3), json!(old), json!(true))
    );
    // Work of the base from one hour ago is fresh.
    let new = hours_ago(1);
    assert_eq!(
        look(Reply::json(200, compare_answer(1, Some(&new))), json!({})),
        (json!(1), json!(new), json!(true))
    );
    // GitHub cannot compare: the three facts are unknown, and observe goes on.
    let unknown = (Value::Null, Value::Null, Value::Null);
    let error = json!({"errors": [{"message": "Something went wrong"}]});
    assert_eq!(look(Reply::json(200, error), json!({})), unknown);
    assert_eq!(
        look(
            Reply::json(502, json!({"message": "Bad Gateway"})),
            json!({})
        ),
        unknown
    );
    let no_branch = json!({"data": {"repository": {"ref": null}}});
    assert_eq!(look(Reply::json(200, no_branch), json!({})), unknown);
    assert_eq!(
        look(Reply::json(200, compare_answer(2, None)), json!({})),
        (json!(2), Value::Null, Value::Null),
        "a count with no date is not enough"
    );
    // A merged pull request has nothing to keep fresh: observe does not compare.
    let calls = t.server.count("POST", "/graphql");
    w.lock().pr = Some(
        Pull {
            state: "closed".into(),
            merged: true,
            ..Pull::default()
        }
        .json(),
    );
    assert_eq!(
        look(Reply::json(200, compare_answer(3, Some(&old))), json!({})),
        unknown
    );
    assert_eq!(t.server.count("POST", "/graphql"), calls);
}

/// A review or a comment with a time at `key`, such as `submitted_at`.
fn at(mut item: Value, key: &str, time: &str) -> Value {
    item[key] = json!(time);
    item
}

#[test]
fn ticket_a_change_request_of_another_reviewer_stops_an_approved_ticket() {
    let (t, w) = ticket_test();
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        s.comments = vec![];
        s.reviews = vec![
            at(
                review(5, "lead", "APPROVED"),
                "submitted_at",
                "2026-11-02T12:00:00Z",
            ),
            at(
                review(6, "other", "CHANGES_REQUESTED"),
                "submitted_at",
                "2026-11-02T12:30:00Z",
            ),
        ];
    }
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "changes", "{facts}");
    assert_eq!(facts["pr"]["changes_by"], json!(["other"]));
    assert_eq!(facts["pr"]["approved_by"], json!(["lead"]));

    // While a change request stands, the approval answers no comment from before it.
    w.lock().comments = vec![comment(10, "other", "Rename this")];
    assert_eq!(state_of(&t), "comments");

    // A login that `ignore_logins` skips in full asks for nothing.
    {
        let mut s = w.lock();
        s.comments.clear();
        s.reviews[1] = at(
            review(6, "ci-bot", "CHANGES_REQUESTED"),
            "submitted_at",
            "2026-11-02T12:30:00Z",
        );
    }
    let facts = observe_ticket(&t, json!(7), json!({"ignore_logins": ["ci-bot"]}));
    assert_eq!(facts["review"]["state"], "approved", "{facts}");
    assert_eq!(facts["pr"]["changes_by"], json!([]));
}

#[test]
fn ticket_a_change_request_of_an_app_on_an_older_commit_waits_for_its_review_of_the_head() {
    let (t, w) = ticket_test();
    let old = "b".repeat(40);
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        s.comments = vec![];
        s.reviews = vec![at(
            review(5, "review-bot[bot]", "CHANGES_REQUESTED"),
            "commit_id",
            &old,
        )];
    }
    // A push came after the change request, and the app reviews each push by itself. GitHub
    // never lists an app as a requested reviewer, so this is no `changes` that loops.
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "waiting", "{facts}");
    assert_eq!(facts["pr"]["rereview_by"], json!(["review-bot[bot]"]));
    assert_eq!(facts["pr"]["changes_by"], json!(["review-bot[bot]"]));

    // A review of the head that only comments: the app saw the head, and it reviews again only
    // after a push. A round of comments cannot change its old change request, so the ticket
    // waits for an approval and does not loop through `changes`.
    w.lock().reviews.push(at(
        review(6, "review-bot[bot]", "COMMENTED"),
        "commit_id",
        HEAD,
    ));
    assert_eq!(state_of(&t), "waiting");

    // The app asks for changes on the head: the same.
    w.lock().reviews = vec![at(
        review(7, "review-bot[bot]", "CHANGES_REQUESTED"),
        "commit_id",
        HEAD,
    )];
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "waiting", "{facts}");
    assert_eq!(facts["pr"]["rereview_by"], json!([]));
    assert_eq!(facts["pr"]["changes_by"], json!(["review-bot[bot]"]));

    // A person on an older commit still needs a request: GitHub lists a person who is asked again.
    w.lock().reviews = vec![at(
        review(8, "other", "CHANGES_REQUESTED"),
        "commit_id",
        &old,
    )];
    assert_eq!(state_of(&t), "changes");
}

#[test]
fn ticket_a_change_request_of_an_app_at_the_head_lets_a_later_approval_go_on() {
    let (t, w) = ticket_test();
    let request = |login: &str| {
        at(
            at(review(5, login, "CHANGES_REQUESTED"), "commit_id", HEAD),
            "submitted_at",
            "2026-11-02T12:00:00Z",
        )
    };
    let approval = |time: &str| at(review(6, "lead", "APPROVED"), "submitted_at", time);
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        // A round answered the finding of the app, and the app reviews again only after a push.
        s.comments = vec![
            comment(10, "review-bot[bot]", "Rename this"),
            reply(
                11,
                "vision-bot",
                "Out of scope: another ticket renames it.",
                10,
            ),
        ];
        s.reviews = vec![request("review-bot[bot]"), approval("2026-11-02T12:30:00Z")];
    }
    // The lead approves after the change request, with its finding and the reply in view.
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "approved", "{facts}");
    assert_eq!(facts["pr"]["approved_by"], json!(["lead"]));
    assert_eq!(facts["pr"]["changes_by"], json!(["review-bot[bot]"]));

    // An approval from before the change request did not see it: the ticket waits for a new one.
    w.lock().reviews[1] = approval("2026-11-02T11:30:00Z");
    assert_eq!(state_of(&t), "waiting");

    // So does an approval of the same second, because GitHub gives whole seconds.
    w.lock().reviews[1] = approval("2026-11-02T12:00:00Z");
    assert_eq!(state_of(&t), "waiting");

    // A finding of the app with no reply waits for a round of comments.
    w.lock()
        .comments
        .push(comment(20, "review-bot[bot]", "Typo here"));
    assert_eq!(state_of(&t), "comments");

    // A person who asks for changes and is not asked again still stops a later approval.
    {
        let mut s = w.lock();
        s.comments.truncate(2);
        s.reviews = vec![request("other"), approval("2026-11-02T12:30:00Z")];
    }
    assert_eq!(state_of(&t), "changes");
}

#[test]
fn ticket_an_answered_change_request_of_a_person_lets_the_approval_of_another_go_on() {
    let (t, w) = ticket_test();
    let asked = |logins: &[&str]| {
        Pull {
            draft: false,
            requested: logins.iter().map(|l| l.to_string()).collect(),
            ..Pull::default()
        }
        .json()
    };
    {
        let mut s = w.lock();
        // A round answered the comment of the change request, and review.rerequest asked the
        // person again.
        s.pr = Some(asked(&["other"]));
        s.comments = vec![
            comment(10, "other", "Rename this"),
            reply(11, "vision-bot", "Renamed.", 10),
        ];
        s.reviews = vec![
            at(
                review(5, "lead", "APPROVED"),
                "submitted_at",
                "2026-11-02T09:00:00Z",
            ),
            at(
                review(6, "other", "CHANGES_REQUESTED"),
                "submitted_at",
                "2026-11-02T09:30:00Z",
            ),
        ];
    }
    // The approval goes on, also one from before the change request: the ticket does not wait
    // for the new review of the person.
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "approved", "{facts}");
    assert_eq!(facts["pr"]["approved_by"], json!(["lead"]));
    assert_eq!(facts["pr"]["changes_by"], json!(["other"]));

    // A new comment of the person waits, and the ticket goes back to a round of comments.
    w.lock().comments.push(comment(12, "other", "And this?"));
    assert_eq!(state_of(&t), "comments");

    // A comment of the person with no answer is not fixed yet, so it waits, also when it is
    // older than the approval.
    {
        let mut s = w.lock();
        s.comments.truncate(1);
        s.reviews[0]["submitted_at"] = json!("2026-11-02T12:00:00Z");
    }
    assert_eq!(state_of(&t), "comments");

    // A new review of the person ends the request of GitHub: a round answers it first.
    {
        let mut s = w.lock();
        s.comments.push(reply(11, "vision-bot", "Renamed.", 10));
        s.pr = Some(asked(&[]));
    }
    assert_eq!(state_of(&t), "changes");

    // While that request waits for a round, the approval answers no comment from before it.
    w.lock().comments.push(comment(20, "outsider", "Typo here"));
    assert_eq!(state_of(&t), "comments");
}

/// A review of the bot `review-bot[bot]` as Magnum writes one: the bold lead of a re-review,
/// the verdict, and the problems that the verdict counts.
fn verdict_review(id: i64, state: &str, verdict: &str, commit: &str, time: &str) -> Value {
    let body = format!(
        "**Re-review 1111111 → 2222222:**\n\n{verdict}\n\n- P2: The export drops the header row."
    );
    at(
        at(
            review_with(id, "review-bot[bot]", state, &body),
            "commit_id",
            commit,
        ),
        "submitted_at",
        time,
    )
}

#[test]
fn ticket_a_comment_review_whose_verdict_blocks_asks_for_changes_until_a_verdict_that_does_not() {
    let (t, w) = ticket_test();
    let old = "b".repeat(40);
    let look = |config: &Value, seen: Value| {
        let result = t.observe(json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7,
                                      "clone": null, "seen": seen, "config": t.config(config.clone())}));
        assert_eq!(result.code, 0, "{result:?}");
        result.json
    };
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        s.comments = vec![];
        // The bot asked for changes on an older commit. Its review of the head superseded that
        // request: the bot dismissed it, and the new review only comments. So GitHub shows no
        // change request, but the verdict still blocks the merge.
        s.reviews = vec![
            verdict_review(
                5,
                "DISMISSED",
                "Blocking: 2 problems must be fixed before merging.",
                &old,
                "2026-11-02T09:00:00Z",
            ),
            at(
                review(6, "lead", "APPROVED"),
                "submitted_at",
                "2026-11-02T10:00:00Z",
            ),
            verdict_review(
                7,
                "COMMENTED",
                "Fix 2 problems before merging.",
                HEAD,
                "2026-11-02T11:00:00Z",
            ),
        ];
    }
    // Without the key, the review only comments, and `ignore_logins` skips its body: the older
    // approval goes on.
    let skip = json!({"ignore_logins": ["review-bot[bot]:review"]});
    let facts = look(&skip, json!([]));
    assert_eq!(facts["review"]["state"], "approved", "{facts}");
    assert_eq!(facts["pr"]["changes_by"], json!([]));

    // With the key, the verdict blocks: the bot asks for changes, and its body waits for a round
    // of comments, whatever `ignore_logins` says of its reviews. Logins and words match in any
    // case.
    let verdicts = json!({
        "review_verdicts": {"Review-Bot[bot]": ["Before merging"]},
        "ignore_logins": ["review-bot[bot]:review"],
    });
    let facts = look(&verdicts, json!([]));
    assert_eq!(facts["review"]["state"], "comments", "{facts}");
    assert_eq!(facts["pr"]["comments_waiting"], 1);
    assert_eq!(facts["pr"]["changes_by"], json!(["review-bot[bot]"]));

    // A round read it. The request stops the approval from before it, as a change request of an
    // app at the head does, and a later approval goes on.
    let facts = look(&verdicts, json!(["review:7:7"]));
    assert_eq!(facts["review"]["state"], "waiting", "{facts}");
    w.lock().reviews[1]["submitted_at"] = json!("2026-11-02T12:00:00Z");
    let facts = look(&verdicts, json!(["review:7:7"]));
    assert_eq!(facts["review"]["state"], "approved", "{facts}");

    // A push moved the head: the ticket waits until the bot reviews the head.
    w.lock().reviews[2]["commit_id"] = json!(old);
    let facts = look(&verdicts, json!(["review:7:7"]));
    assert_eq!(facts["review"]["state"], "waiting", "{facts}");
    assert_eq!(facts["pr"]["rereview_by"], json!(["review-bot[bot]"]));

    // A verdict of the head that does not block ends the request, and its body does not wait.
    // So the approval from before the request goes on.
    {
        let mut s = w.lock();
        s.reviews[1]["submitted_at"] = json!("2026-11-02T10:00:00Z");
        s.reviews.push(verdict_review(
            8,
            "COMMENTED",
            "No blocking problems.",
            HEAD,
            "2026-11-02T13:00:00Z",
        ));
    }
    let facts = look(&verdicts, json!(["review:7:7"]));
    assert_eq!(facts["review"]["state"], "approved", "{facts}");
    assert_eq!(facts["pr"]["changes_by"], json!([]));
    assert_eq!(facts["pr"]["comments_waiting"], 0);

    // A newer verdict that blocks, on the line of its lead, asks for changes again. Only the
    // newest verdict waits: the older one of the review 7 is unread, but the newer one
    // supersedes it.
    w.lock().reviews.push(at(
        at(
            review_with(
                9,
                "review-bot[bot]",
                "COMMENTED",
                "**Re-review 2222222 → 3333333:** Fix 1 problem before merging.\n\n- P2: The header row.",
            ),
            "commit_id",
            HEAD,
        ),
        "submitted_at",
        "2026-11-02T14:00:00Z",
    ));
    let facts = look(&verdicts, json!([]));
    assert_eq!(facts["review"]["state"], "comments", "{facts}");
    assert_eq!(facts["pr"]["comments_waiting"], 1);
    assert_eq!(facts["pr"]["changes_by"], json!(["review-bot[bot]"]));

    // A bold verdict with no lead blocks too.
    w.lock().reviews[4]["body"] = json!("**Blocking: 1 problem must be fixed before merging.**");
    let facts = look(&verdicts, json!([]));
    assert_eq!(
        facts["pr"]["changes_by"],
        json!(["review-bot[bot]"]),
        "{facts}"
    );

    // A key that is not a table from a login to its words is refused.
    for bad in [
        json!(["review-bot[bot]"]),
        json!({"review-bot[bot]": []}),
        json!({"review-bot[bot]": [3]}),
    ] {
        let result = t.observe(
            json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7,
                                      "config": t.config(json!({"review_verdicts": bad}))}),
        );
        assert_eq!(result.code, 1, "{result:?}");
        assert!(result.stderr.contains("review_verdicts"), "{result:?}");
    }
}

#[test]
fn ticket_an_approval_answers_each_comment_before_it_and_a_later_comment_waits() {
    let (t, w) = ticket_test();
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        // An optional note of a review bot, a summary of a review, and a note of a CI run, each
        // before the approval.
        s.comments = vec![comment(10, "bot", "[P3] optional, no reply needed")];
        s.issue_comments = vec![issue_comment(
            60,
            "lead",
            "Manually triggered the CI workflow",
        )];
        s.reviews = vec![
            at(
                review_with(2, "codex", "COMMENTED", "Here are some suggestions"),
                "submitted_at",
                "2026-11-02T10:30:00Z",
            ),
            at(
                review(5, "lead", "APPROVED"),
                "submitted_at",
                "2026-11-02T12:00:00Z",
            ),
        ];
    }
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "approved", "{facts}");
    assert_eq!(facts["pr"]["comments_waiting"], 0);

    // A comment after the approval waits, such as a finding of a review of a later push.
    w.lock().comments.push(at(
        comment(11, "bot", "[P1] a new finding"),
        "created_at",
        "2026-11-02T13:00:00Z",
    ));
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "comments");
    assert_eq!(facts["pr"]["comments_waiting"], 1, "only the later comment");

    // A comment of the same second as the approval waits too: GitHub gives whole seconds, so the
    // approver may not have seen it.
    {
        let mut s = w.lock();
        s.comments.pop();
        s.comments.push(at(
            comment(12, "lead", "One more test, please."),
            "created_at",
            "2026-11-02T12:00:00Z",
        ));
    }
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "comments", "{facts}");
    assert_eq!(
        facts["pr"]["comments_waiting"], 1,
        "the comment of the same second"
    );

    // A later change request takes the approval back, so each old comment waits again.
    {
        let mut s = w.lock();
        s.comments.pop();
        s.reviews.push(review(6, "lead", "CHANGES_REQUESTED"));
    }
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(facts["review"]["state"], "comments");
    assert_eq!(facts["pr"]["comments_waiting"], 3);
}

#[test]
fn ticket_each_kind_of_comment_waits_and_the_state_agrees() {
    let (t, w) = ticket_test();
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        s.reviews = vec![review(1, "lead", "APPROVED")];
        s.comments = vec![];
    }
    assert_eq!(state_of(&t), "approved");
    w.lock().issue_comments = vec![issue_comment(60, "lead", "One more thing: the README.")];
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(
        facts["review"]["state"], "comments",
        "a conversation comment waits"
    );
    assert_eq!(facts["pr"]["comments_waiting"], 1);
    w.lock()
        .reviews
        .push(review_with(2, "other", "COMMENTED", "Why CSV?"));
    assert_eq!(
        observe_ticket(&t, json!(7), json!({}))["pr"]["comments_waiting"],
        2,
        "a review with a body waits"
    );
    w.lock().issue_comments.extend([
        issue_comment(
            61,
            "vision-bot",
            "> One more thing: the README.\n\nDone.\n\n<!-- vision-reply conversation 60 -->",
        ),
        issue_comment(62, "person", "> Why CSV?\n\nThe ticket asks for it."),
    ]);
    let facts = observe_ticket(&t, json!(7), json!({}));
    assert_eq!(
        facts["pr"]["comments_waiting"], 0,
        "a mark or a quote answers each one"
    );
    assert_eq!(facts["review"]["state"], "approved");
}

#[test]
fn ticket_a_comment_that_a_finished_round_saw_does_not_wait_again() {
    let (t, w) = ticket_test();
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        s.reviews = vec![
            review(1, "lead", "APPROVED"),
            review_with(
                2,
                "lead",
                "COMMENTED",
                "Re-review: each finding has its thread.",
            ),
        ];
        s.comments = vec![comment(10, "lead", "Rename this")];
        s.issue_comments = vec![issue_comment(60, "preview-bot", "Preview available.")];
    }
    let seen_by = |seen: Value| {
        let result = t.observe(
            json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7,
                                      "clone": null, "seen": seen, "config": t.config(json!({}))}),
        );
        assert_eq!(result.code, 0, "{result:?}");
        result.json
    };
    let facts = seen_by(json!([]));
    assert_eq!(facts["review"]["state"], "comments");
    assert_eq!(facts["pr"]["comments_waiting"], 3);
    // A finished round of comments saw each one, and none needs a reply: the state goes on.
    let seen = json!(["review:2:2", "inline:10:10", "conversation:60:60"]);
    let facts = seen_by(seen.clone());
    assert_eq!(facts["pr"]["comments_waiting"], 0);
    assert_eq!(facts["review"]["state"], "approved");
    // A new reply of the reviewer in the thread gives the thread a new mark, so it waits.
    w.lock()
        .comments
        .push(reply(11, "lead", "And the test?", 10));
    let facts = seen_by(seen.clone());
    assert_eq!(facts["pr"]["comments_waiting"], 1);
    assert_eq!(facts["review"]["state"], "comments");
    // A new comment waits too, and an old mark of another kind does not hide it.
    w.lock().comments.pop();
    w.lock()
        .issue_comments
        .push(issue_comment(2, "lead", "One more thing."));
    let facts = seen_by(seen);
    assert_eq!(facts["pr"]["comments_waiting"], 1);
    assert_eq!(facts["review"]["state"], "comments");
}

#[test]
fn ticket_a_comment_of_an_ignored_login_does_not_change_the_state() {
    let (t, w) = ticket_test();
    {
        let mut s = w.lock();
        s.pr = Some(pull(false));
        s.reviews = vec![review(1, "lead", "APPROVED")];
        s.comments = vec![];
        s.issue_comments = vec![issue_comment(60, "ci-bot", "Deployed the preview.")];
    }
    assert_eq!(state_of(&t), "comments");
    let facts = observe_ticket(&t, json!(7), json!({"ignore_logins": ["ci-bot"]}));
    assert_eq!(facts["pr"]["comments_waiting"], 0);
    assert_eq!(facts["review"]["state"], "approved");
    // An entry with a kind: the status comment never waits, and a review of the bot still does.
    let facts = observe_ticket(
        &t,
        json!(7),
        json!({"ignore_logins": ["ci-bot:conversation"]}),
    );
    assert_eq!(facts["review"]["state"], "approved");
    w.lock().reviews.push(review_with(
        2,
        "ci-bot",
        "COMMENTED",
        "A null check is missing.",
    ));
    let facts = observe_ticket(
        &t,
        json!(7),
        json!({"ignore_logins": ["ci-bot:conversation"]}),
    );
    assert_eq!(facts["pr"]["comments_waiting"], 1);
    assert_eq!(facts["review"]["state"], "comments");
    let result = t.observe(
        json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7,
        "config": t.config(json!({"ignore_logins": ["ci-bot:other"]}))}),
    );
    assert_eq!(result.code, 1);
    assert!(
        result.stderr.contains("inline, review, or conversation"),
        "{result:?}"
    );
}

#[test]
fn ticket_any_reviewer_counts_when_approvers_is_empty() {
    let (t, w) = ticket_test();
    w.lock().reviews = vec![review(1, "someone", "APPROVED")];
    let facts = observe_ticket(&t, json!(7), json!({"approvers": []}));
    assert_eq!(facts["review"]["state"], "approved");
    w.lock().reviews = vec![review(1, "person", "APPROVED")];
    assert_eq!(
        observe_ticket(&t, json!(7), json!({"approvers": []}))["review"]["state"],
        "waiting",
        "an own login never counts"
    );
}

#[test]
fn ticket_each_ci_state() {
    let (t, w) = ticket_test();
    let cases: Vec<(Vec<Value>, &str)> = vec![
        (vec![], "none"),
        (vec![run_open(1, "in_progress")], "running"),
        (vec![run_open(1, "queued")], "running"),
        (vec![run(1)], "green"),
        (vec![run_ended(1, "failure")], "red"),
        (vec![run_ended(1, "cancelled")], "red"),
        (vec![run_ended(1, "failure"), run(2)], "green"),
        (
            vec![
                run(1),
                Run::new(2)
                    .path(".github/workflows/lint.yml")
                    .conclusion(Some("failure"))
                    .json(),
            ],
            "green",
        ),
        (
            vec![Run::new(1).sha(OTHER).conclusion(Some("failure")).json()],
            "none",
        ),
    ];
    for (runs, state) in cases {
        w.lock().runs = runs.clone();
        let ci = observe_ticket(&t, json!(7), json!({}))["ci"].clone();
        assert_eq!(ci["state"], state, "{runs:?}");
        assert_eq!(ci["head"], HEAD);
    }
    let runs = t
        .server
        .calls(Some("GET"), Some(&format!("{REPO_PATH}/actions/runs")));
    assert_eq!(runs.last().unwrap().query["head_sha"], HEAD);
}

#[test]
fn ticket_no_pull_request_uses_the_branch() {
    let (t, w) = ticket_test();
    {
        let mut s = w.lock();
        s.pr = None;
        s.runs = vec![run(1)];
    }
    let facts = observe_ticket(&t, Value::Null, json!({}));
    assert_eq!(facts["pr"], Value::Null);
    assert_eq!(facts["review"]["state"], "none");
    assert_eq!(facts["ci"]["state"], "green");
    w.lock().branch_sha = None;
    let facts = observe_ticket(&t, Value::Null, json!({}));
    assert_eq!(facts["ci"], json!({"head": null, "state": "none"}));
}

#[test]
fn ticket_each_env_tells_whether_it_holds_the_head() {
    let (t, _w) = ticket_test();
    let s = &t.server;
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/git/ref/heads/staging"),
        json!({"object": {"sha": OTHER}}),
        200,
    );
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/git/ref/heads/demo"),
        json!({"object": {"sha": HEAD}}),
        200,
    );
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/staging...{HEAD}"),
        json!({"status": "ahead"}),
        200,
    );
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/demo...{HEAD}"),
        json!({"status": "identical"}),
        200,
    );
    let envs = json!([{"name": "staging", "branch": "staging"}, {"name": "demo", "branch": "demo"},
                      {"name": "gone", "branch": "gone"}]);
    let facts = observe_ticket(&t, json!(7), json!({ "envs": envs }));
    assert_eq!(
        facts["envs"],
        json!({
            "staging": {"branch": "staging", "head": OTHER, "holds": false},
            "demo": {"branch": "demo", "head": HEAD, "holds": true,
                     "ci": "none", "ci_run": null, "ci_url": null},
            "gone": {"branch": "gone", "head": null, "holds": false},
        })
    );
}

#[test]
fn ticket_an_env_that_holds_the_head_gives_the_ci_of_its_tip() {
    let (t, w) = ticket_test();
    let s = &t.server;
    let tip = "d".repeat(40);
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/git/ref/heads/staging"),
        json!({"object": {"sha": tip}}),
        200,
    );
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/staging...{HEAD}"),
        json!({"status": "behind"}),
        200,
    );
    // The push of the deploy started a red run at the tip; the head of the ticket is green.
    w.lock().runs = vec![
        Run::new(41).sha(&tip).conclusion(Some("failure")).json(),
        run(40),
    ];
    let config = json!({"envs": [{"name": "staging", "branch": "staging"}]});
    let facts = observe_ticket(&t, json!(7), config.clone());
    let staging = &facts["envs"]["staging"];
    assert_eq!(staging["holds"], true);
    assert_eq!(staging["ci"], "red");
    assert_eq!(staging["ci_run"], 41);
    assert_eq!(
        staging["ci_url"],
        "https://github.example/acme/widgets/actions/runs/41"
    );
    assert_eq!(facts["ci"]["state"], "green", "the head keeps its own run");

    // A run that runs at the tip.
    w.lock().runs = vec![Run::new(42)
        .sha(&tip)
        .status("in_progress")
        .conclusion(None)
        .json()];
    let facts = observe_ticket(&t, json!(7), config.clone());
    assert_eq!(facts["envs"]["staging"]["ci"], "running");

    // A branch that does not hold the head: no run of its tip is read, and no fact is given.
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/staging...{HEAD}"),
        json!({"status": "ahead"}),
        200,
    );
    let tip_runs = |s: &crate::jira_github_support::FakeServer| {
        s.calls(Some("GET"), Some(&format!("{REPO_PATH}/actions/runs")))
            .iter()
            .filter(|c| c.query.get("head_sha").map(String::as_str) == Some(tip.as_str()))
            .count()
    };
    let before = tip_runs(s);
    let facts = observe_ticket(&t, json!(7), config);
    assert_eq!(
        facts["envs"]["staging"],
        json!({"branch": "staging", "head": tip, "holds": false})
    );
    assert_eq!(tip_runs(s), before);
}

#[test]
fn ticket_the_deployment_of_an_env_tells_whether_the_env_runs_the_head() {
    let (t, _w) = ticket_test();
    let s = &t.server;
    let deployments = format!("{REPO_PATH}/deployments");
    for branch in ["staging", "demo"] {
        s.json_route(
            "GET",
            &format!("{REPO_PATH}/git/ref/heads/{branch}"),
            json!({"object": {"sha": HEAD}}),
            200,
        );
        s.json_route(
            "GET",
            &format!("{REPO_PATH}/compare/{branch}...{HEAD}"),
            json!({"status": "identical"}),
            200,
        );
    }
    let envs = json!([{"name": "staging", "branch": "staging", "deployment": "staging-env"},
                      {"name": "demo", "branch": "demo"}]);
    let config = json!({ "envs": envs });

    // No deployment of the environment yet.
    s.json_route("GET", &deployments, json!([]), 200);
    let facts = observe_ticket(&t, json!(7), config.clone())["envs"].clone();
    assert_eq!(
        facts["staging"],
        json!({"branch": "staging", "head": HEAD, "holds": true, "deployed": false,
               "deployment_sha": null, "deployed_at": null,
               "ci": "none", "ci_run": null, "ci_url": null})
    );
    assert_eq!(
        facts["demo"],
        json!({"branch": "demo", "head": HEAD, "holds": true,
               "ci": "none", "ci_run": null, "ci_url": null}),
        "an env with no deployment key gets no deployment fact"
    );
    let calls = s.calls(Some("GET"), Some(&deployments));
    assert_eq!(calls.len(), 1, "one call for the one env with a deployment");
    assert_eq!(
        serde_json::to_value(&calls[0].query).unwrap(),
        json!({"environment": "staging-env", "per_page": "1"})
    );
    assert_eq!(
        calls[0].raw_path, deployments,
        "the query is not part of the path"
    );

    // The newest deployment runs an older commit: the env does not run the head yet.
    s.json_route(
        "GET",
        &deployments,
        json!([{"id": 3, "sha": OTHER, "environment": "staging-env", "created_at": "2026-11-02T10:00:00Z"}]),
        200,
    );
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/{OTHER}...{HEAD}"),
        json!({"status": "ahead"}),
        200,
    );
    let staging = observe_ticket(&t, json!(7), config.clone())["envs"]["staging"].clone();
    assert_eq!(
        (
            &staging["deployed"],
            &staging["deployment_sha"],
            &staging["deployed_at"]
        ),
        (&json!(false), &json!(OTHER), &json!("2026-11-02T10:00:00Z"))
    );

    // A newer commit that holds the head, and then the head itself, with no compare.
    let newer = "c".repeat(40);
    s.json_route(
        "GET",
        &deployments,
        json!([{"id": 4, "sha": newer, "environment": "staging-env", "created_at": "2026-11-03T10:00:00Z"}]),
        200,
    );
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/{newer}...{HEAD}"),
        json!({"status": "behind"}),
        200,
    );
    let staging = observe_ticket(&t, json!(7), config.clone())["envs"]["staging"].clone();
    assert_eq!(
        (&staging["deployed"], &staging["deployment_sha"]),
        (&json!(true), &json!(newer))
    );
    s.json_route(
        "GET",
        &deployments,
        json!([{"id": 5, "sha": HEAD, "environment": "staging-env", "created_at": "2026-11-04T10:00:00Z"}]),
        200,
    );
    let same = format!("{REPO_PATH}/compare/{HEAD}...{HEAD}");
    let compares = s.count("GET", &same);
    let staging = observe_ticket(&t, json!(7), config.clone())["envs"]["staging"].clone();
    assert_eq!(
        (&staging["deployed"], &staging["deployed_at"]),
        (&json!(true), &json!("2026-11-04T10:00:00Z"))
    );
    assert_eq!(s.count("GET", &same), compares);
    assert!(
        !s.calls(None, None)
            .iter()
            .any(|c| c.path.contains("/statuses")),
        "the statuses of a deployment are not read"
    );
    assert_eq!(s.count("GET", &deployments), 4, "one call for each look");

    // A bad deployment key is named.
    let result = t.observe(json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7,
        "config": t.config(json!({"envs": [{"name": "staging", "branch": "staging", "deployment": 3}]}))}));
    assert_eq!(result.code, 1);
    assert!(
        result.stderr.contains("`deployment` of the env staging"),
        "{result:?}"
    );
}

#[test]
fn ticket_the_version_page_of_an_env_tells_whether_the_env_runs_the_head() {
    let (t, _w) = ticket_test();
    let s = &t.server;
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/git/ref/heads/staging"),
        json!({"object": {"sha": HEAD}}),
        200,
    );
    let holds = format!("{REPO_PATH}/compare/staging...{HEAD}");
    s.json_route("GET", &holds, json!({"status": "identical"}), 200);
    let page = "/health_checker";
    let config = json!({"envs": [{"name": "staging", "branch": "staging",
                                  "version_url": format!("{}{page}", s.url)}]});
    let running = || {
        let staging = observe_ticket(&t, json!(7), config.clone())["envs"]["staging"].clone();
        (staging["running"].clone(), staging["running_sha"].clone())
    };

    // The page names an older commit: the env does not run the head yet.
    s.route("GET", page, |_| {
        Reply::text(200, &format!("CurrentVersion={OTHER}\n"))
    });
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/{OTHER}...{HEAD}"),
        json!({"status": "ahead"}),
        200,
    );
    assert_eq!(running(), (json!(false), json!(OTHER)));

    // A newer commit that holds the head.
    let newer = "c".repeat(40);
    let text = format!("CurrentVersion={newer}");
    s.route("GET", page, move |_| Reply::text(200, &text));
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/{newer}...{HEAD}"),
        json!({"status": "behind"}),
        200,
    );
    assert_eq!(running(), (json!(true), json!(newer)));

    // A page with no commit, or with another status than 200, gives none, and so does a commit
    // that GitHub does not know.
    s.route("GET", page, |_| Reply::text(200, "OK"));
    assert_eq!(running(), (Value::Null, Value::Null));
    s.route("GET", page, |_| {
        Reply::text(503, &format!("CurrentVersion={HEAD}"))
    });
    assert_eq!(running(), (Value::Null, Value::Null));
    let unknown = "d".repeat(40);
    let text = format!("CurrentVersion={unknown}");
    s.route("GET", page, move |_| Reply::text(200, &text));
    s.json_route(
        "GET",
        &format!("{REPO_PATH}/compare/{unknown}...{HEAD}"),
        json!({"message": "Not Found"}),
        404,
    );
    assert_eq!(running(), (Value::Null, json!(unknown)));

    // While the branch of the env does not hold the head, no deploy runs it: no read.
    s.json_route("GET", &holds, json!({"status": "diverged"}), 200);
    let reads = s.count("GET", page);
    assert_eq!(running(), (json!(false), Value::Null));
    assert_eq!(s.count("GET", page), reads, "the page is not read");

    // A bad address is named.
    let result = t.observe(json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7,
        "config": t.config(json!({"envs": [{"name": "staging", "branch": "staging", "version_url": "ftp://x"}]}))}));
    assert_eq!(result.code, 1);
    assert!(
        result.stderr.contains("`version_url` of the env staging"),
        "{result:?}"
    );
}

#[test]
fn ticket_an_http_error_names_the_call_and_the_status_never_a_header() {
    let (t, _w) = ticket_test();
    t.server.json_route(
        "GET",
        &format!("/rest/api/3/issue/{KEY}"),
        json!({"errorMessages": ["Issue does not exist or you do not have permission to see it."]}),
        404,
    );
    let result = t.observe(json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7}));
    assert_eq!(result.code, 1);
    assert!(
        result.stderr.contains(
            "jira: read the issue DEMO-12 (GET /rest/api/3/issue/DEMO-12) answered HTTP 404"
        ),
        "{result:?}"
    );
    assert!(result.stderr.contains("Issue does not exist"), "{result:?}");
    assert!(!result.stderr.contains("Authorization"));
    assert!(!result.stderr.contains("Basic"));
}

#[test]
fn ticket_each_http_call_has_a_time_limit() {
    let (t, _w) = ticket_test();
    t.server
        .route("GET", &format!("/rest/api/3/issue/{KEY}"), |_| {
            Reply::json(200, json!({})).delayed(Duration::from_secs(3))
        });
    let result = t.observe(
        json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7,
                                  "config": t.config(json!({"http_timeout": 1}))}),
    );
    assert_eq!(result.code, 1);
    assert!(
        result.stderr.contains("read the issue DEMO-12"),
        "{result:?}"
    );
    assert!(result.stderr.contains("in 1 s"), "{result:?}");
}

/// One look at the ticket with a time limit of 2 seconds for each attempt of a call.
fn short_look(t: &AdapterTest) -> Outcome {
    t.observe(
        json!({"what": "ticket", "key": KEY, "branch": BRANCH, "pr": 7,
                     "config": t.config(json!({"http_timeout": 2}))}),
    )
}

#[test]
fn ticket_a_read_with_no_answer_runs_once_more() {
    // One read with no answer stopped the whole look, so the ticket lost its facts for that pass.
    let reviews = format!("{REPO_PATH}/pulls/7/reviews");
    let issue = format!("/rest/api/3/issue/{KEY}");
    let late = Duration::from_millis(2500);
    let answer = || Reply::json(200, json!([{"id": 1}]));
    let error = |status| Reply::json(status, json!({"message": "Server Error"}));
    let faults = [
        ("a late answer", &reviews, answer().delayed(late)),
        ("no answer", &reviews, answer().cut(Cut::Answer)),
        ("half a body", &reviews, answer().cut(Cut::Body)),
        (
            "a body that stops",
            &reviews,
            answer().cut(Cut::Body).delayed(late),
        ),
        ("HTTP 502", &reviews, error(502)),
        ("HTTP 503", &reviews, error(503)),
        ("HTTP 504", &reviews, error(504)),
        ("HTTP 503 of Jira", &issue, error(503)),
    ];
    std::thread::scope(|scope| {
        for (name, path, fault) in faults {
            scope.spawn(move || {
                let (t, _w) = ticket_test();
                t.server.once("GET", path, fault);
                let result = short_look(&t);
                assert_eq!(result.code, 0, "{name}: {result:?}");
                assert_eq!(result.json["pr"]["number"], 7, "{name}");
                assert_eq!(t.server.count("GET", path), 2, "{name}");
            });
        }
    });
}

#[test]
fn ticket_a_read_that_fails_two_times_stops_the_look() {
    let (t, _w) = ticket_test();
    let reviews = format!("{REPO_PATH}/pulls/7/reviews");
    t.server
        .json_route("GET", &reviews, json!({"message": "Server Error"}), 503);
    let result = short_look(&t);
    assert_eq!(result.code, 1, "{result:?}");
    assert!(
        result.stderr.contains(
            "github: list the reviews of #7 (GET /repos/acme/widgets/pulls/7/reviews, 2 attempts) answered HTTP 503: Server Error"
        ),
        "{result:?}"
    );
    assert_eq!(t.server.count("GET", &reviews), 2);
}

#[test]
fn ticket_a_read_with_a_definite_answer_runs_one_time() {
    let reviews = format!("{REPO_PATH}/pulls/7/reviews");
    for status in [403, 404, 429, 500] {
        let (t, _w) = ticket_test();
        t.server
            .json_route("GET", &reviews, json!({"message": "No"}), status);
        let result = short_look(&t);
        assert_eq!(result.code, 1, "{status}: {result:?}");
        assert!(
            result.stderr.contains(&format!(
                "(GET /repos/acme/widgets/pulls/7/reviews) answered HTTP {status}: No"
            )),
            "{result:?}"
        );
        assert_eq!(t.server.count("GET", &reviews), 1, "{status}");
    }
}

#[test]
fn ticket_a_bad_key_never_reaches_a_request() {
    let (t, _w) = ticket_test();
    let result: Outcome =
        t.observe(json!({"what": "ticket", "key": "DEMO-1/../x", "branch": BRANCH}));
    assert_eq!(result.code, 1);
    assert!(t.server.calls(None, None).is_empty());
}
