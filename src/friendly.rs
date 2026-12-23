//! Friendly words for an error or a warning that the person sees.
//!
//! The pipeline, the executor, and the scripts give a reason as a chain of clauses, such as
//! `the job regression before the step regression did not pass: the command of the job
//! regression failed with the exit code 1. The last lines of its standard error: ...`. The
//! ledger and the log keep that chain, because it is the evidence. A card, a notice, an error
//! card, and the command line show [`explain`] of it instead:
//!
//! - `headline`: what happened, in one plain sentence.
//! - `action`: what the person can do now, when a rule knows it.
//! - `details`: the raw text, for a person who wants the evidence.
//!
//! Each rule matches one shape of reason that Vision gives. A reason that no rule knows gets
//! its first clause as the headline and the whole text as the details.

/// An error or a warning in the words of the person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Friendly {
    /// What happened, in one sentence that ends with a period.
    pub headline: String,
    /// What to do now, when a rule knows it.
    pub action: Option<String>,
    /// The raw text, when it says more than the headline.
    pub details: Option<String>,
}

impl Friendly {
    fn new(headline: impl Into<String>, action: Option<String>, raw: &str) -> Friendly {
        let headline = sentence(&headline.into());
        let raw = raw.trim();
        let details = (!raw.is_empty() && !same_words(raw, &headline)).then(|| raw.to_string());
        Friendly {
            headline,
            action: action.map(|a| sentence(&a)),
            details,
        }
    }

    /// The headline inside a sentence: a small first letter, unless it starts a name such as
    /// `PR-12` or `API`, and no period at the end.
    pub fn inline(&self) -> String {
        let text = self.headline.trim_end_matches('.');
        if NAMES.iter().any(|name| {
            text.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with([' ', ',', ':', '.']))
        }) {
            return text.to_string();
        }
        let mut chars = text.chars();
        match chars.next() {
            Some(c) if chars.clone().next().is_some_and(char::is_lowercase) => {
                c.to_lowercase().collect::<String>() + chars.as_str()
            }
            Some(c) => c.to_string() + chars.as_str(),
            None => String::new(),
        }
    }

    /// The action for the command line: the keys of the app become the commands of the ticket.
    pub fn action_for_command_line(&self, key: &str) -> Option<String> {
        self.action.as_ref().map(|action| {
            action
                .replace("Press r ", &format!("Run `vision retry {key}` "))
                .replace("press r", &format!("run `vision retry {key}`"))
                .replace("Press o ", &format!("Run `vision open {key}` "))
                .replace(", or r ", &format!(", or `vision retry {key}` "))
        })
    }

    /// The headline and the action as one text, such as for a notice of one line.
    pub fn short(&self) -> String {
        match &self.action {
            Some(action) => format!("{} {action}", self.headline),
            None => self.headline.clone(),
        }
    }
}

/// The friendly words of a raw reason.
pub fn explain(raw: &str) -> Friendly {
    let text = without_flag(raw.trim().trim_start_matches("error: ").trim());
    if text.is_empty() {
        return Friendly::new("Something went wrong, and Vision gave no reason", None, raw);
    }
    // A job before a step, or a job of an end fact: the context, then the cause.
    if let Some((job, step, rest)) = job_before_step(text) {
        let (cause, action) = job_cause(job, rest);
        return Friendly::new(
            format!("Before the step {step}, the job {job} failed: {cause}"),
            action.or_else(|| Some(TRY_AGAIN.into())),
            raw,
        );
    }
    if let Some(rest) = text.strip_prefix("the end fact job:") {
        let job = rest.split_whitespace().next().unwrap_or("");
        let cause = rest
            .split_once(&format!("the job {job} did not pass at "))
            .and_then(|(_, after)| after.split_once(": "))
            .map_or(rest, |(_, cause)| cause);
        let (cause, action) = job_cause(job, cause);
        let headline = if rest.contains("after a resume") {
            format!("The job {job} still fails after the agent tried again: {cause}")
        } else {
            format!("The job {job} failed: {cause}")
        };
        let action = action.or_else(|| {
            Some(format!(
                "Read {job}.md in the folder of the ticket. Then press r to try the step again"
            ))
        });
        return Friendly::new(headline, action, raw);
    }
    if let Some(rest) = text.strip_prefix("the end fact commits did not hold") {
        let again = if rest.contains("after a resume") {
            ", also after a second try"
        } else {
            ""
        };
        return Friendly::new(
            format!("The agent finished the step but made no commit{again}"),
            Some("Press o to look at its session, or r to try the step again".into()),
            raw,
        );
    }
    if let Some(friendly) = cap(text, raw) {
        return friendly;
    }
    if let Some(friendly) = shadow(text, raw) {
        return friendly;
    }
    if let Some(friendly) = unrouted(text, raw) {
        return friendly;
    }
    if let Some(friendly) = wait_limit(text, raw) {
        return friendly;
    }
    if let Some(friendly) = stop_line(text, raw) {
        return friendly;
    }
    if let Some(friendly) = task_session(text, raw) {
        return friendly;
    }
    if let Some(friendly) = discuss_off(text, raw) {
        return friendly;
    }
    if let Some((verb, rest)) = text.split_once(" was refused by the size gate: ") {
        let (lines, limit) = numbers_of(rest);
        let headline = match (lines, limit) {
            (Some(lines), Some(limit)) => format!(
                "Vision did not run {verb}: the change has {lines} lines, and the limit is {limit}"
            ),
            _ => format!("Vision did not run {verb}: the change is larger than the limit"),
        };
        return Friendly::new(
            headline,
            Some("Split the ticket, or raise gates.max_diff_lines in ~/.vision/config.toml".into()),
            raw,
        );
    }
    if let Some((verb, gate)) = text
        .split_once(" was refused by the ")
        .and_then(|(verb, rest)| rest.split_once(" gate").map(|(gate, _)| (verb, gate)))
    {
        return Friendly::new(
            format!("Vision did not run {verb}, because the {gate} gate refused it"),
            Some("Read the details, fix the cause, then press r to try the step again".into()),
            raw,
        );
    }
    if let Some(rest) = text.strip_prefix("deploy.merge failed: the merge in ") {
        let place = rest.split(' ').next().unwrap_or(".vision/merge");
        return Friendly::new(
            "The merge into the staging branch has conflicts that nobody resolved",
            Some(format!(
                "Resolve each conflict in {place} of the clone, commit the merge, then press r"
            )),
            raw,
        );
    }
    if let Some(rest) = text.strip_prefix("deploy failed: conflict: ") {
        let into = rest
            .split_once(" does not merge into ")
            .map(|(_, after)| after.split(':').next().unwrap_or(after).trim());
        let headline = match into {
            Some(branch) => format!("The branch does not merge into {branch}: a merge conflict"),
            None => "The deploy stopped on a merge conflict".to_string(),
        };
        return Friendly::new(
            headline,
            Some("Merge it by hand, or fix the branch, then press r".into()),
            raw,
        );
    }
    if let Some(rest) = text.strip_prefix("tracker.move failed: no transition of ") {
        if let Some((key, moves)) = rest.split_once(" leads from ") {
            let moves = moves.split(". The transitions").next().unwrap_or(moves);
            if let Some((from, to)) = moves.split_once(" to ") {
                return Friendly::new(
                    format!("Jira has no transition that moves {key} from {from} to {to}"),
                    Some(format!(
                        "Move {key} in Jira by hand, or fix statuses in [adapter] of ~/.vision/config.toml"
                    )),
                    raw,
                );
            }
        }
    }
    if text.contains("got the signal 15") || text.contains("got the signal 9") {
        let who = text
            .strip_prefix("the member ")
            .and_then(|r| r.split(' ').next())
            .map(|m| format!("The turn of {m}"))
            .unwrap_or_else(|| "A turn".into());
        return Friendly::new(
            format!("{who} was killed before it ended, as when the Mac restarts"),
            Some(TRY_AGAIN.into()),
            raw,
        );
    }
    // A turn in a pane that showed the setup of Claude Code (crate::turn::pane::LOGGED_OUT).
    if text.contains("Claude Code is logged out: its setup screen waits in the pane") {
        return Friendly::new(
            "Claude Code is logged out: its setup screen waited in the pane, so the turn did not start",
            Some(LOG_IN.into()),
            raw,
        );
    }
    // Any other turn that failed on the Claude login (section 11.10).
    if crate::turn::login_problem(text) {
        return Friendly::new(
            "The Claude login failed, so the turn stopped",
            Some(LOG_IN.into()),
            raw,
        );
    }
    if text.contains("Request timed out") {
        return Friendly::new(
            "The Claude API did not answer in time",
            Some("Wait a few minutes, then press r to try again".into()),
            raw,
        );
    }
    if let Some(friendly) = secret_command(text, raw) {
        return friendly;
    }
    if let Some(friendly) = missing_secret(text, raw) {
        return friendly;
    }
    if let Some((job, rest)) = text
        .strip_prefix("the job ")
        .and_then(|r| r.split_once(" did not pass: "))
    {
        let job = job.split_whitespace().next().unwrap_or(job);
        let (cause, action) = job_cause(job, rest);
        return Friendly::new(format!("The job {job} failed: {cause}"), action, raw);
    }
    if text.contains(" did not end in ") && text.contains("killed it") {
        return Friendly::new(
            first_clause(text),
            Some("Raise its timeout in adapter.toml if it needs more time, then press r".into()),
            raw,
        );
    }
    // A short reason of one line reads well as it is. A long one gives its first clause, and
    // the details keep the rest.
    if text.lines().count() <= 1 && text.chars().count() <= SHORT_REASON {
        return Friendly::new(text, None, raw);
    }
    Friendly::new(headline_of(text), action_of(text), raw)
}

