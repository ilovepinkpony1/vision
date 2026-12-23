//! The client of GitHub REST, and the facts of a pull request, its reviews, and its CI. A few
//! calls that REST does not have (the review threads, their state, and the hidden comments) go
//! to the GraphQL API of GitHub.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::core::{
    clean, fail, is_commit, py_repr_str, secret, short, truthy, Config, Error, Res,
    DEFAULT_GITHUB_API,
};
use super::http::{check_base, query, ref_path, segment, Call, Client};

const GREEN: [&str; 1] = ["success"];
const RED: [&str; 4] = ["failure", "timed_out", "startup_failure", "cancelled"];
const REVIEW_STATES: [&str; 3] = ["APPROVED", "CHANGES_REQUESTED", "DISMISSED"];

/// The three kinds of a comment that waits.
pub const KINDS: [&str; 3] = ["inline", "review", "conversation"];

pub struct GitHub {
    pub owner: String,
    pub name: String,
    pub client: Client,
}

/// One review thread of a pull request, as the GraphQL API gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    /// The node id of the thread, which resolveReviewThread takes.
    pub id: String,
    pub resolved: bool,
    /// The REST ids of its comments (`databaseId` in GraphQL).
    pub comments: Vec<i64>,
}

const THREADS_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String) { repository(owner: $owner, name: $name) { pullRequest(number: $number) { reviewThreads(first: 100, after: $after) { pageInfo { hasNextPage endCursor } nodes { id isResolved comments(first: 100) { nodes { databaseId } } } } } } }";

/// Compares a branch with another branch: `aheadBy` counts the commits of `$base` that the
/// ref `$branch` lacks, and the commits come oldest first.
const COMPARE_QUERY: &str = "query($owner: String!, $name: String!, $branch: String!, $base: String!) { repository(owner: $owner, name: $name) { ref(qualifiedName: $branch) { compare(headRef: $base) { aheadBy commits(first: 1) { nodes { committedDate } } } } } }";

const MINIMIZED_QUERY: &str =
    "query($ids: [ID!]!) { nodes(ids: $ids) { id ... on Minimizable { isMinimized minimizedReason } } }";

/// Resolves one review thread: the variable `id` is the node id of the thread.
pub const RESOLVE_MUTATION: &str =
    "mutation($id: ID!) { resolveReviewThread(input: {threadId: $id}) { thread { id isResolved } } }";

/// Hides one comment: the variables `id` (the node id of the comment) and `classifier`, such as
/// OUTDATED or RESOLVED.
pub const MINIMIZE_MUTATION: &str = "mutation($id: ID!, $classifier: ReportedContentClassifiers!) { minimizeComment(input: {subjectId: $id, classifier: $classifier}) { minimizedComment { isMinimized minimizedReason } } }";

/// The most pages of review threads that one call reads.
const THREAD_PAGES: usize = 20;

/// The base address of the GraphQL API for the REST address of the configuration:
/// `https://api.github.com` gives `https://api.github.com/graphql`, and the REST address
/// `https://<host>/api/v3` of a GitHub Enterprise Server gives `https://<host>/api/graphql`.
pub fn graphql_base(rest: &str) -> String {
    let rest = rest.trim_end_matches('/');
    rest.strip_suffix("/v3").unwrap_or(rest).to_string()
}