/// The words that start an instruction to the person, such as `Run `vision init` first`.
const IMPERATIVES: [&str; 22] = [
    "Run ", "Add ", "Set ", "Fix ", "Make ", "Merge ", "Resolve ", "Name ", "Start ", "Press ",
    "Turn ", "Wait ", "Open ", "Install ", "Remove ", "Raise ", "Split ", "Move ", "Unlock ",
    "Use ", "Give ", "Read ",
];

/// The first clause of the first line. A clause of one or two words, such as a ticket key,
/// takes the next clause with it: `DEMO-15: no clone is free`.
fn headline_of(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let line = line.split(". ").next().unwrap_or(line);
    let mut clauses = line.split(": ").filter(|c| !c.trim().is_empty());
    let mut headline = clauses.next().unwrap_or("").trim().to_string();
    while headline.split_whitespace().count() < 3 {
        match clauses.next() {
            Some(next) => headline = format!("{headline}: {}", next.trim()),
            None => break,
        }
    }
    headline.trim_end_matches(':').to_string()
}

/// The last sentence of the text that tells the person what to do.
fn action_of(text: &str) -> Option<String> {
    text.lines()
        .flat_map(|line| line.split(". "))
        .map(|s| s.trim().trim_end_matches('.'))
        .filter(|s| IMPERATIVES.iter().any(|w| s.starts_with(w)))
        .last()
        .map(str::to_string)
}

/// The longest reason that the headline shows whole.
const SHORT_REASON: usize = 140;

/// Names that keep their capital letter inside a sentence.
const NAMES: [&str; 4] = ["Vision", "Jira", "GitHub", "Claude"];

/// The reason without the flag that a list of needs puts first, such as `needs-you at the step
/// comments: `.
fn without_flag(text: &str) -> &str {
    if let Some((head, rest)) = text.split_once(": ") {
        if let Some((flag, _step)) = head.split_once(" at the step ") {
            if !flag.is_empty() && flag.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
                return rest.trim();
            }
        }
    }
    text
}

/// The usual action after a stop of a step.
const TRY_AGAIN: &str = "Press r to try the step again";

/// The action after a login stop: the tick starts the step again after a Claude turn works
/// (section 11.10).
const LOG_IN: &str = "Run `claude` in a terminal. If it asks for a login, log in. When a Claude turn works again, Vision starts the step again by itself. To start it now, press r";

/// `the job J before the step S did not pass: REST`.
fn job_before_step(text: &str) -> Option<(&str, &str, &str)> {
    let rest = text.strip_prefix("the job ")?;
    let (job, rest) = rest.split_once(" before the step ")?;
    let (step, rest) = rest.split_once(" did not pass: ")?;
    Some((job, step, rest))
}

/// Why a job failed, as a phrase for the end of a sentence, and an action when a rule knows
/// one: a missing secret, a time limit, the last line of its error, or what the job said.
fn job_cause(job: &str, text: &str) -> (String, Option<String>) {
    if let Some(inner) = adapter_job_text(text) {
        return job_cause(job, &inner);
    }
    if let Some(name) = missing_secret_name(text) {
        return (
            format!("it needs the secret {name}, and Vision cannot get it"),
            Some(secret_action(&name)),
        );
    }
    if let Some((_, rest)) = text.split_once(" did not end in ") {
        let secs = rest
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<u64>().ok());
        let limit = match secs {
            Some(s) if s >= 120 => format!("{} minutes", s / 60),
            Some(s) => format!("{s} seconds"),
            None => "its time limit".into(),
        };
        return (
            format!("it ran longer than its limit of {limit}, so Vision stopped it"),
            Some("Raise its timeout in adapter.toml if it needs more time, then press r".into()),
        );
    }
    if let Some((_, rest)) = text.split_once("failed with the exit code ") {
        let code = rest
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or("");
        let why = rest
            .split_once("standard error:")
            .map(|(_, err)| last_error_line(err))
            .filter(|l| !l.is_empty());
        return match why {
            Some(why) => (trim_period(&why).to_string(), None),
            None => (format!("its command ended with the exit code {code}"), None),
        };
    }
    // The job base-merge on a branch that holds the base already.
    if text.contains("so there is nothing to merge") {
        let cause = text.split(". ").next().unwrap_or(text);
        return (
            trim_period(cause).to_string(),
            Some("GitHub can show an old conflict for a few minutes after a push. Wait a few minutes, then press r".into()),
        );
    }
    // `the precheck failed at abc123: jest failed ...` -> `jest failed ...`
    let cause = text
        .strip_prefix(&format!("the {job} failed at "))
        .and_then(|rest| rest.split_once(": "))
        .map_or(text, |(_, cause)| cause);
    let cause = cause.split(". ").next().unwrap_or(cause).trim();
    (trim_period(cause).to_string(), None)
}

/// The text of a job of the adapter that failed, such as `X already holds main at abc, so there
/// is nothing to merge`. The script of the adapter writes the text to its standard error and
/// exits with a failure, so the reason wraps the text: `bin/job failed with exit code 1. The last
/// lines of its standard error:` and the lines. The last line is the text of the job.
fn adapter_job_text(text: &str) -> Option<String> {
    let (_, rest) = text.split_once(" failed with exit code ")?;
    let (_, err) = rest.split_once(". The last lines of its standard error:")?;
    Some(last_error_line(err)).filter(|l| !l.is_empty())
}

/// `the step S reached its cap NAME = V: this is entry N. ...`.
fn cap(text: &str, raw: &str) -> Option<Friendly> {
    let rest = text.strip_prefix("the step ")?;
    let (step, rest) = rest.split_once(" reached its cap ")?;
    let (setting, rest) = rest.split_once(" = ")?;
    let limit = rest.split(':').next()?.trim();
    let entry = rest
        .split_once("this is entry ")
        .and_then(|(_, after)| after.split(|c: char| !c.is_ascii_digit()).next())
        .unwrap_or("?");
    let open = rest
        .split_once("Open: ")
        .map(|(_, o)| o.trim_end_matches('.'));
    let headline = format!(
        "The step {step} came back {entry} times, and its limit is {limit}, so Vision stopped the loop"
    );
    let action = match open {
        Some(open) => format!(
            "It still lists: {open}. Answer these items, then press r, or raise caps.{setting} in ~/.vision/config.toml"
        ),
        None => format!(
            "Nothing open is listed, so look at the pull request first. Then press r to try once more, or raise caps.{setting} in ~/.vision/config.toml"
        ),
    };
    Some(Friendly::new(headline, Some(action), raw))
}

/// `the step S watches W, and its value `V` is in neither on nor wait, so nothing moves the
/// ticket`. The value `conflict` of the review is a pull request that conflicts with its base.
fn unrouted(text: &str, raw: &str) -> Option<Friendly> {
    let rest = text.strip_prefix("the step ")?;
    let (step, rest) = rest.split_once(" watches ")?;
    let (watch, rest) = rest.split_once(", and its value `")?;
    let (value, rest) = rest.split_once('`')?;
    if !rest.starts_with(" is in neither on nor wait") {
        return None;
    }
    if value == "conflict" {
        return Some(Friendly::new(
            format!("The pull request conflicts with its base branch, so the step {step} cannot go on"),
            Some("Merge the base branch into the branch of the ticket, resolve each conflict, and push the branch. Then press r".into()),
            raw,
        ));
    }
    Some(Friendly::new(
        format!("The step {step} got the value `{value}` of {watch}, and no route of the step names it, so the ticket does not move"),
        Some(format!(
            "Fix the outside state, or add `{value}` to on or wait of the step {step} in adapter.toml. Then press r"
        )),
        raw,
    ))
}

/// `the step S watched W for N s, above its limit of L s. The last value: V`, and for a step
/// with `at_limit`, `. At the limit, P was X.` and the sentence of a late wait: such a step
/// keeps watching under its flag. A wait for a deploy names the environment, because the cause
/// is then outside Vision.
fn wait_limit(text: &str, raw: &str) -> Option<Friendly> {
    let late = crate::pipeline::decide::is_late(text);
    let text = text.replace(&format!(". {}", crate::pipeline::decide::LATE_SENTENCE), "");
    let rest = text.strip_prefix("the step ")?;
    let (step, rest) = rest.split_once(" watched ")?;
    let (watch, rest) = rest.split_once(" for ")?;
    let (_, rest) = rest.split_once(" s, above its limit of ")?;
    let (limit, rest) = rest.split_once(" s.")?;
    let (_, value) = rest.split_once("The last value: ")?;
    let (value, at_limit) = match value.split_once(". At the limit, ") {
        Some((value, second)) => (value, second.split_once(" was ")),
        None => (value, None),
    };
    let value = value.trim().trim_end_matches('.');
    let at_limit = at_limit.map(|(path, v)| (path.trim(), v.trim().trim_end_matches('.')));
    let limit = limit
        .trim()
        .parse::<u64>()
        .map_or_else(|_| "its time limit".to_string(), plain_time);
    if let Some(env) = watch
        .strip_prefix("envs.")
        .and_then(|w| w.strip_suffix(".deployed"))
    {
        // The version page of the env is the second look of such a step.
        let page = format!("envs.{env}.running");
        let also = match at_limit {
            Some((path, "false")) if path == page => {
                ", and its version page shows an older commit".to_string()
            }
            Some((path, _)) if path == page => {
                ", and Vision could not read a commit on its version page".to_string()
            }
            Some((path, v)) => format!(", and {path} was `{v}` at the limit"),
            None => String::new(),
        };
        if late {
            return Some(Friendly::new(
                format!("{env} did not run the head of the ticket in {limit}{also}. The step {step} keeps watching, and moves the ticket on by itself when {env} runs it"),
                Some(format!(
                    "Find out why {env} did not deploy, for example in its deploy job. You can also press r to wait again with a new limit"
                )),
                raw,
            ));
        }
        return Some(Friendly::new(
            format!("{env} did not run the head of the ticket in {limit}{also}, so the step {step} stopped waiting"),
            Some(format!(
                "Find out why {env} did not deploy, for example in its deploy job. Then press r to wait again"
            )),
            raw,
        ));
    }
    let mut seen = if value == "not observed yet" {
        "Vision never observed its value".to_string()
    } else {
        format!("its value stayed `{value}`")
    };
    if let Some((path, v)) = at_limit {
        seen.push_str(&format!(", and {path} was `{v}` at the limit"));
        if late {
            return Some(Friendly::new(
                format!("The step {step} waited {limit} for {watch}, and {seen}. It keeps watching, and moves the ticket on by itself when {watch} or {path} gets a value of on"),
                Some(format!(
                    "Find out why {watch} does not change. You can also press r to wait again, or raise the limit of the step {step} in adapter.toml"
                )),
                raw,
            ));
        }
    }
    Some(Friendly::new(
        format!("The step {step} waited {limit} for {watch}, and {seen}"),
        Some(format!(
            "Find out why {watch} does not change. Then press r to wait again, or raise the limit of the step {step} in adapter.toml"
        )),
        raw,
    ))
}