/// An integer field of an object, or `None`. A bool is not one.
pub fn int(value: &Value, key: &str) -> Option<i64> {
    match value.get(key) {
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

/// A text field of an object, or "".
pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The items of a JSON list that are objects.
fn objects(items: Vec<Value>) -> Vec<Value> {
    items.into_iter().filter(Value::is_object).collect()
}

impl GitHub {
    pub fn new(config: &Config, why: &str, token: Option<String>) -> Res<GitHub> {
        let repo = config.repo(why)?;
        let (owner, name) = repo.split_once('/').unwrap_or((&repo, ""));
        let (owner, name) = (owner.to_string(), name.to_string());
        let base = check_base(
            &config.text_or("github_api", DEFAULT_GITHUB_API)?,
            "github_api",
        )?;
        let token = match token {
            Some(token) => token,
            None => secret("FORGE_TOKEN", why)?,
        };
        let headers = vec![
            ("Authorization".to_string(), format!("Bearer {token}")),
            (
                "Accept".to_string(),
                "application/vnd.github+json".to_string(),
            ),
            ("X-GitHub-Api-Version".to_string(), "2022-11-28".to_string()),
            (
                "User-Agent".to_string(),
                "vision-jira-github-adapter".to_string(),
            ),
        ];
        let client = Client {
            service: "github".into(),
            base,
            headers,
            timeout: config.http_timeout()?,
        };
        Ok(GitHub {
            owner,
            name,
            client,
        })
    }

    /// The path of the repo, with more parts, such as `/repos/acme/widgets/pulls`.
    pub fn path(&self, rest: &str) -> String {
        let base = format!("/repos/{}/{}", segment(&self.owner), segment(&self.name));
        if rest.is_empty() {
            base
        } else {
            format!("{base}/{rest}")
        }
    }

    // Branches and commits.

    /// The commit of a branch on GitHub, or `None` when it does not exist.
    pub fn branch_head(&self, branch: &str) -> Res<Option<String>> {
        let data = match self.client.get(
            &self.path(&format!("git/ref/heads/{}", ref_path(branch))),
            &format!("read the branch {branch}"),
        ) {
            Ok(data) => data,
            Err(Error::Http { status: 404, .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        Ok(truthy(data.get("object"))
            .and_then(|o| o.get("sha"))
            .and_then(Value::as_str)
            .map(str::to_string))
    }

    pub fn branches(&self, max_pages: usize) -> Res<Vec<String>> {
        Ok(self
            .client
            .pages(
                &self.path("branches"),
                "list the branches",
                &[],
                100,
                max_pages,
            )?
            .iter()
            .filter_map(|b| b.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect())
    }

    /// True when `branch` holds the commit `head`; `None` when the branch does not exist.
    pub fn holds(&self, branch: &str, head: &str) -> Res<Option<bool>> {
        self.holds_ref(&ref_path(branch), branch, head)
    }

    /// True when the commit `commit` holds the commit `head`: the same test as [`holds`], with
    /// a commit in the place of the branch. `None` when GitHub does not know the commit.
    ///
    /// [`holds`]: GitHub::holds
    pub fn commit_holds(&self, commit: &str, head: &str) -> Res<Option<bool>> {
        if commit == head {
            return Ok(Some(true));
        }
        self.holds_ref(&segment(commit), &short(commit), head)
    }

    fn holds_ref(&self, reference: &str, shown: &str, head: &str) -> Res<Option<bool>> {
        let data = match self.client.get(
            &self.path(&format!("compare/{reference}...{}", segment(head))),
            &format!("compare {shown} with {}", short(head)),
        ) {
            Ok(data) => data,
            Err(Error::Http { status: 404, .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        Ok(Some(matches!(
            data.get("status").and_then(Value::as_str),
            Some("behind" | "identical")
        )))
    }

    /// The newest deployment of a GitHub environment, or `None`. One call: the statuses of the
    /// deployment are not read.
    pub fn latest_deployment(&self, environment: &str) -> Res<Option<Value>> {
        let data = self.client.get_query(
            &self.path("deployments"),
            &format!("list the deployments of {environment}"),
            query(&[("environment", environment), ("per_page", "1")]),
        )?;
        Ok(match data {
            Value::Array(items) => items.into_iter().find(Value::is_object),
            _ => None,
        })
    }

    // Pull requests.

    pub fn pulls_of(&self, branch: &str, state: &str) -> Res<Vec<Value>> {
        let head = format!("{}:{branch}", self.owner);
        Ok(objects(self.client.pages(
            &self.path("pulls"),
            &format!("list the pull requests of {branch}"),
            &query(&[("head", &head), ("state", state)]),
            100,
            3,
        )?))
    }

    pub fn pull(&self, number: i64) -> Res<Value> {
        let value = self.client.get(
            &self.path(&format!("pulls/{number}")),
            &format!("read the pull request #{number}"),
        )?;
        Ok(truthy(Some(&value)).cloned().unwrap_or(json!({})))
    }

    /// The pull request of the call: the number of the ticket row, else the open one of the
    /// branch, else the newest merged one, else the newest one. Read in full, or `None`.
    pub fn find_pr(&self, number: Option<i64>, branch: &str) -> Res<Option<Value>> {
        if let Some(number) = number.filter(|n| *n != 0) {
            match self.pull(number) {
                Ok(pull) => return Ok(Some(pull)),
                Err(Error::Http { status: 404, .. }) => {}
                Err(e) => return Err(e),
            }
        }
        if branch.is_empty() {
            return Ok(None);
        }
        let mut pulls = self.pulls_of(branch, "all")?;
        pulls.sort_by_key(|p| std::cmp::Reverse(int(p, "number").unwrap_or(0)));
        let chosen = pulls
            .iter()
            .find(|p| text(p, "state") == "open")
            .or_else(|| pulls.iter().find(|p| truthy(p.get("merged_at")).is_some()))
            .or_else(|| pulls.first());
        match chosen {
            Some(p) => match int(p, "number") {
                Some(n) => Ok(Some(self.pull(n)?)),
                None => Err(Error::Unexpected(
                    "TypeError: a pull request has no number".into(),
                )),
            },
            None => Ok(None),
        }
    }

    pub fn reviews(&self, number: i64) -> Res<Vec<Value>> {
        Ok(objects(self.client.pages(
            &self.path(&format!("pulls/{number}/reviews")),
            &format!("list the reviews of #{number}"),
            &[],
            100,
            20,
        )?))
    }

    pub fn review_comments(&self, number: i64) -> Res<Vec<Value>> {
        Ok(objects(self.client.pages(
            &self.path(&format!("pulls/{number}/comments")),
            &format!("list the review comments of #{number}"),
            &[],
            100,
            20,
        )?))
    }

    /// The conversation comments of the pull request.
    pub fn issue_comments(&self, number: i64) -> Res<Vec<Value>> {
        Ok(objects(self.client.pages(
            &self.path(&format!("issues/{number}/comments")),
            &format!("list the conversation comments of #{number}"),
            &[],
            100,
            20,
        )?))
    }

    // GraphQL.

    /// One call of the GraphQL API: its `data`. An answer with `errors` is a failure that names
    /// them.
    pub fn graphql(&self, query: &str, variables: Value, what: &str) -> Res<Value> {
        let client = Client {
            base: graphql_base(&self.client.base),
            ..self.client.clone()
        };
        let body = json!({ "query": query, "variables": variables });
        let value = client
            .call(
                "POST",
                "/graphql",
                what,
                Call {
                    body: Some(&body),
                    // A mutation writes, so only a text that starts as a query is a read.
                    read: query.starts_with("query"),
                    ..Call::default()
                },
            )?
            .json()?;
        if let Some(errors) = value
            .get("errors")
            .and_then(Value::as_array)
            .filter(|e| !e.is_empty())
        {
            let messages: Vec<String> = errors
                .iter()
                .map(|e| clean(text(e, "message"), 200))
                .collect();
            return fail(format!(
                "github: {what} (GraphQL) answered with errors: {}",
                messages.join("; ")
            ));
        }
        Ok(value.get("data").cloned().unwrap_or(Value::Null))
    }

    /// The review threads of a pull request, with their state and the ids of their comments.
    pub fn review_threads(&self, number: i64) -> Res<Vec<Thread>> {
        let mut threads = Vec::new();
        let mut after = Value::Null;
        for _ in 0..THREAD_PAGES {
            let data = self.graphql(
                THREADS_QUERY,
                json!({"owner": self.owner, "name": self.name, "number": number, "after": after}),
                &format!("read the review threads of #{number}"),
            )?;
            let page = data
                .pointer("/repository/pullRequest/reviewThreads")
                .cloned()
                .unwrap_or(Value::Null);
            for node in page
                .get("nodes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let comments = node
                    .pointer("/comments/nodes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|c| int(c, "databaseId"))
                    .collect();
                threads.push(Thread {
                    id: text(node, "id").to_string(),
                    resolved: node.get("isResolved") == Some(&Value::Bool(true)),
                    comments,
                });
            }
            let more = page.pointer("/pageInfo/hasNextPage") == Some(&Value::Bool(true));
            after = page
                .pointer("/pageInfo/endCursor")
                .cloned()
                .unwrap_or(Value::Null);
            if !more || after.is_null() {
                break;
            }
        }
        Ok(threads)
    }

    /// How far the branch lags behind the branch `base`: the number of commits of `base` that
    /// the branch lacks, and the commit date of the oldest of them, if GitHub gives one. `None`
    /// when GitHub has no such branch or cannot compare the two.
    pub fn behind(&self, branch: &str, base: &str) -> Res<Option<(i64, Option<String>)>> {
        let data = self.graphql(
            COMPARE_QUERY,
            json!({"owner": self.owner, "name": self.name,
                   "branch": format!("refs/heads/{branch}"), "base": base}),
            &format!("compare the branch {branch} with {base}"),
        )?;
        let Some(compare) = data
            .pointer("/repository/ref/compare")
            .filter(|c| c.is_object())
        else {
            return Ok(None);
        };
        let Some(behind) = int(compare, "aheadBy") else {
            return Ok(None);
        };
        let since = compare
            .pointer("/commits/nodes/0/committedDate")
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok(Some((behind, since)))
    }

    /// Whether each comment is hidden, by its node id. A node that GitHub does not know is not
    /// in the answer.
    pub fn minimized(&self, ids: &[String]) -> Res<BTreeMap<String, bool>> {
        let mut out = BTreeMap::new();
        for chunk in ids.chunks(100) {
            let data = self.graphql(
                MINIMIZED_QUERY,
                json!({ "ids": chunk }),
                &format!("read whether {} comment(s) are hidden", chunk.len()),
            )?;
            for node in data
                .get("nodes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|n| n.is_object())
            {
                out.insert(
                    text(node, "id").to_string(),
                    node.get("isMinimized") == Some(&Value::Bool(true)),
                );
            }
        }
        Ok(out)
    }

    // Actions.

    /// The runs of the workflow file at the commit, newest first.
    pub fn runs_at(&self, head: &str, workflow: &str) -> Res<Vec<Value>> {
        let runs = self.client.pages(
            &self.path("actions/runs"),
            &format!("list the runs of {}", short(head)),
            &query(&[("head_sha", head)]),
            100,
            3,
        )?;
        let mut mine: Vec<Value> = runs
            .into_iter()
            .filter(|r| {
                r.is_object()
                    && r.get("head_sha").and_then(Value::as_str) == Some(head)
                    && workflow_matches(r, workflow)
            })
            .collect();
        mine.sort_by(|a, b| {
            let key = |r: &Value| {
                (
                    truthy(r.get("created_at"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    int(r, "id").unwrap_or(0),
                )
            };
            key(b).cmp(&key(a))
        });
        Ok(mine)
    }

    pub fn last_run(&self, head: Option<&str>, workflow: &str) -> Res<Option<Value>> {
        match head.filter(|h| !h.is_empty()) {
            Some(head) => Ok(self.runs_at(head, workflow)?.into_iter().next()),
            None => Ok(None),
        }
    }
}

pub fn workflow_matches(run: &Value, workflow: &str) -> bool {
    let path = super::core::py_str(truthy(run.get("path")).unwrap_or(&json!("")));
    let path = path.split('@').next().unwrap_or("");
    let name = workflow.rsplit('/').next().unwrap_or(workflow);
    let id = super::core::py_str(run.get("workflow_id").unwrap_or(&Value::Null));
    path.rsplit('/').next().unwrap_or(path) == name || id == workflow
}

/// green or red for a run that ended; running, none, or the conclusion for the others.
pub fn run_state(run: Option<&Value>) -> String {
    let Some(run) = run.filter(|r| truthy(Some(r)).is_some()) else {
        return "none".into();
    };
    if run.get("status").and_then(Value::as_str) != Some("completed") {
        return "running".into();
    }
    let conclusion = truthy(run.get("conclusion"))
        .map(super::core::py_str)
        .unwrap_or_else(|| "unknown".into());
    if GREEN.contains(&conclusion.as_str()) {
        "green".into()
    } else if RED.contains(&conclusion.as_str()) {
        "red".into()
    } else {
        conclusion
    }
}

/// The login of a user object, or "".
pub fn login(user: Option<&Value>) -> String {
    match user {
        Some(Value::Object(map)) => truthy(map.get("login"))
            .map(super::core::py_str)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn user_of(c: &Value) -> String {
    login(c.get("user"))
}

/// The review comment threads: the root comment, then its replies, oldest first, by the id of
/// the root.
pub fn threads(comments: &[Value]) -> BTreeMap<i64, Vec<Value>> {
    let mut by_id: BTreeMap<i64, Value> = BTreeMap::new();
    for c in comments {
        if let Some(id) = int(c, "id") {
            by_id.insert(id, c.clone());
        }
    }
    let root_of = |c: &Value| -> i64 {
        let mut c = c.clone();
        let mut seen = BTreeSet::new();
        loop {
            let parent = int(&c, "in_reply_to_id");
            let id = int(&c, "id");
            match parent.and_then(|p| by_id.get(&p)) {
                Some(next) if !id.is_some_and(|i| seen.contains(&i)) => {
                    if let Some(i) = id {
                        seen.insert(i);
                    }
                    c = next.clone();
                }
                _ => break,
            }
        }
        truthy(c.get("in_reply_to_id"))
            .and_then(Value::as_i64)
            .or_else(|| int(&c, "id"))
            .unwrap_or(0)
    };
    let mut groups: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    for c in by_id.values() {
        groups.entry(root_of(c)).or_default().push(c.clone());
    }
    groups
}

/// The threads whose last comment is not from one of `own` (lowercase logins).
pub fn waiting_threads(comments: &[Value], own: &[String]) -> BTreeMap<i64, Vec<Value>> {
    threads(comments)
        .into_iter()
        .filter(|(_, items)| {
            let last = items.last().map(user_of).unwrap_or_default().to_lowercase();
            !own.contains(&last)
        })
        .collect()
}

/// The last line of a reply of Vision to a review or to a conversation comment: it names the
/// kind and the id of the comment that it answers. Gives (kind, id) for such a line.
pub fn mark_of(line: &str) -> Option<(String, i64)> {
    let line = super::core::line_end(line);
    let rest = line
        .strip_prefix("<!-- vision-reply ")?
        .strip_suffix(" -->")?;
    let (kind, id) = rest.split_once(' ')?;
    if !matches!(kind, "review" | "conversation") {
        return None;
    }
    if !(1..=20).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((kind.to_string(), id.parse().ok()?))
}

/// The first line of a text that is not empty, cut, with no mark of an HTML comment, so that a
/// quote of it can never hold the mark of a reply.
pub fn first_line(text: &str, limit: usize) -> String {
    for line in super::core::splitlines(text) {
        let line = line.trim();
        if !line.is_empty() {
            let line = line.replace("<!--", "").replace("-->", "");
            let line = line.trim();
            return if line.chars().count() <= limit {
                line.to_string()
            } else {
                format!("{}...", line.chars().take(limit).collect::<String>())
            };
        }
    }
    String::new()
}

/// What the conversation comments of `own` (lowercase logins) answer: the (kind, id) of the
/// mark of their last line, and the quoted first lines.
pub fn reply_marks(
    issue_comments: &[Value],
    own: &[String],
) -> (BTreeSet<(String, i64)>, BTreeSet<String>) {
    let mut marks = BTreeSet::new();
    let mut quotes = BTreeSet::new();
    for c in issue_comments {
        if !own.contains(&user_of(c).to_lowercase()) {
            continue;
        }
        let body = super::core::py_str(truthy(c.get("body")).unwrap_or(&json!("")));
        let lines: Vec<&str> = super::core::splitlines(&body)
            .into_iter()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if let Some(last) = lines.last() {
            if let Some(mark) = mark_of(last) {
                marks.insert(mark);
            }
        }
        // A reply in the form of the skill resolve-review, such as one that the person
        // posted with the skill by hand, answers its comment too.
        if let Some(mark) = lines.first().and_then(|first| skill_mark_of(first)) {
            marks.insert(mark);
        }
        quotes.extend(
            lines
                .iter()
                .filter(|l| l.starts_with("> ") && l.chars().count() > 2)
                .map(|l| l.to_string()),
        );
    }
    (marks, quotes)
}

/// A reply to a review or a conversation comment: a new conversation comment in the form of
/// the skill resolve-review. It starts with the tag of the reply, such as `(Claude)`, then
/// `Re-review #<id>:` for a review or `Re #<id>:` for a conversation comment, then the reply,
/// and it ends with the mark of the comment. A bot that reviews again reads the verdict at the
/// start, so nothing, such as a quote of the comment, comes before it.
pub fn reply_body(kind: &str, id: i64, reply: &str) -> String {
    let marker = skill_marker(kind, id);
    let (tag, rest) = split_tag(reply.trim());
    // A reply that already names the comment keeps its words once.
    let rest = rest.strip_prefix(marker.as_str()).unwrap_or(rest).trim();
    let head = match tag {
        Some(tag) => format!("{tag} {marker}"),
        None => marker,
    };
    format!("{head} {rest}\n\n<!-- vision-reply {kind} {id} -->")
}

/// `Re-review #<id>:` for a review, `Re #<id>:` for a conversation comment.
fn skill_marker(kind: &str, id: i64) -> String {
    if kind == "review" {
        format!("Re-review #{id}:")
    } else {
        format!("Re #{id}:")
    }
}

/// The tag at the start of a reply, such as `(Claude)`, and the rest of the reply. A tag is a
/// short name of letters, digits, spaces, `-`, or `_` in parentheses.
fn split_tag(reply: &str) -> (Option<&str>, &str) {
    let Some(inside) = reply.strip_prefix('(') else {
        return (None, reply);
    };
    let Some(end) = inside.find(')') else {
        return (None, reply);
    };
    let name = &inside[..end];
    let plain = name
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    if name.trim().is_empty() || name.chars().count() > 30 || !plain {
        return (None, reply);
    }
    let tag_end = end + 2;
    (Some(&reply[..tag_end]), reply[tag_end..].trim_start())
}

/// The comment that a reply in the form of the skill resolve-review answers, from its first
/// line: `Re-review #<id>:` gives a review, and `Re #<id>:` a conversation comment, after an
/// optional tag such as `(Claude)`.
fn skill_mark_of(line: &str) -> Option<(String, i64)> {
    let (_, rest) = split_tag(line.trim());
    let (kind, rest) = if let Some(rest) = rest.strip_prefix("Re-review #") {
        ("review", rest)
    } else {
        ("conversation", rest.strip_prefix("Re #")?)
    };
    let (id, _) = rest.split_once(':')?;
    if !(1..=20).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((kind.to_string(), id.parse().ok()?))
}

/// The last review state of each author (APPROVED, CHANGES_REQUESTED, or DISMISSED), by the
/// lowercase login, and the login as GitHub shows it.
pub fn last_states(reviews: &[Value]) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut sorted: Vec<&Value> = reviews.iter().collect();
    sorted.sort_by_key(|r| int(r, "id").unwrap_or(0));
    let mut last = BTreeMap::new();
    let mut shown = BTreeMap::new();
    for review in sorted {
        let state = text(review, "state");
        let name = user_of(review);
        if REVIEW_STATES.contains(&state) && !name.is_empty() {
            last.insert(name.to_lowercase(), state.to_string());
            shown.insert(name.to_lowercase(), name);
        }
    }
    (last, shown)
}

/// True for the login of a GitHub App, such as `review-bot[bot]`. GitHub never lists an app as a
/// requested reviewer, and a review request for one changes nothing.
pub fn is_app(login: &str) -> bool {
    login.trim().to_lowercase().ends_with("[bot]")
}

/// For each reviewer, by the lowercase login: the commit of the review that gave its last state
/// (see [`last_states`]), and each commit that one of its reviews names, of any state. A review
/// with no `commit_id` names no commit.
fn review_commits(
    reviews: &[Value],
) -> (BTreeMap<String, String>, BTreeMap<String, BTreeSet<String>>) {
    let mut sorted: Vec<&Value> = reviews.iter().collect();
    sorted.sort_by_key(|r| int(r, "id").unwrap_or(0));
    let mut of_state = BTreeMap::new();
    let mut each: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for review in sorted {
        let name = user_of(review).to_lowercase();
        if name.is_empty() {
            continue;
        }
        let commit = text(review, "commit_id");
        if REVIEW_STATES.contains(&text(review, "state")) {
            if commit.is_empty() {
                of_state.remove(&name);
            } else {
                of_state.insert(name.clone(), commit.to_string());
            }
        }
        if !commit.is_empty() {
            each.entry(name).or_default().insert(commit.to_string());
        }
    }
    (of_state, each)
}

/// The time of the review that gave the last state of each reviewer (see [`last_states`]), by
/// the lowercase login. A review with no `submitted_at` gives no time.
fn last_state_times(reviews: &[Value]) -> BTreeMap<String, String> {
    let mut sorted: Vec<&Value> = reviews.iter().collect();
    sorted.sort_by_key(|r| int(r, "id").unwrap_or(0));
    let mut times = BTreeMap::new();
    for review in sorted {
        let name = user_of(review).to_lowercase();
        if name.is_empty() || !REVIEW_STATES.contains(&text(review, "state")) {
            continue;
        }
        match review.get("submitted_at").and_then(Value::as_str) {
            Some(time) => times.insert(name, time.to_string()),
            None => times.remove(&name),
        };
    }
    times
}

/// The body of a comment or a review, or "".
pub fn body_of(item: &Value) -> String {
    super::core::py_str(truthy(item.get("body")).unwrap_or(&json!("")))
}

/// The comments that never wait, from the entries of `ignore_logins`: a login (each kind of its
/// comments), or `<login>:<kind>` (only that kind), with the kind inline, review, or
/// conversation, such as "review-bot[bot]:conversation". A login can hold `[`, `]`, and `-`, so
/// an entry splits at its last `:`. Logins are lowercase.
#[derive(Clone, Debug, Default)]
pub struct Ignore {
    every: BTreeSet<String>,
    kinds: BTreeMap<String, BTreeSet<String>>,
}

impl Ignore {
    pub fn new(entries: &[String]) -> Res<Ignore> {
        let mut ignore = Ignore::default();
        for entry in entries {
            let text = entry.trim().to_lowercase();
            if text.is_empty() {
                continue;
            }
            let Some((name, kind)) = text.rsplit_once(':') else {
                ignore.every.insert(text);
                continue;
            };
            if !KINDS.contains(&kind) || name.trim().is_empty() {
                return fail(format!(
                    "the entry {} of `ignore_logins` must be a login or <login>:<kind>, with the kind inline, review, or conversation, such as \"review-bot[bot]:conversation\"",
                    py_repr_str(&clean(entry, 80))
                ));
            }
            ignore
                .kinds
                .entry(kind.to_string())
                .or_default()
                .insert(name.trim().to_string());
        }
        Ok(ignore)
    }

    /// True when the entries skip each kind of comment of the login, such as a CI bot.
    pub fn skips_every(&self, name: &str) -> bool {
        self.every.contains(&name.to_lowercase())
    }

    pub fn skips(&self, name: &str, kind: &str) -> bool {
        let name = name.to_lowercase();
        self.every.contains(&name) || self.kinds.get(kind).is_some_and(|set| set.contains(&name))
    }
}

/// The review bots of the key `review_verdicts`, whose review body starts with a verdict: by the
/// lowercase login, the lowercase words of a verdict that blocks the merge. Such a bot can block
/// with a review that only comments, such as Magnum with "Fix 2 problems before merging.".
#[derive(Clone, Debug, Default)]
pub struct Verdicts(BTreeMap<String, Vec<String>>);

impl Verdicts {
    /// The table `review_verdicts`: a login, and a text or a list of texts for each one, such as
    /// { "review-bot[bot]" = ["before merging"] }.
    pub fn of(config: &Config) -> Res<Verdicts> {
        let bad = || {
            fail(
                "`review_verdicts` in the [adapter] table must be a table from a login to the words of a verdict that blocks, such as { \"review-bot[bot]\" = [\"before merging\"] }",
            )
        };
        let mut verdicts = BTreeMap::new();
        let Some(value) = config.get("review_verdicts") else {
            return Ok(Verdicts(verdicts));
        };
        let Value::Object(table) = value else {
            return bad();
        };
        for (name, value) in table {
            let items = match value {
                Value::Array(items) => items.clone(),
                other => vec![other.clone()],
            };
            let mut words = Vec::new();
            for item in &items {
                let Some(word) = item.as_str() else {
                    return bad();
                };
                if !word.trim().is_empty() {
                    words.push(word.trim().to_lowercase());
                }
            }
            if name.trim().is_empty() || words.is_empty() {
                return bad();
            }
            verdicts.insert(name.trim().to_lowercase(), words);
        }
        Ok(Verdicts(verdicts))
    }

    /// For a review body of a bot of the key: true when its verdict (see [`verdict_of`]) holds
    /// one of the words of the bot, in any case. `None` for another login, and for a body with
    /// no verdict.
    pub fn blocks(&self, name: &str, body: &str) -> Option<bool> {
        let words = self.0.get(&name.to_lowercase())?;
        let verdict = verdict_of(body).to_lowercase();
        if verdict.is_empty() {
            return None;
        }
        Some(words.iter().any(|w| verdict.contains(w.as_str())))
    }
}

/// The verdict of a review body: its first line with text. When that line starts with a bold
/// lead that ends with a colon, such as `**Re-review 9be04f2 → 4c1d2e3:**`, the verdict is the
/// rest of the line, or else the next line with text.
pub fn verdict_of(body: &str) -> &str {
    let mut after_lead = false;
    for line in super::core::splitlines(body) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if after_lead {
            return line;
        }
        let lead = line
            .strip_prefix("**")
            .and_then(|rest| rest.split_once("**"))
            .filter(|(bold, _)| bold.trim_end().ends_with(':'));
        match lead {
            Some((_, rest)) if !rest.trim().is_empty() => return rest.trim(),
            Some(_) => after_lead = true,
            None => return line,
        }
    }
    ""
}

/// The reviews, sorted by id, each with the state that Vision gives it. A review that only
/// comments, of a bot of `review_verdicts`, asks for changes when its verdict blocks. When its
/// verdict does not block, it ends a change request of the bot, because the newer review
/// supersedes it, and it keeps an approval. Each other review keeps the state of GitHub.
pub fn with_verdicts(reviews: &[Value], verdicts: &Verdicts) -> Vec<Value> {
    let mut sorted = reviews.to_vec();
    sorted.sort_by_key(|r| int(r, "id").unwrap_or(0));
    let mut last: BTreeMap<String, String> = BTreeMap::new();
    for review in &mut sorted {
        let name = user_of(review).to_lowercase();
        if name.is_empty() {
            continue;
        }
        if text(review, "state") == "COMMENTED" {
            let asks = last.get(&name).map(String::as_str) == Some("CHANGES_REQUESTED");
            match verdicts.blocks(&name, &body_of(review)) {
                Some(true) => review["state"] = json!("CHANGES_REQUESTED"),
                Some(false) if asks => review["state"] = json!("DISMISSED"),
                _ => {}
            }
        }
        let state = text(review, "state");
        if REVIEW_STATES.contains(&state) {
            last.insert(name, state.to_string());
        }
    }
    sorted
}

/// Each comment of a pull request that waits for an answer, as one row with its kind:
///
/// - `inline`: a thread of review comments whose last comment is not from `own`. Its id is the
///   id of the first comment, and a reply goes into the thread.
/// - `review`: a review with a body of a login that is not in `own`, that asks for changes
///   (while that is the last state of its author) or that comments. A review with no body has
///   nothing to answer: its inline comments are rows of their own. A bot of `verdicts` has at
///   most one such row: its newest review with a body, when its verdict blocks. The newer review
///   supersedes the older ones. For these review bodies `verdicts` wins over the kind `review`
///   of `ignore`.
/// - `conversation`: a conversation comment of a login that is not in `own`.
///
/// A review or a conversation comment waits until a conversation comment of `own` answers it:
/// one with its mark, one that starts with `Re-review #<id>:` or `Re #<id>:` (after a tag
/// such as `(Claude)`), or an older one that quotes its first line. A comment that `ignore` names never
/// waits: the rows leave it out, as if nobody wrote it. The text of each row is untrusted.
///
/// Each row has a `mark` ([`comment_mark`]): its kind, its id, and the id of the last comment of
/// its thread. Vision keeps the marks of the rows that a finished round of comments read, and
/// gives them back to `observe` in `seen`.
///
/// The states of `reviews` are the states of [`with_verdicts`].
pub fn waiting_rows(
    reviews: &[Value],
    review_comments: &[Value],
    issue_comments: &[Value],
    own: &[String],
    ignore: &Ignore,
    verdicts: &Verdicts,
) -> Vec<Value> {
    let mut rows = Vec::new();
    let review_comments: Vec<Value> = review_comments
        .iter()
        .filter(|c| !ignore.skips(&user_of(c), "inline"))
        .cloned()
        .collect();
    for (root, items) in waiting_threads(&review_comments, own) {
        let first = &items[0];
        let last = &items[items.len() - 1];
        let mine: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, c)| own.contains(&user_of(c).to_lowercase()))
            .map(|(i, _)| i)
            .collect();
        let new: &[Value] = match mine.last() {
            Some(i) => &items[i + 1..],
            None => &items,
        };
        let text = if new.len() == 1 {
            body_of(&new[0])
        } else {
            new.iter()
                .map(|c| format!("{}: {}", user_of(c), body_of(c)))
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let line = truthy(first.get("line"))
            .or_else(|| first.get("original_line"))
            .cloned()
            .unwrap_or(Value::Null);
        let last_id = int(last, "id").unwrap_or(root);
        rows.push(json!({
            "id": root,
            "kind": "inline",
            "mark": comment_mark("inline", root, last_id),
            "at": last.get("created_at").cloned().unwrap_or(Value::Null),
            "author": user_of(last),
            "path": first.get("path").cloned().unwrap_or(Value::Null),
            "line": line,
            "text": {"untrusted": text},
            "thread": items.iter().map(|c| json!({
                "id": c.get("id").cloned().unwrap_or(Value::Null),
                "author": user_of(c),
                "text": {"untrusted": body_of(c)},
            })).collect::<Vec<_>>(),
        }));
    }
    let (marks, quotes) = reply_marks(issue_comments, own);
    let answered = |kind: &str, id: i64, text: &str| -> bool {
        let line = first_line(text, 200);
        marks.contains(&(kind.to_string(), id))
            || (!line.is_empty() && quotes.contains(&format!("> {line}")))
    };
    let (last, _shown) = last_states(reviews);
    let mut sorted: Vec<&Value> = reviews.iter().collect();
    sorted.sort_by_key(|r| int(r, "id").unwrap_or(0));
    // The newest review with a body of each login, for the bots of `verdicts`.
    let newest: BTreeMap<String, i64> = sorted
        .iter()
        .filter(|r| !body_of(r).trim().is_empty())
        .filter_map(|r| Some((user_of(r).to_lowercase(), int(r, "id")?)))
        .collect();
    for review in sorted {
        let name = user_of(review);
        let state = text(review, "state");
        let body = body_of(review);
        let Some(id) = int(review, "id") else {
            continue;
        };
        if name.is_empty() || own.contains(&name.to_lowercase()) {
            continue;
        }
        if body.trim().is_empty() {
            continue;
        }
        let skipped = match verdicts.blocks(&name, &body) {
            Some(blocks) => {
                ignore.skips_every(&name)
                    || !blocks
                    || newest.get(&name.to_lowercase()) != Some(&id)
            }
            None => ignore.skips(&name, "review"),
        };
        if skipped {
            continue;
        }
        if state == "CHANGES_REQUESTED" {
            if last.get(&name.to_lowercase()).map(String::as_str) != Some("CHANGES_REQUESTED") {
                continue;
            }
        } else if state != "COMMENTED" {
            continue;
        }
        if answered("review", id, &body) {
            continue;
        }
        rows.push(json!({
            "id": id,
            "kind": "review",
            "mark": comment_mark("review", id, id),
            "at": review.get("submitted_at").cloned().unwrap_or(Value::Null),
            "state": state,
            "author": name,
            "path": null,
            "line": null,
            "text": {"untrusted": body},
            "thread": [{"id": id, "author": name, "text": {"untrusted": body}}],
        }));
    }
    let mut sorted: Vec<&Value> = issue_comments.iter().collect();
    sorted.sort_by_key(|c| int(c, "id").unwrap_or(0));
    for c in sorted {
        let name = user_of(c);
        let Some(id) = int(c, "id") else {
            continue;
        };
        if name.is_empty()
            || own.contains(&name.to_lowercase())
            || ignore.skips(&name, "conversation")
        {
            continue;
        }
        let body = body_of(c);
        if answered("conversation", id, &body) {
            continue;
        }
        rows.push(json!({
            "id": id,
            "kind": "conversation",
            "mark": comment_mark("conversation", id, id),
            "at": c.get("created_at").cloned().unwrap_or(Value::Null),
            "author": name,
            "path": null,
            "line": null,
            "text": {"untrusted": body},
            "thread": [{"id": id, "author": name, "text": {"untrusted": body}}],
        }));
    }
    rows
}

/// The mark of a comment that waits: `<kind>:<id>:<last>`, such as `inline:20:22`, with the id
/// of the last comment of its thread. A review and a conversation comment are threads of one
/// comment. A new reply in a thread gives the thread a new mark.
pub fn comment_mark(kind: &str, id: i64, last: i64) -> String {
    format!("{kind}:{id}:{last}")
}

/// The approvals and the change requests of a pull request, read from its reviews.
pub struct Approval {
    /// The reviewers who count and whose last state is an approval, sorted.
    pub by: Vec<String>,
    /// The reviewers whose last state is a change request that counts, sorted. A change request
    /// counts from an approver, and also from each other reviewer who is not one of
    /// `own_logins` and whose comments `ignore_logins` does not skip in full.
    pub asked: Vec<String>,
    /// The time of the newest approval of a reviewer who counts and whose last state is an
    /// approval.
    pub at: Option<String>,
    /// The change requests of `asked`, as the review state reads them.
    pub requests: ChangeRequests,
    /// True with `approvals_needed` approvals and no change request that stops them (see
    /// [`ChangeRequests::stops`]).
    pub enough: bool,
}

impl Approval {
    /// The approval of the `reviews` of the pull request `pr`. A reviewer counts when
    /// `approvers` names the login, or, with no `approvers`, when `own_logins` does not name it.
    /// `rows` are the comments that wait before an approval answers one (see [`Self::answers`]):
    /// a change request of a person stops the approval while a comment of the person waits.
    pub fn of(config: &Config, pr: &Value, reviews: &[Value], rows: &[Value]) -> Res<Approval> {
        let approvers = config.logins("approvers")?;
        let own = config.logins("own_logins")?;
        let ignore = Ignore::new(&config.logins("ignore_logins")?)?;
        let needed = config.number("approvals_needed", 1.0)?.trunc() as usize;
        let counts = |name: &str| {
            if approvers.is_empty() {
                !own.iter().any(|o| o == name)
            } else {
                approvers.iter().any(|a| a == name)
            }
        };
        let (last, shown) = last_states(reviews);
        let at = reviews
            .iter()
            .filter(|r| text(r, "state") == "APPROVED")
            .filter(|r| {
                let name = user_of(r).to_lowercase();
                counts(&name) && last.get(&name).map(String::as_str) == Some("APPROVED")
            })
            .filter_map(|r| r.get("submitted_at").and_then(Value::as_str))
            .max()
            .map(str::to_string);
        let mut by: Vec<String> = last
            .iter()
            .filter(|(n, s)| s.as_str() == "APPROVED" && counts(n))
            .map(|(n, _)| shown[n].clone())
            .collect();
        by.sort();
        let asks = |name: &str| {
            counts(name) || (!own.iter().any(|o| o == name) && !ignore.skips_every(name))
        };
        let mut asked: Vec<String> = last
            .iter()
            .filter(|(n, s)| s.as_str() == "CHANGES_REQUESTED" && asks(n))
            .map(|(n, _)| shown[n].clone())
            .collect();
        asked.sort();
        let requests = ChangeRequests::of(pr, reviews, &asked, rows);
        let enough = by.len() >= needed && !asked.iter().any(|n| requests.stops(n, at.as_deref()));
        Ok(Approval {
            by,
            asked,
            at,
            requests,
            enough,
        })
    }

    /// True when the newest approval answers the comment `row` of [`waiting_rows`]: with enough
    /// approvals and no change request that stops them, the approver saw each comment before the
    /// approval. A comment after it still waits, and so does a comment of the same second,
    /// because GitHub gives whole seconds.
    pub fn answers(&self, row: &Value) -> bool {
        match (&self.at, row["at"].as_str()) {
            (Some(approval), Some(at)) => self.enough && at < approval.as_str(),
            _ => false,
        }
    }
}

/// The change requests of a pull request, as its review state reads them.
///
/// A GitHub App reviews each push by itself, and GitHub never lists an app as a requested
/// reviewer. So neither a review request nor a round of comments without a push changes the
/// change request of an app, and it never gives `changes`. Before the app reviews the head, the
/// ticket waits for that review. After it, the comments of the app wait as rows until a round
/// answers them: a fix pushes a new head, and a refusal replies. Then an approval that is newer
/// than the change request lets the ticket go on.
///
/// A person who asks for changes gives `changes` until a round of comments answers the request
/// and `review.rerequest` asks the person again. After that, the request no longer stops the
/// approval of another reviewer: the ticket goes on and does not wait for the new review of the
/// person (the person, 2026-12-11). A new comment of the person waits, and a new review ends the
/// request of GitHub, so each one takes the ticket back to a round.
pub struct ChangeRequests {
    /// The lowercase logins that GitHub lists as requested reviewers.
    pub requested: BTreeSet<String>,
    /// The apps whose change request is on an older commit than the head while the app has no
    /// review of the head: the ticket waits for that review.
    pub rereview: Vec<String>,
    /// The reviewers whose change request gives the review state `changes`: each person of
    /// [`Approval::asked`] that GitHub does not list as requested. A round of comments answers
    /// the person, and `review.rerequest` asks the person again.
    pub changes: Vec<String>,
    /// The apps of [`Approval::asked`] that have a review of the head, by the lowercase login,
    /// with the time of the change request.
    reviewed_head: BTreeMap<String, Option<String>>,
    /// The persons of [`Approval::asked`] whose request a round answered, by the lowercase
    /// login: GitHub lists the person as requested again, and no row names the person in its
    /// thread.
    answered: BTreeSet<String>,
}

impl ChangeRequests {
    /// The change requests of the pull request `pr`, from its `reviews`, the reviewers `asked`
    /// of [`Approval`], and the comments that wait, `rows`.
    pub fn of(pr: &Value, reviews: &[Value], asked: &[String], rows: &[Value]) -> ChangeRequests {
        let requested: BTreeSet<String> = match truthy(pr.get("requested_reviewers")) {
            Some(Value::Array(users)) => users
                .iter()
                .map(|u| login(Some(u)).to_lowercase())
                .collect(),
            _ => BTreeSet::new(),
        };
        let head_sha = pr
            .get("head")
            .and_then(|h| h.get("sha"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (state_commit, reviewed) = review_commits(reviews);
        let has_head = |key: &str| {
            !head_sha.is_empty() && reviewed.get(key).is_some_and(|set| set.contains(head_sha))
        };
        let rereview: Vec<String> = asked
            .iter()
            .filter(|n| {
                let key = n.to_lowercase();
                is_app(n)
                    && !head_sha.is_empty()
                    && state_commit.get(&key).is_some_and(|c| c != head_sha)
                    && !has_head(&key)
            })
            .cloned()
            .collect();
        let changes: Vec<String> = asked
            .iter()
            .filter(|n| !is_app(n) && !requested.contains(&n.to_lowercase()))
            .cloned()
            .collect();
        let times = last_state_times(reviews);
        let reviewed_head = asked
            .iter()
            .map(|n| n.to_lowercase())
            .filter(|key| is_app(key) && has_head(key))
            .map(|key| {
                let time = times.get(&key).cloned();
                (key, time)
            })
            .collect();
        let writes_in = |row: &Value, key: &str| {
            row["thread"].as_array().is_some_and(|thread| {
                thread.iter().any(|c| {
                    c["author"]
                        .as_str()
                        .is_some_and(|a| a.to_lowercase() == key)
                })
            })
        };
        let answered = asked
            .iter()
            .map(|n| n.to_lowercase())
            .filter(|key| {
                !is_app(key) && requested.contains(key) && !rows.iter().any(|r| writes_in(r, key))
            })
            .collect();
        ChangeRequests {
            requested,
            rereview,
            changes,
            reviewed_head,
            answered,
        }
    }

    /// True when the change request of the reviewer `name` stops an approval of the time
    /// `approved_at`. Each change request does, except two. One is the request of a person that
    /// a round answered (see [`ChangeRequests`]). The other is the request of an app that
    /// reviewed the head before that approval: the app reviews again only after a push, and the
    /// approver saw its request and the replies of the round. A request of the same second as
    /// the approval still stops it, because GitHub gives whole seconds.
    pub fn stops(&self, name: &str, approved_at: Option<&str>) -> bool {
        if self.answered.contains(&name.to_lowercase()) {
            return false;
        }
        match (self.reviewed_head.get(&name.to_lowercase()), approved_at) {
            (Some(Some(asked_at)), Some(approved_at)) => asked_at.as_str() >= approved_at,
            _ => true,
        }
    }
}

/// The pull request facts of design 11.1, with the review state of the in-review step.
///
/// The review state is the first of these that holds: `merged`, `closed`, `comments` (a comment
/// waits), `changes` (a person asks for changes and is not asked again), `conflict` (the open
/// pull request conflicts with its base), `approved`, and `waiting`.
///
/// A comment whose mark is in `seen` does not wait: a finished round of comments read it, and
/// it got nothing new since then. So a note that needs no reply, such as a summary of a review
/// or a note of a bot, makes one round and not a loop.
///
/// With enough approvals and no change request that stops them, a comment from before the
/// newest approval does not wait either: the approver saw it, so the ticket goes on. A comment
/// after the approval still waits, such as a finding of a review of a later push. A change
/// request counts from an approver and from each other reviewer who is not one of `own_logins`
/// and whose comments `ignore_logins` does not skip in full. The change request of a person
/// stops the approval until a round answered it and the person is asked again: then the ticket
/// goes on with no new review of the person (see [`ChangeRequests`]).
///
/// A GitHub App reviews each push by itself, and GitHub never lists an app as a requested
/// reviewer. So the change request of an app never gives `changes` (see [`ChangeRequests`]).
/// On an older commit than the head, the ticket waits while the app has no review of the head,
/// and `rereview_by` names each such app. After the app reviewed the head, its comments wait
/// until a round answers them, and an approval newer than its change request lets the ticket go
/// on.
///
/// A bot of `review_verdicts` can block with a review that only comments: such a review asks
/// for changes when its verdict blocks, as a change request of the bot (see [`with_verdicts`]),
/// and only its newest verdict waits as a comment.
pub fn pr_facts(
    gh: &GitHub,
    pr: &Value,
    config: &Config,
    seen: &BTreeSet<String>,
) -> Res<(Map<String, Value>, String)> {
    let Some(number) = int(pr, "number") else {
        return Err(Error::Unexpected("KeyError: 'number'".into()));
    };
    let own = config.logins("own_logins")?;
    let ignore = Ignore::new(&config.logins("ignore_logins")?)?;
    let verdicts = Verdicts::of(config)?;
    let reviews = with_verdicts(&gh.reviews(number)?, &verdicts);
    // Each comment that waits, of each kind: the same rows as the job comments gives.
    let rows: Vec<Value> = waiting_rows(
        &reviews,
        &gh.review_comments(number)?,
        &gh.issue_comments(number)?,
        &own,
        &ignore,
        &verdicts,
    )
    .into_iter()
    .filter(|row| !row["mark"].as_str().is_some_and(|m| seen.contains(m)))
    .collect();
    let approval = Approval::of(config, pr, &reviews, &rows)?;
    let (approved_by, asked) = (approval.by.clone(), approval.asked.clone());
    let requests = &approval.requests;
    let waiting: Vec<Value> = rows
        .into_iter()
        .filter(|row| !approval.answers(row))
        .collect();
    let merged = truthy(pr.get("merged")).is_some() || truthy(pr.get("merged_at")).is_some();
    let closed = text(pr, "state") == "closed" && !merged;
    let conflict =
        text(pr, "mergeable_state") == "dirty" || pr.get("mergeable") == Some(&Value::Bool(false));
    let head = truthy(pr.get("head")).cloned().unwrap_or(json!({}));
    let base = truthy(pr.get("base")).cloned().unwrap_or(json!({}));
    let mut facts = Map::new();
    facts.insert("number".into(), json!(number));
    facts.insert("draft".into(), json!(truthy(pr.get("draft")).is_some()));
    facts.insert(
        "head".into(),
        head.get("sha").cloned().unwrap_or(Value::Null),
    );
    facts.insert(
        "branch".into(),
        head.get("ref").cloned().unwrap_or(Value::Null),
    );
    facts.insert(
        "base".into(),
        base.get("ref").cloned().unwrap_or(Value::Null),
    );
    facts.insert("merged".into(), json!(merged));
    facts.insert("closed".into(), json!(closed));
    facts.insert("conflict".into(), json!(conflict));
    facts.insert("approved_by".into(), json!(approved_by));
    facts.insert("changes_requested".into(), json!(!asked.is_empty()));
    facts.insert("changes_by".into(), json!(asked));
    facts.insert("requested".into(), json!(requests.requested));
    facts.insert("rereview_by".into(), json!(requests.rereview));
    facts.insert("comments_waiting".into(), json!(waiting.len()));
    facts.insert(
        "url".into(),
        truthy(pr.get("html_url")).cloned().unwrap_or(json!("")),
    );
    let state = if merged {
        "merged"
    } else if closed {
        "closed"
    } else if !waiting.is_empty() {
        "comments"
    } else if !requests.changes.is_empty() {
        "changes"
    } else if conflict {
        "conflict"
    } else if approval.enough {
        "approved"
    } else {
        "waiting"
    };
    Ok((facts, state.to_string()))
}

/// True when the text names the key as a whole: no letter or digit before it, and no digit
/// after it. Any case.
pub fn names_key(text: &str, key: &str) -> bool {
    let hay: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let needle: Vec<char> = key.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() || needle.len() > hay.len() {
        return needle.is_empty();
    }
    (0..=hay.len() - needle.len()).any(|i| {
        hay[i..i + needle.len()] == needle[..]
            && (i == 0 || !hay[i - 1].is_ascii_alphanumeric())
            && hay
                .get(i + needle.len())
                .is_none_or(|c| !c.is_ascii_digit())
    })
}

/// The commit of a field when it is a commit id, else `None`.
pub fn commit_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| is_commit(s))
        .map(str::to_string)
}