/// `the step S found the stop line `L` in D, so the person decides: run `vision retry K --step
/// STEP` or `vision stop K``. A check step leaves the decision to the person, and a retry reads
/// the document again, so the action names each way on. With `stop_retry`, the reason says ``run
/// `vision retry K` to go on at the step T`` first, and `r` goes there.
fn stop_line(text: &str, raw: &str) -> Option<Friendly> {
    let rest = text.strip_prefix("the step ")?;
    let (step, rest) = rest.split_once(" found the stop line `")?;
    let (line, rest) = rest.split_once("` in ")?;
    let (doc, rest) = rest.split_once(", so the person decides")?;
    let (ways, rest) = rest.split_once("`vision stop ")?;
    let key = rest.split('`').next()?;
    let to = ways
        .split_once("` to go on at the step ")
        .and_then(|(_, rest)| rest.split_once(", "))
        .map(|(to, _)| to);
    let first = match to {
        Some(to) => format!("press r to go on at the step {to}"),
        None => "change the line and press r".to_string(),
    };
    Some(Friendly::new(
        format!("The step {step} found the stop line `{line}` in {doc}, so you decide how the ticket goes on"),
        Some(format!(
            "Read {doc} in the folder of the ticket. Then {first}, move the ticket with `vision retry {key} --step STEP`, or stop it with `vision stop {key}`"
        )),
        raw,
    ))
}

/// Why the session of the fix of a Vision task did not open (section 11.9): Herdr is off, or a
/// different task is in work.
fn task_session(text: &str, raw: &str) -> Option<Friendly> {
    if let Some(rest) = text.strip_prefix("the session of the Vision task ") {
        let (id, _) = rest.split_once(" opens only in a tab of Herdr.app")?;
        return Some(Friendly::new(
            format!("The session of the fix of {id} opens only in a tab of Herdr.app, and Herdr is off in config.toml"),
            Some(format!(
                "Set enabled = true under [herdr] in config.toml, or run `vision task open {id}` in a terminal"
            )),
            raw,
        ));
    }
    let rest = text.strip_prefix("the Vision task ")?;
    let (other, rest) = rest.split_once(" is in work now, and only one fix runs at a time. ")?;
    let (id, _) = rest.split_once(" opens after ")?;
    Some(Friendly::new(
        format!("{other} is in work now, and only one Vision task is fixed at a time"),
        Some(format!(
            "{id} opens when the session of {other} ends its task with `vision task done {other}`"
        )),
        raw,
    ))
}

/// `the session about KEY opens only in a tab of Herdr.app, and [herdr] enabled is false in
/// config.toml`: `C` of a card, or `vision discuss KEY --herdr`, with Herdr off. The same for
/// the session to unblock the tickets: `U`, or `vision unblock --herdr`.
fn discuss_off(text: &str, raw: &str) -> Option<Friendly> {
    if text.starts_with("the session to unblock the tickets opens only in a tab of Herdr.app") {
        return Some(Friendly::new(
            "Your session to unblock the tickets opens only in a tab of Herdr.app, and Herdr is off in config.toml",
            Some("Set enabled = true under [herdr] in config.toml, or run `vision unblock` in a terminal".into()),
            raw,
        ));
    }
    let rest = text.strip_prefix("the session about ")?;
    let (key, _) = rest.split_once(" opens only in a tab of Herdr.app")?;
    Some(Friendly::new(
        format!("Your session about {key} opens only in a tab of Herdr.app, and Herdr is off in config.toml"),
        Some(format!(
            "Set enabled = true under [herdr] in config.toml, or run `vision discuss {key}` in a terminal"
        )),
        raw,
    ))
}

/// A time in words: `45 seconds`, `90 minutes`, or `2 hours`.
fn plain_time(secs: u64) -> String {
    match secs {
        s if s >= 7200 && s % 3600 == 0 => format!("{} hours", s / 3600),
        s if s >= 120 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

/// `V is in the mode shadow: ... Run `vision promote V` ...`.
fn shadow(text: &str, raw: &str) -> Option<Friendly> {
    let at = text.find(" is in the mode shadow")?;
    let verb = text[..at].rsplit([' ', ':']).next().unwrap_or("").trim();
    if verb.is_empty() {
        return None;
    }
    Some(Friendly::new(
        format!("{verb} is in the mode shadow, so Vision only recorded what it would do"),
        Some(format!(
            "Run `vision promote {verb}` so that it asks you before it runs, then press r"
        )),
        raw,
    ))
}

/// The name of a secret that a text says is missing: `X is not in [secrets]`, or `the secret X
/// ... which is not set` or `is empty`.
fn missing_secret_name(text: &str) -> Option<String> {
    if let Some(at) = text.find(" is not in [secrets]") {
        return text[..at]
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .filter(|n| !n.is_empty())
            .map(str::to_string);
    }
    let (_, rest) = text.split_once("the secret ")?;
    if !(rest.contains("which is not set") || rest.contains("is empty")) {
        return None;
    }
    rest.split_whitespace().next().map(str::to_string)
}

fn secret_action(name: &str) -> String {
    format!(
        "Add {name} to [secrets] in ~/.vision/config.toml, such as {name} = {{ env = \"VARIABLE\" }}, then press r"
    )
}

fn missing_secret(text: &str, raw: &str) -> Option<Friendly> {
    let name = missing_secret_name(text)?;
    Some(Friendly::new(
        format!("A script needs the secret {name}, and Vision cannot get it"),
        Some(secret_action(&name)),
        raw,
    ))
}

/// The command of a secret that did not end, such as a locked Keychain.
fn secret_command(text: &str, raw: &str) -> Option<Friendly> {
    let (_, rest) = text.split_once("the command of the secret ")?;
    let name = rest.split_whitespace().next()?;
    if !rest.contains("did not end") {
        return None;
    }
    Some(Friendly::new(
        format!("Vision could not read the secret {name}: its command did not answer in time"),
        Some("If the Mac is locked, unlock it. The next pass tries again".into()),
        raw,
    ))
}

/// The last useful line of standard error: no path prefix of a shell, no line number, and no
/// variable name that the message repeats.
fn last_error_line(err: &str) -> String {
    let line = err
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("");
    // `/path/to/script: line 9: NAME: message` -> `message`
    let mut parts: Vec<&str> = line.split(": ").collect();
    while parts.len() > 1 {
        let first = parts[0];
        let is_path = first.starts_with('/') || first.starts_with("~/");
        let is_line = first.starts_with("line ") && first[5..].chars().all(|c| c.is_ascii_digit());
        let is_name = first.chars().all(|c| c.is_ascii_uppercase() || c == '_');
        if is_path || is_line || is_name {
            parts.remove(0);
        } else {
            break;
        }
    }
    parts.join(": ")
}

/// The numbers of a size gate text: the changed lines, then the limit.
fn numbers_of(text: &str) -> (Option<u64>, Option<u64>) {
    let numbers: Vec<u64> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect();
    (numbers.first().copied(), numbers.get(1).copied())
}

/// The text up to the first `: `, or the first sentence.
fn first_clause(text: &str) -> String {
    let clause = text.split(": ").next().unwrap_or(text);
    let clause = clause.split(". ").next().unwrap_or(clause);
    clause.trim().to_string()
}

fn trim_period(text: &str) -> &str {
    text.trim_end_matches('.')
}

/// A sentence: a capital first letter and one period at the end.
fn sentence(text: &str) -> String {
    let text = text.trim();
    // An identifier, such as `git.push` or `job_run`, keeps its case.
    let first = text.split_whitespace().next().unwrap_or("");
    let identifier = first.contains(['.', '_', '/', '`']);
    let mut chars = text.chars();
    let mut out = match chars.next() {
        Some(c) if identifier => c.to_string() + chars.as_str(),
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => return String::new(),
    };
    // A sentence that ends in code, such as `vision init`, gets its period too.
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// True when the two texts have the same words, case and the last period aside.
fn same_words(a: &str, b: &str) -> bool {
    let norm = |t: &str| t.trim().trim_end_matches('.').to_lowercase();
    norm(a) == norm(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_secret_of_a_job_before_a_step_says_what_to_add() {
        let raw = "the job regression before the step regression did not pass: the command of the job regression failed with the exit code 1. The last lines of its standard error:\n  /home/me/.vision/adapters/x/bin/check-runs: line 9: CI_USER: CI_USER is not in [secrets]";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "Before the step regression, the job regression failed: it needs the secret CI_USER, and Vision cannot get it."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("Add CI_USER to [secrets] in ~/.vision/config.toml, such as CI_USER = { env = \"VARIABLE\" }, then press r.")
        );
        assert_eq!(f.details.as_deref(), Some(raw));
    }

    #[test]
    fn a_base_merge_with_nothing_to_merge_says_to_wait_for_github() {
        let f = explain("needs-you at the step merge-base-review: the job base-merge before the step merge-base-review did not pass: vision-DEMO-3 already holds main at 0123456789ab, so there is nothing to merge. If the pull request still shows a conflict, GitHub did not see the last push yet: run the step again in a few minutes");
        assert_eq!(
            f.headline,
            "Before the step merge-base-review, the job base-merge failed: vision-DEMO-3 already holds main at 0123456789ab, so there is nothing to merge."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("GitHub can show an old conflict for a few minutes after a push. Wait a few minutes, then press r.")
        );
        // The script of the adapter wraps the text of the job in the reason.
        let wrapped = explain("needs-you at the step merge-base-review: the job base-merge before the step merge-base-review did not pass: bin/job failed with exit code 1. The last lines of its standard error:\n  vision-DEMO-3 already holds main at 0123456789ab, so there is nothing to merge. If the pull request still shows a conflict, GitHub did not see the last push yet: run the step again in a few minutes");
        assert_eq!(wrapped.headline, f.headline);
        assert_eq!(wrapped.action, f.action);
        assert_eq!(
            explain("the job ci-log before the step fix-ci-review did not pass: bin/job failed with exit code 1. The last lines of its standard error:\n  unexpected error: TimeoutError: timed out").headline,
            "Before the step fix-ci-review, the job ci-log failed: unexpected error: TimeoutError: timed out."
        );
        // A script that crashed: the last line of its standard error says why.
        assert_eq!(
            explain("the job ci-log before the step fix-ci-review did not pass: bin/job failed with exit code 1. The last lines of its standard error:\n  Traceback (most recent call last):\n    File \"/x/bin/job\", line 9, in <module>\n  TimeoutError: timed out").headline,
            "Before the step fix-ci-review, the job ci-log failed: TimeoutError: timed out."
        );
        // A script that failed with no standard error keeps the words of the script.
        assert_eq!(
            explain("the job ci-log before the step fix-ci-review did not pass: bin/job failed with exit code 1").headline,
            "Before the step fix-ci-review, the job ci-log failed: bin/job failed with exit code 1."
        );
    }

    #[test]
    fn a_turn_at_the_setup_of_claude_code_says_to_log_in() {
        let raw = format!(
            "the turn 20261202T225822Z-DEMO-3-comments-136 failed: error: {}",
            crate::turn::pane::LOGGED_OUT
        );
        let f = explain(&raw);
        assert_eq!(
            f.headline,
            "Claude Code is logged out: its setup screen waited in the pane, so the turn did not start."
        );
        assert_eq!(
            f.action_for_command_line("DEMO-3").as_deref(),
            Some("Run `claude` in a terminal. If it asks for a login, log in. When a Claude turn works again, Vision starts the step again by itself. To start it now, run `vision retry DEMO-3`.")
        );
    }

    #[test]
    fn a_turn_that_failed_on_the_claude_login_says_that_the_step_starts_again_by_itself() {
        for raw in [
            "the turn 20261219T182447Z-DEMO-12-review-6 failed: error: Claude stopped with the API error `authentication_failed`: Please run /login · API Error: 401 OAuth access token has expired. Re-authenticate to continue.",
            "the member critic of the step review: the turn 20261219T182447Z-DEMO-12-review-6 failed: error: the session ended with the error result `success`: Failed to authenticate. API Error: 401 OAuth access token has expired. Re-authenticate to continue.",
        ] {
            let f = explain(raw);
            assert_eq!(f.headline, "The Claude login failed, so the turn stopped.", "{raw}");
            assert_eq!(
                f.action.as_deref(),
                Some("Run `claude` in a terminal. If it asks for a login, log in. When a Claude turn works again, Vision starts the step again by itself. To start it now, press r.")
            );
            assert_eq!(f.details.as_deref(), Some(raw));
        }
    }

    #[test]
    fn a_failed_job_gives_the_last_line_of_its_error_without_the_path() {
        let raw = "the job browser before the step qa-void did not pass: the command of the job browser failed with the exit code 1. The last lines of its standard error:\n  [browse] Starting\n  /x/bin/browser-start: line 4: the browser did not start on port 9222";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "Before the step qa-void, the job browser failed: the browser did not start on port 9222."
        );
        assert_eq!(f.action.as_deref(), Some("Press r to try the step again."));
    }

    #[test]
    fn a_cap_names_the_loop_and_the_setting() {
        let f = explain(
            "the step comments reached its cap comments = 3: this is entry 5. Nothing open is listed",
        );
        assert_eq!(
            f.headline,
            "The step comments came back 5 times, and its limit is 3, so Vision stopped the loop."
        );
        assert!(f
            .action
            .as_deref()
            .unwrap()
            .contains("raise caps.comments in ~/.vision/config.toml"));
        let open = explain("the step comments reached its cap comments = 3: this is entry 4. Open: 2 review comments");
        assert!(open
            .action
            .as_deref()
            .unwrap()
            .starts_with("It still lists: 2 review comments."));
        // A count that started again (cap_restart) gives its own entry first.
        let again = explain("the step review-lanes reached its cap review_rounds = 3: this is entry 4 since the count started again at entry 3, and entry 6 in all. Nothing open is listed");
        assert_eq!(
            again.headline,
            "The step review-lanes came back 4 times, and its limit is 3, so Vision stopped the loop."
        );
    }

    #[test]
    fn a_shadowed_verb_says_how_to_promote_it() {
        let f = explain("tracker.move before the step refine: shadowed: tracker.move is in the mode shadow: the executor recorded what it would do, and called nothing. Run `vision promote tracker.move` to ask before it runs");
        assert_eq!(
            f.headline,
            "tracker.move is in the mode shadow, so Vision only recorded what it would do."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("Run `vision promote tracker.move` so that it asks you before it runs, then press r.")
        );
    }

    #[test]
    fn the_size_gate_gives_the_numbers() {
        let f = explain("git.push was refused by the size gate: the diff changes 6000 lines, more than gates.max_diff_lines (3000). Split the change into smaller tickets, or raise gates.max_diff_lines in config.toml");
        assert_eq!(
            f.headline,
            "Vision did not run git.push: the change has 6000 lines, and the limit is 3000."
        );
    }

    #[test]
    fn merges_transitions_kills_and_timeouts_have_their_words() {
        assert_eq!(
            explain("deploy.merge failed: the merge in .vision/merge/void is not committed. Resolve each conflict, then commit the merge").headline,
            "The merge into the staging branch has conflicts that nobody resolved."
        );
        assert_eq!(
            explain("deploy failed: conflict: abc does not merge into staging-void: Merge conflict. Merge it by hand, or fix the branch").headline,
            "The branch does not merge into staging-void: a merge conflict."
        );
        assert_eq!(
            explain("tracker.move failed: no transition of PR-1 leads from In Testing to Ready for Regression. The transitions: Closed -> Closed").headline,
            "Jira has no transition that moves PR-1 from In Testing to Ready for Regression."
        );
        assert_eq!(
            explain("the member cr-correctness of the step review-lanes: the turn x failed: killed: the supervisor got the signal 15").headline,
            "The turn of cr-correctness was killed before it ended, as when the Mac restarts."
        );
        assert_eq!(
            explain("the session ended with the error result `success`: Request timed out.")
                .headline,
            "The Claude API did not answer in time."
        );
        assert_eq!(
            explain("the secrets of [secrets] could not be read, so no entry is written: the command of the secret FORGE_TOKEN did not end in 30 s. Fix it in [secrets] of config.toml").headline,
            "Vision could not read the secret FORGE_TOKEN: its command did not answer in time."
        );
    }

    #[test]
    fn a_watched_value_that_no_route_names_says_what_to_do() {
        let raw = "needs-you at the step ready-to-merge: the step ready-to-merge watches review.state, and its value `conflict` is in neither on nor wait, so nothing moves the ticket. Fix the outside state or adapter.toml, then run vision retry";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "The pull request conflicts with its base branch, so the step ready-to-merge cannot go on."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("Merge the base branch into the branch of the ticket, resolve each conflict, and push the branch. Then press r.")
        );
        assert_eq!(f.details.as_deref(), Some(raw));
        assert_eq!(
            f.action_for_command_line("DEMO-12").as_deref(),
            Some("Merge the base branch into the branch of the ticket, resolve each conflict, and push the branch. Then run `vision retry DEMO-12`.")
        );
        let other = explain("the step look watches pr.draft, and its value `none` is in neither on nor wait, so nothing moves the ticket. Fix the outside state or adapter.toml, then run vision retry");
        assert_eq!(
            other.headline,
            "The step look got the value `none` of pr.draft, and no route of the step names it, so the ticket does not move."
        );
        assert_eq!(
            other.action.as_deref(),
            Some("Fix the outside state, or add `none` to on or wait of the step look in adapter.toml. Then press r.")
        );
    }

    #[test]
    fn a_wait_past_its_limit_says_what_it_waited_for() {
        let raw = "needs-you at the step deployed-void: the step deployed-void watched envs.void.deployed for 5427 s, above its limit of 5400 s. The last value: false";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "Void did not run the head of the ticket in 90 minutes, so the step deployed-void stopped waiting."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("Find out why void did not deploy, for example in its deploy job. Then press r to wait again.")
        );
        assert_eq!(f.details.as_deref(), Some(raw));
        assert_eq!(
            f.inline(),
            "void did not run the head of the ticket in 90 minutes, so the step deployed-void stopped waiting"
        );
        assert_eq!(
            f.action_for_command_line("DEMO-12").as_deref(),
            Some("Find out why void did not deploy, for example in its deploy job. Then run `vision retry DEMO-12` to wait again.")
        );
        let ci = explain("the step ci-review watched ci.state for 7260 s, above its limit of 7200 s. The last value: running");
        assert_eq!(
            ci.headline,
            "The step ci-review waited 2 hours for ci.state, and its value stayed `running`."
        );
        assert_eq!(
            ci.action.as_deref(),
            Some("Find out why ci.state does not change. Then press r to wait again, or raise the limit of the step ci-review in adapter.toml.")
        );
        let none = explain("the step look watched pr.draft for 61 s, above its limit of 60 s. The last value: not observed yet");
        assert_eq!(
            none.headline,
            "The step look waited 60 seconds for pr.draft, and Vision never observed its value."
        );
    }

    #[test]
    fn a_wait_past_its_limit_names_its_second_look() {
        let deployed = "the step deployed-void watched envs.void.deployed for 5406 s, above its limit of 5400 s. The last value: false";
        let older = explain(&format!(
            "{deployed}. At the limit, envs.void.running was false"
        ));
        assert_eq!(
            older.headline,
            "Void did not run the head of the ticket in 90 minutes, and its version page shows an older commit, so the step deployed-void stopped waiting."
        );
        assert_eq!(
            older.action.as_deref(),
            Some("Find out why void did not deploy, for example in its deploy job. Then press r to wait again.")
        );
        let unread = explain(&format!(
            "{deployed}. At the limit, envs.void.running was none"
        ));
        assert_eq!(
            unread.headline,
            "Void did not run the head of the ticket in 90 minutes, and Vision could not read a commit on its version page, so the step deployed-void stopped waiting."
        );
        let other = explain("the step ci-review watched ci.state for 7260 s, above its limit of 7200 s. The last value: running. At the limit, ci.attempt was 3");
        assert_eq!(
            other.headline,
            "The step ci-review waited 2 hours for ci.state, and its value stayed `running`, and ci.attempt was `3` at the limit."
        );
    }

    #[test]
    fn a_late_wait_says_that_it_keeps_watching_and_moves_on_by_itself() {
        let late = crate::pipeline::decide::LATE_SENTENCE;
        let deploy = explain(&format!("the step deployed-bastion watched envs.bastion.deployed for 5439 s, above its limit of 5400 s. The last value: false. At the limit, envs.bastion.running was false. {late}"));
        assert_eq!(
            deploy.headline,
            "Bastion did not run the head of the ticket in 90 minutes, and its version page shows an older commit. The step deployed-bastion keeps watching, and moves the ticket on by itself when bastion runs it."
        );
        assert_eq!(
            deploy.action.as_deref(),
            Some("Find out why bastion did not deploy, for example in its deploy job. You can also press r to wait again with a new limit.")
        );
        assert!(
            deploy.details.as_deref().is_some_and(|d| d.ends_with(late)),
            "the details keep the raw reason: {deploy:?}"
        );
        let other = explain(&format!("the step ci-review watched ci.state for 7260 s, above its limit of 7200 s. The last value: running. At the limit, ci.attempt was 3. {late}"));
        assert_eq!(
            other.headline,
            "The step ci-review waited 2 hours for ci.state, and its value stayed `running`, and ci.attempt was `3` at the limit. It keeps watching, and moves the ticket on by itself when ci.state or ci.attempt gets a value of on."
        );
        assert_eq!(
            other.action.as_deref(),
            Some("Find out why ci.state does not change. You can also press r to wait again, or raise the limit of the step ci-review in adapter.toml.")
        );
    }

    #[test]
    fn a_session_about_a_ticket_with_herdr_off_says_how_to_open_it() {
        let raw = "error: the session about DEMO-12 opens only in a tab of Herdr.app, and [herdr] enabled is false in config.toml";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "Your session about DEMO-12 opens only in a tab of Herdr.app, and Herdr is off in config.toml."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("Set enabled = true under [herdr] in config.toml, or run `vision discuss DEMO-12` in a terminal.")
        );
    }

    #[test]
    fn a_session_of_a_vision_task_says_why_it_did_not_open() {
        let off = explain("error: the session of the Vision task V-7 opens only in a tab of Herdr.app, and [herdr] enabled is false in config.toml");
        assert_eq!(
            off.headline,
            "The session of the fix of V-7 opens only in a tab of Herdr.app, and Herdr is off in config.toml."
        );
        assert_eq!(
            off.action.as_deref(),
            Some("Set enabled = true under [herdr] in config.toml, or run `vision task open V-7` in a terminal.")
        );
        let busy = explain("error: the Vision task V-4 is in work now, and only one fix runs at a time. V-7 opens after `vision task done V-4`");
        assert_eq!(
            busy.headline,
            "V-4 is in work now, and only one Vision task is fixed at a time."
        );
        assert_eq!(
            busy.action.as_deref(),
            Some("V-7 opens when the session of V-4 ends its task with `vision task done V-4`.")
        );
    }

    #[test]
    fn a_session_to_unblock_with_herdr_off_says_how_to_open_it() {
        let raw = "error: the session to unblock the tickets opens only in a tab of Herdr.app, and [herdr] enabled is false in config.toml";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "Your session to unblock the tickets opens only in a tab of Herdr.app, and Herdr is off in config.toml."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("Set enabled = true under [herdr] in config.toml, or run `vision unblock` in a terminal.")
        );
    }

    #[test]
    fn a_session_to_unblock_with_nothing_that_waits_says_where_to_look() {
        let f = explain("error: no ticket waits for you now, so the session to unblock the tickets did not open. Run `vision needs` to see what waits");
        // A short reason of one line reads well as it is: it says what to do too.
        assert_eq!(
            f.headline,
            "No ticket waits for you now, so the session to unblock the tickets did not open. Run `vision needs` to see what waits."
        );
        assert_eq!(f.action, None);
    }

    #[test]
    fn a_stop_line_with_a_retry_step_names_the_step_of_r() {
        let raw = "the step fixed-void found the stop line `Fixed in: none` in ci-fix.md, so the person decides: run `vision retry DEMO-12` to go on at the step deployed-void, `vision retry DEMO-12 --step STEP`, or `vision stop DEMO-12`";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "The step fixed-void found the stop line `Fixed in: none` in ci-fix.md, so you decide how the ticket goes on."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("Read ci-fix.md in the folder of the ticket. Then press r to go on at the step deployed-void, move the ticket with `vision retry DEMO-12 --step STEP`, or stop it with `vision stop DEMO-12`.")
        );
        assert_eq!(
            f.action_for_command_line("DEMO-12").as_deref(),
            Some("Read ci-fix.md in the folder of the ticket. Then run `vision retry DEMO-12` to go on at the step deployed-void, move the ticket with `vision retry DEMO-12 --step STEP`, or stop it with `vision stop DEMO-12`.")
        );
    }

    #[test]
    fn a_stop_line_names_the_document_and_each_way_on() {
        let raw = "needs-you at the step fixed-void: the step fixed-void found the stop line `Fixed in: none` in ci-fix.md, so the person decides: run `vision retry DEMO-12 --step STEP` or `vision stop DEMO-12`";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "The step fixed-void found the stop line `Fixed in: none` in ci-fix.md, so you decide how the ticket goes on."
        );
        assert_eq!(
            f.action.as_deref(),
            Some("Read ci-fix.md in the folder of the ticket. Then change the line and press r, move the ticket with `vision retry DEMO-12 --step STEP`, or stop it with `vision stop DEMO-12`.")
        );
        assert_eq!(f.details.as_deref(), Some(raw));
        assert_eq!(
            f.inline(),
            "the step fixed-void found the stop line `Fixed in: none` in ci-fix.md, so you decide how the ticket goes on"
        );
        assert_eq!(
            f.action_for_command_line("DEMO-12").as_deref(),
            Some("Read ci-fix.md in the folder of the ticket. Then change the line and run `vision retry DEMO-12`, move the ticket with `vision retry DEMO-12 --step STEP`, or stop it with `vision stop DEMO-12`.")
        );
    }

    #[test]
    fn a_job_of_an_end_fact_that_fails_after_a_resume_says_so() {
        let f = explain("the end fact job:precheck did not hold after a resume: the job precheck did not pass at 66c3c9e90950: the precheck failed at 66c3c9e90950: jest failed on the changed files; 2 spec(s) fail");
        assert_eq!(
            f.headline,
            "The job precheck still fails after the agent tried again: jest failed on the changed files; 2 spec(s) fail."
        );
        assert_eq!(
            f.action.as_deref(),
            Some(
                "Read precheck.md in the folder of the ticket. Then press r to try the step again."
            )
        );
        let commits = explain("the end fact commits did not hold after a resume: the branch is still at abc: it has no commit since the start of the step");
        assert_eq!(
            commits.headline,
            "The agent finished the step but made no commit, also after a second try."
        );
    }

    #[test]
    fn the_flag_before_a_reason_of_the_list_of_needs_is_left_out() {
        let raw = "needs-you at the step comments: git.push was refused by the size gate: the diff changes 6000 lines, more than gates.max_diff_lines (3000). Split the change";
        let f = explain(raw);
        assert_eq!(
            f.headline,
            "Vision did not run git.push: the change has 6000 lines, and the limit is 3000."
        );
        assert_eq!(f.details.as_deref(), Some(raw));
        let secret = explain("needs-you at the step regression: the job regression before the step regression did not pass: the command of the job regression failed with the exit code 1. The last lines of its standard error:\n  /x/bin/check: line 9: CI_USER: CI_USER is not in [secrets]");
        assert_eq!(
            secret.headline,
            "Before the step regression, the job regression failed: it needs the secret CI_USER, and Vision cannot get it."
        );
    }

    #[test]
    fn the_command_line_names_commands_instead_of_keys() {
        let f = explain("the end fact commits did not hold: the branch is still at abc");
        assert_eq!(
            f.action_for_command_line("DEMO-12").as_deref(),
            Some("Run `vision open DEMO-12` to look at its session, or `vision retry DEMO-12` to try the step again.")
        );
        let cap = explain("the step comments reached its cap comments = 3: this is entry 4");
        assert!(cap
            .action_for_command_line("DEMO-12")
            .unwrap()
            .contains("Then run `vision retry DEMO-12` to try once more"));
    }

    #[test]
    fn the_inline_form_drops_the_capital_and_the_period() {
        assert_eq!(
            explain("the step comments reached its cap comments = 3: this is entry 5").inline(),
            "the step comments came back 5 times, and its limit is 3, so Vision stopped the loop"
        );
        assert_eq!(
            explain("PR-12 is done, so there is nothing to stop").inline(),
            "PR-12 is done, so there is nothing to stop"
        );
        assert_eq!(
            explain("git.push was refused by the size gate: the diff changes 9 lines, more than gates.max_diff_lines (5)").inline(),
            "Vision did not run git.push: the change has 9 lines, and the limit is 5"
        );
        assert_eq!(
            explain("pr.open is in the mode shadow: the executor recorded what it would do")
                .inline(),
            "pr.open is in the mode shadow, so Vision only recorded what it would do"
        );
    }

    #[test]
    fn a_long_unknown_error_gives_its_first_clause_and_its_instruction() {
        let f = explain("Vision is not set up at /work/home. Run `vision init` first\nwarning: a second line of text");
        assert_eq!(f.headline, "Vision is not set up at /work/home.");
        assert_eq!(f.action.as_deref(), Some("Run `vision init` first."));
        let take = explain("DEMO-15: no clone is free:\n  /work/clones/demo-1: DEMO-12 holds it (step build)\nAdd a clone to `clones` in config.toml, or wait until a ticket ends");
        assert_eq!(take.headline, "DEMO-15: no clone is free.");
        assert_eq!(
            take.action.as_deref(),
            Some("Add a clone to `clones` in config.toml, or wait until a ticket ends.")
        );
    }

    #[test]
    fn an_unknown_reason_keeps_its_first_clause_and_its_details() {
        let short =
            explain("the proof did not pass at 1a2b3c: test_export.py failed on the change");
        assert_eq!(
            short.headline,
            "The proof did not pass at 1a2b3c: test_export.py failed on the change."
        );
        assert_eq!(short.details, None);
        let long = format!(
            "could not read the ledger: {}",
            "the database is locked by another process. ".repeat(4)
        );
        let f = explain(&long);
        assert_eq!(f.headline, "Could not read the ledger.");
        assert_eq!(f.action, None);
        assert_eq!(f.details.as_deref(), Some(long.trim()));
        let plain = explain("the plan waits");
        assert_eq!(plain.headline, "The plan waits.");
        assert_eq!(plain.details, None, "no details that repeat the headline");
    }
}
