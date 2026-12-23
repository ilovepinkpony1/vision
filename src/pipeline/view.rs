//! The rows of the status view and the needs of the pipeline. Both read only the ledger, the
//! ticket rows, and the ticket folders, so that a broken adapter never breaks the snapshot.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use super::decide::OpFact;
use super::machine::{op_facts, visit_turns, Ticket};
use super::state::{
    clear_command, Counts, NEEDS_YOU, PAUSED, STOPPED, WAITS_FOR_LIMIT, WAITS_FOR_SLOT,
};
use crate::adapter::StepKind;
use crate::ctx::Ctx;
use crate::executor::{self, short, Outcome};
use crate::ledger::notices::NoticeRow;
use crate::ledger::{Ledger, TicketRow};
use crate::snapshot::{Need, NeedKind};
use crate::turn::{RunningTurn, TurnStatus};
use crate::util::fs::read_optional;
use crate::util::{ids, time};

/// The length of a plan hash as `vision plan` shows it.
pub const SHORT_HASH: usize = 12;

/// The hash of a plan text: sha256 of its bytes.
pub fn plan_hash(bytes: &[u8]) -> String {
    ids::sha256_hex(bytes)
}

/// One ticket row of `vision status`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TicketView {
    pub key: String,
    /// The title that the queue of the tracker gave at the take, or `None` for a ticket that was
    /// taken before the ledger kept titles.
    pub title: Option<String>,
    pub step: Option<String>,
    /// The kind of the step: turn, job, human, wait, ask, check, act, or end.
    pub kind: Option<String>,
    /// The kind of the ticket, a kind of `[kinds]` of the adapter, such as `bug`.
    pub ticket_kind: Option<String>,
    /// One line: what works now, or what the ticket waits for.
    pub now: String,
    /// The running work turn: its agent and its minutes.
    pub works: Option<Works>,
    /// The flags with their reasons and the commands that clear them.
    pub flags: Vec<FlagView>,
    /// The needs of the ticket by kind, such as `{"card": 1}`.
    pub needs: BTreeMap<String, usize>,
    pub marks: Marks,
    /// The cost of the turns of the ticket so far, in dollars.
    pub cost_usd: f64,
    pub pr: Option<i64>,
    /// The web page of the pull request of `pr`, from the last look at it. `None` before the
    /// first look, and for a forge that gives no page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// The web page of the ticket in the tracker, from the last look at it. `None` before the
    /// first look, and for a tracker that gives no page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue_url: Option<String>,
    pub branch: Option<String>,
    pub clone: Option<String>,
    pub updated: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Works {
    pub agent: String,
    pub turn: String,
    pub minutes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FlagView {
    pub flag: String,
    pub reason: String,
    pub since: Option<String>,
    /// The command that clears the flag.
    pub command: String,
}

/// The marks of a ticket, each with its commit.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Marks {
    /// The newest result of each job, such as the proof.
    pub jobs: Vec<Mark>,
    /// The CI: the newest CI check, or the state that `observe` gave last.
    pub ci: Option<Mark>,
    /// Each env with the commit that it runs.
    pub envs: BTreeMap<String, Option<String>>,
    /// Who approved the pull request.
    pub approved_by: Vec<String>,
    /// The short hash of the approved plan.
    pub plan: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Mark {
    pub name: String,
    pub result: String,
    pub commit: String,
}

/// The needs of the pipeline: each plan that waits for `vision approve-plan`, and each ticket
/// with the flag `needs-you` or `paused`. The cards, the operations, and the proposals are the
/// needs of their own modules.
pub fn needs(ctx: &Ctx, ledger: &Ledger) -> Result<Vec<Need>> {
    let mut out = Vec::new();
    for row in ledger.tickets()? {
        let Ok(ticket) = Ticket::of(row) else {
            continue;
        };
        if ticket.key.is_reserved() || ticket.counts.finished.is_some() {
            continue;
        }
        for flag in &ticket.flags {
            if flag != NEEDS_YOU && flag != PAUSED {
                continue;
            }
            let reason = ticket
                .counts
                .reasons
                .get(flag)
                .map(|r| r.reason.clone())
                .unwrap_or_else(|| default_reason(flag).to_string());
            out.push(Need {
                kind: NeedKind::Flag,
                ticket: Some(ticket.key.to_string()),
                id: flag.clone(),
                text: format!("{flag} at the step {}: {reason}", ticket.state()),
            });
        }
        if let Some(need) = plan_need(ctx, ledger, &ticket)? {
            out.push(need);
        }
    }
    Ok(out)
}

/// The tickets that the person stopped. They ask for nothing until the person continues them.
pub fn stopped_keys(ledger: &Ledger) -> Result<std::collections::BTreeSet<String>> {
    Ok(ledger
        .tickets()?
        .into_iter()
        .filter_map(|row| Ticket::of(row).ok())
        .filter(|t| t.flags.iter().any(|f| f == STOPPED))
        .map(|t| t.key.to_string())
        .collect())
}

/// The tickets that the person removed from the list with `vision remove`.
fn removed_keys(ledger: &Ledger) -> Result<std::collections::BTreeSet<String>> {
    Ok(ledger
        .tickets()?
        .iter()
        .filter(|row| Counts::of(row).removed())
        .map(|row| row.key.clone())
        .collect())
}

/// The notices that wait, without the ones of a ticket that the person removed from the list.
/// They wait again when the person brings the ticket back.
pub fn unread_notices(ledger: &Ledger) -> Result<Vec<NoticeRow>> {
    let removed = removed_keys(ledger)?;
    let mut notices = ledger.unread_notices()?;
    notices.retain(|n| !removed.contains(&n.ticket));
    Ok(notices)
}

/// Leaves out each need of a ticket that the person stopped: its flag, its plan, its writes, and
/// its questions. A notice only informs, so it stays. The flag `paused` stays too: the person
/// worked in the session with `vision open`, and Vision asks whether the ticket goes on. Of a
/// ticket that the person removed from the list, no need stays.
pub fn drop_stopped(ledger: &Ledger, needs: &mut Vec<Need>) -> Result<()> {
    let stopped = stopped_keys(ledger)?;
    let removed = removed_keys(ledger)?;
    needs.retain(|need| {
        if need
            .ticket
            .as_ref()
            .is_some_and(|key| removed.contains(key))
        {
            return false;
        }
        need.kind == NeedKind::Notice
            || (need.kind == NeedKind::Flag && need.id == PAUSED)
            || need
                .ticket
                .as_ref()
                .is_none_or(|key| !stopped.contains(key))
    });
    Ok(())
}

fn default_reason(flag: &str) -> &'static str {
    match flag {
        PAUSED => "you took over the session with vision open. Run vision retry when you are done",
        STOPPED => "you stopped it with vision stop",
        WAITS_FOR_LIMIT => "a limit of the subscription refused a turn",
        WAITS_FOR_SLOT => "no slot is free",
        _ => "a rule stopped it",
    }
}

/// The plan that waits for `vision approve-plan`: a human step with that action whose visit has
/// no approval yet, and a `plan.md` in the ticket folder.
fn plan_need(ctx: &Ctx, ledger: &Ledger, ticket: &Ticket) -> Result<Option<Need>> {
    let visit = ticket.visit();
    if visit.kind != "human" || visit.action.as_deref() != Some("approve-plan") {
        return Ok(None);
    }
    if ticket.flags.iter().any(|f| f == STOPPED) {
        return Ok(None);
    }
    let mark = super::machine::human_mark(&ticket.key, visit.seq, "approve-plan");
    if ledger.event_detail(&mark)?.is_some() {
        return Ok(None);
    }
    let Ok(bytes) = std::fs::read(ctx.paths.ticket_doc(&ticket.key, "plan.md")) else {
        return Ok(None);
    };
    let hash = plan_hash(&bytes);
    Ok(Some(Need {
        kind: NeedKind::Plan,
        ticket: Some(ticket.key.to_string()),
        id: hash[..SHORT_HASH].to_string(),
        text: format!(
            "the plan of {} waits for your approval at the step {}",
            ticket.key, visit.step
        ),
    }))
}

/// The rows of `vision status`, one for each ticket, by key.
pub fn rows(ctx: &Ctx, ledger: &Ledger, all_needs: &[Need]) -> Result<Vec<TicketView>> {
    let running = crate::turn::running_turns(ctx, ledger)?;
    rows_with(ctx, ledger, all_needs, &running, |_| true)
}

/// The rows of the tickets whose ledger row `keep` takes, by key, with the turns that run now.
/// The app takes only the tickets in progress, so that a finished ticket costs no read. The
/// costs of all tickets come from one read.
pub fn rows_with(
    ctx: &Ctx,
    ledger: &Ledger,
    all_needs: &[Need],
    running: &[RunningTurn],
    keep: impl Fn(&TicketRow) -> bool,
) -> Result<Vec<TicketView>> {
    let costs = ledger.spent_by_ticket()?;
    let now = time::now();
    let mut out = Vec::new();
    for row in ledger.tickets()? {
        if !keep(&row) {
            continue;
        }
        let cost = costs.get(&row.key).copied().unwrap_or(0.0);
        if let Some(view) = row_view(ctx, ledger, row, all_needs, running, cost, now)? {
            out.push(view);
        }
    }
    Ok(out)
}

/// The row of one ticket, with the turns that run now, or `None` when the ledger has no such
/// ticket or it is reserved. The live view reads only this row.
pub fn row_of(
    ctx: &Ctx,
    ledger: &Ledger,
    key: &str,
    all_needs: &[Need],
    running: &[RunningTurn],
) -> Result<Option<TicketView>> {
    let Some(row) = ledger.ticket(key)? else {
        return Ok(None);
    };
    let cost = ledger.spent_on_ticket(key)?;
    row_view(ctx, ledger, row, all_needs, running, cost, time::now())
}

/// The row of one ticket of the ledger, or `None` for a reserved ticket or a row that does not
/// parse.
fn row_view(
    ctx: &Ctx,
    ledger: &Ledger,
    row: TicketRow,
    all_needs: &[Need],
    running: &[RunningTurn],
    cost_usd: f64,
    now: ::time::OffsetDateTime,
) -> Result<Option<TicketView>> {
    let Ok(ticket) = Ticket::of(row.clone()) else {
        return Ok(None);
    };
    if ticket.key.is_reserved() {
        return Ok(None);
    }
    let key = ticket.key.to_string();
    let visit = ticket.visit();
    let mut needs: BTreeMap<String, usize> = BTreeMap::new();
    for need in all_needs
        .iter()
        .filter(|n| n.ticket.as_deref() == Some(&key))
    {
        *needs.entry(need_word(need.kind).to_string()).or_default() += 1;
    }
    let flags: Vec<FlagView> = ticket
        .flags
        .iter()
        .map(|flag| {
            let reason = ticket.counts.reasons.get(flag);
            FlagView {
                flag: flag.clone(),
                reason: reason
                    .map(|r| r.reason.clone())
                    .unwrap_or_else(|| default_reason(flag).to_string()),
                since: reason.map(|r| r.at.clone()),
                command: clear_command(flag, &key),
            }
        })
        .collect();
    let mine: Vec<_> = running.iter().filter(|t| t.ticket == key).collect();
    let work = mine.iter().rev().find(|t| {
        !t.agent
            .as_deref()
            .and_then(crate::models::agent)
            .is_some_and(|spec| spec.alone)
    });
    let works = work.map(|t| Works {
        agent: t.agent.clone().unwrap_or_default(),
        turn: t.id.clone(),
        minutes: t
            .started
            .as_deref()
            .and_then(|s| time::parse_rfc3339(s).ok())
            .map_or(0, |at| time::seconds_between(at, now) / 60),
    });
    let judging = mine.len() > usize::from(work.is_some());
    // A notice and an answer to look at never stop a ticket, so the line of now says what the
    // ticket does.
    let mut stopping = needs.clone();
    stopping.remove(NOTICE);
    stopping.remove(TAKEN);
    let now_text = now_line(ctx, ledger, &ticket, &works, judging, &stopping, &flags)?;
    Ok(Some(TicketView {
        key: key.clone(),
        title: row.title.clone(),
        step: row.state.clone(),
        kind: (!visit.kind.is_empty()).then(|| visit.kind.clone()),
        ticket_kind: ticket.counts.kind.clone(),
        now: now_text,
        works,
        flags,
        needs,
        marks: marks(ctx, ledger, &ticket)?,
        cost_usd,
        pr: row.pr,
        pr_url: pr_url(&ticket, row.pr),
        issue_url: issue_url(&ticket),
        branch: row.branch.clone(),
        clone: row.clone.clone(),
        updated: row.updated.clone(),
    }))
}

/// The web pages of a ticket from its last look: its pull request, and the ticket in the tracker.
pub(crate) fn web_pages(row: TicketRow) -> (Option<String>, Option<String>) {
    let pr = row.pr;
    Ticket::of(row).map_or((None, None), |ticket| {
        (pr_url(&ticket, pr), issue_url(&ticket))
    })
}

/// The web page of the pull request `pr` from the last look of the ticket: a link of the web,
/// and only for the same pull request, so that a page of an older one never shows.
fn pr_url(ticket: &Ticket, pr: Option<i64>) -> Option<String> {
    let seen = ticket.counts.seen.as_ref()?.pr.as_ref()?;
    if Some(seen.number) != pr {
        return None;
    }
    web_link(seen.url.as_deref()?)
}

/// The web page of the ticket in the tracker from the last look of the ticket: a link of the
/// web.
fn issue_url(ticket: &Ticket) -> Option<String> {
    web_link(ticket.counts.seen.as_ref()?.issue_url.as_deref()?)
}

/// The text as a link of the web, or `None` for each other text, such as `javascript:`.
fn web_link(text: &str) -> Option<String> {
    let url = text.trim();
    (url.starts_with("https://") || url.starts_with("http://")).then(|| url.to_string())
}

fn need_word(kind: NeedKind) -> &'static str {
    match kind {
        NeedKind::Card => "card",
        NeedKind::Plan => "plan",
        NeedKind::Operation => "operation",
        NeedKind::Flag => "flag",
        NeedKind::Proposal => "proposal",
        NeedKind::Notice => NOTICE,
        NeedKind::Taken => TAKEN,
    }
}

/// The word of a notice in the needs of a ticket row.
pub const NOTICE: &str = "notice";
/// The word of an answer that waits for a look of the person, in the needs of a ticket row.
pub const TAKEN: &str = "answer";

/// The notices that wait for the person (section 15), oldest first: one need for each, with
/// the id `N-<n>` that `vision needs --read` takes. A notice stays after its ticket ends.
pub fn notice_needs(ledger: &Ledger) -> Result<Vec<Need>> {
    Ok(unread_notices(ledger)?
        .iter()
        .map(|notice| Need {
            kind: NeedKind::Notice,
            ticket: Some(notice.ticket.clone()),
            id: notice.name(),
            text: notice_text(notice),
        })
        .collect())
}

/// A notice in one line, such as `the gate qa of the step qa found 2 issues that do not block:
/// ISSUE-003 low: A typo; ISSUE-005 low: A color`.
pub fn notice_text(notice: &NoticeRow) -> String {
    let list: Vec<String> = notice
        .issues
        .iter()
        .map(|i| format!("{} {}: {}", i.id, i.severity, i.title))
        .collect();
    // A notice of the gate cr names the findings that keep coming back after their fix.
    if notice.gate == super::rounds::CR_SOURCE {
        let (count, verb) = match notice.issues.len() {
            1 => ("1 finding".to_string(), "keeps"),
            n => (format!("{n} findings"), "keep"),
        };
        return format!(
            "{count} of {} of the step {} {verb} coming back after the fix: {}",
            notice.doc,
            notice.step,
            list.join("; ")
        );
    }
    let (count, verb) = match notice.issues.len() {
        1 => ("1 issue".to_string(), "does"),
        n => (format!("{n} issues"), "do"),
    };
    format!(
        "the gate {} of the step {} found {count} that {verb} not block: {}",
        notice.gate,
        notice.step,
        list.join("; ")
    )
}

fn now_line(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    works: &Option<Works>,
    judging: bool,
    needs: &BTreeMap<String, usize>,
    flags: &[FlagView],
) -> Result<String> {
    let key = &ticket.key;
    if ticket.counts.finished.is_some() {
        let merged = ticket
            .counts
            .seen
            .as_ref()
            .and_then(|s| s.pr.as_ref())
            .filter(|pr| pr.merged)
            .map(|pr| format!(" with the merged pull request #{}", pr.number));
        return Ok(format!("done{}", merged.unwrap_or_default()));
    }
    if let Some(works) = works {
        let visit = ticket.visit();
        if visit.kind == "turn" && visit.agent.is_none() {
            if let Some(text) = team_text(ctx, ledger, ticket, &visit) {
                return Ok(text);
            }
        }
        return Ok(format!("{} works ({} min)", works.agent, works.minutes));
    }
    if let Some(flag) = flags.first() {
        let word = match flag.flag.as_str() {
            NEEDS_YOU => "needs you",
            PAUSED => "paused",
            STOPPED => "stopped",
            WAITS_FOR_LIMIT => "waits for the limit",
            WAITS_FOR_SLOT => "waits for a slot",
            other => other,
        };
        let reason: String = flag.reason.chars().take(60).collect();
        let more = if flag.reason.chars().count() > 60 {
            "..."
        } else {
            ""
        };
        return Ok(format!("{word}: {reason}{more}"));
    }
    let visit = ticket.visit();
    if visit.kind == "turn" && visit.agent.is_none() {
        if let Some(text) = team_text(ctx, ledger, ticket, &visit) {
            return Ok(text);
        }
    }
    if visit.kind == "turn" && !judging {
        if let Some(text) = turn_after_text(ctx, ledger, ticket, &visit)
            .or_else(|| turn_before_text(ctx, ledger, ticket, &visit))
        {
            return Ok(text);
        }
    }
    if visit.kind == "act" && !judging {
        if let Some(text) = act_text(ctx, ledger, ticket, &visit) {
            return Ok(text);
        }
    }
    if !needs.is_empty() {
        let list: Vec<String> = needs.iter().map(|(k, n)| format!("{n} {k}")).collect();
        return Ok(format!(
            "needs you: {}. Run `vision needs`",
            list.join(", ")
        ));
    }
    if judging {
        return Ok("the Judge reads the cards".into());
    }
    let open = ledger.open_cards(key.as_str())?;
    if open > 0 {
        return Ok(format!("{open} card(s) wait for an answer"));
    }
    for op in executor::operations_of(ledger, key)?.into_iter().rev() {
        if op.state == executor::OpState::Uncertain {
            return Ok(format!(
                "waits for the reconcile of {} ({}), which is uncertain",
                op.verb, op.id
            ));
        }
    }
    let text = match visit.kind.as_str() {
        "human" => format!(
            "waits for you: vision {} {key}",
            visit.action.as_deref().unwrap_or("?")
        ),
        "wait" => {
            let text = match (
                super::machine::opens_later(&visit, time::now()),
                &visit.watched,
            ) {
                (Some(opens), _) => format!("waits until {}", time::local_hm(opens)),
                (None, Some(value)) => format!("waits: the watched value is {value}"),
                (None, None) => "waits for its first look".into(),
            };
            // A ticket that gave its slot to another ticket (section 11.3).
            if ticket.has_clone() {
                text
            } else {
                format!("in the background, {text}")
            }
        }
        "turn" => turn_text(ledger, ticket, &visit)?,
        "end" => "the end step finishes it".into(),
        _ => "the next tick moves it".into(),
    };
    Ok(text)
}

/// The members of a team step and the state of each one, such as `team: repro done, cause
/// runs, history runs`. `None` for a step with no team, or when the adapter cannot be read.
fn team_text(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    visit: &super::state::Visit,
) -> Option<String> {
    let states = team_states(ctx, ledger, ticket, visit)?;
    if states.is_empty() {
        return None;
    }
    let list: Vec<String> = states.iter().map(|(a, s)| format!("{a} {s}")).collect();
    Some(format!("team: {}", list.join(", ")))
}

/// The state of each member of the team step of the visit whose `when` holds, in the order of
/// the team. `None` for a step with no team, or when the adapter cannot be read.
pub(crate) fn team_states(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    visit: &super::state::Visit,
) -> Option<Vec<(String, &'static str)>> {
    let adapter = crate::adapter::load(ctx).ok()?;
    let step = adapter.step(&visit.step)?;
    if step.team().is_empty() {
        return None;
    }
    let width = adapter.width.clone();
    let key = ticket.key.clone();
    let read = || {
        let width = width.as_ref()?;
        let text = read_optional(&ctx.paths.ticket_doc(&key, &width.doc)).ok()??;
        Some(width.judge(&text))
    };
    let doc = adapter
        .width
        .as_ref()
        .map(|w| w.doc.clone())
        .unwrap_or_default();
    let kind = ticket.counts.kind.clone();
    Some(super::team::member_states(ledger, ticket, step, |words| {
        matches!(
            crate::adapter::when::holds(words, kind.as_deref(), &read, &doc),
            crate::adapter::when::Holds::Yes
        )
    }))
}

/// The line of a turn step whose last turn ended well and held its end facts: the first
/// `after` entry that is not confirmed, with its state, or the move to the next step. `None`
/// when the last turn did not hold, or when the adapter cannot be read: a broken adapter never
/// breaks the status view.
fn turn_after_text(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    visit: &super::state::Visit,
) -> Option<String> {
    let turns = visit_turns(ledger, &ticket.key, &visit.step, visit.turns).ok()?;
    let last = turns.last()?;
    if last.status.as_deref() != Some(TurnStatus::Done.as_str())
        || last.end_fact.as_deref() != Some("held")
    {
        return None;
    }
    let adapter = crate::adapter::load(ctx).ok()?;
    let step = adapter.step(&visit.step)?;
    let facts = op_facts(ctx, ledger, ticket, &step.after, Some(&last.id)).ok()?;
    Some(entries_text(&facts).unwrap_or_else(|| {
        "its turn and its after verbs are done, so the next tick moves it to the next step".into()
    }))
}

/// The line of an act step: the first verb of `run` that is not confirmed, with its state, or
/// the move to the next step. `None` when the adapter cannot be read.
fn act_text(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    visit: &super::state::Visit,
) -> Option<String> {
    let adapter = crate::adapter::load(ctx).ok()?;
    let StepKind::Act(act) = &adapter.step(&visit.step)?.kind else {
        return None;
    };
    let facts = op_facts(ctx, ledger, ticket, &act.run, None).ok()?;
    Some(
        entries_text(&facts).unwrap_or_else(|| {
            "its verbs are done, so the next tick moves it to the next step".into()
        }),
    )
}

/// The first entry of a list that is not confirmed, as a line of the column NOW: such as
/// `runs git.push` or `waits for your approval of review.reply`. `None` when each entry is
/// confirmed.
pub(crate) fn entries_text(facts: &[(String, OpFact)]) -> Option<String> {
    for (label, fact) in facts {
        let text = match fact {
            OpFact::Known {
                outcome: Outcome::Confirmed,
                ..
            } => continue,
            OpFact::NotAsked => format!("next: {label}"),
            OpFact::BadArgs(text) => format!("{label} cannot run: {text}"),
            OpFact::Known { outcome, .. } => match outcome {
                Outcome::Pending | Outcome::Executing => format!("runs {label}"),
                Outcome::Waiting { .. } => {
                    format!("waits for your approval of {label}. Run `vision needs`")
                }
                Outcome::Uncertain => {
                    format!("waits for the reconcile of {label}, which is uncertain")
                }
                other => format!("{label} is {other}"),
            },
        };
        return Some(text);
    }
    None
}

/// The line of a turn step with no running turn and no `before` or `after` entry to name: the
/// test of the end facts, or the next turn.
fn turn_text(ledger: &Ledger, ticket: &Ticket, visit: &super::state::Visit) -> Result<String> {
    let agent = visit.agent.as_deref().unwrap_or("the agent");
    let turns = visit_turns(ledger, &ticket.key, &visit.step, visit.turns)?;
    match turns.last() {
        Some(last)
            if last.status.as_deref() == Some(TurnStatus::Done.as_str())
                && last.end_fact.is_none() =>
        {
            return Ok(format!(
                "the next tick tests the end facts of the turn of {agent}"
            ));
        }
        _ => {}
    }
    Ok(format!("next: a turn of {agent}"))
}

/// The line of a turn step whose visit has no turn yet and a `before` entry that is not done.
fn turn_before_text(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    visit: &super::state::Visit,
) -> Option<String> {
    let turns = visit_turns(ledger, &ticket.key, &visit.step, visit.turns).ok()?;
    if !turns.is_empty() {
        return None;
    }
    let agent = visit.agent.as_deref().unwrap_or("the agent");
    before_text(ctx, ledger, ticket, visit).map(|text| format!("before a turn of {agent}: {text}"))
}

/// The first `before` entry of the step that is not done in this visit, with its state. `None`
/// when each one is done, or when the adapter cannot be read.
fn before_text(
    ctx: &Ctx,
    ledger: &Ledger,
    ticket: &Ticket,
    visit: &super::state::Visit,
) -> Option<String> {
    let adapter = crate::adapter::load(ctx).ok()?;
    let step = adapter.step(&visit.step)?;
    let mut facts = Vec::new();
    for (index, entry) in step.before.iter().enumerate() {
        let label = entry.label();
        if visit.before_is_done(index, &label) {
            continue;
        }
        let fact = op_facts(ctx, ledger, ticket, std::slice::from_ref(entry), None)
            .ok()?
            .pop()?
            .1;
        // A job that is not done in this visit runs at the next entry, whatever an older run
        // of it says.
        let fact = match entry.kind {
            crate::adapter::EntryKind::Job => OpFact::NotAsked,
            crate::adapter::EntryKind::Verb => fact,
        };
        facts.push((label, fact));
    }
    entries_text(&facts)
}

fn marks(ctx: &Ctx, ledger: &Ledger, ticket: &Ticket) -> Result<Marks> {
    let key = ticket.key.as_str();
    let mut marks = Marks::default();
    let checks = ledger.latest_checks(key)?;
    for check in &checks {
        if check.kind == executor::JOB_CHECK {
            marks.jobs.push(Mark {
                name: check
                    .source
                    .strip_prefix("job:")
                    .unwrap_or(&check.source)
                    .to_string(),
                result: check.result.clone(),
                commit: short(&check.head).to_string(),
            });
        }
    }
    let ci_check = checks.iter().rev().find(|c| c.kind == "ci");
    let seen = ticket.counts.seen.as_ref();
    let seen_ci = seen
        .and_then(|s| s.ci.as_ref())
        .filter(|ci| ci.head.is_some());
    marks.ci = match (seen_ci, ci_check) {
        (Some(ci), _) if !ci.state.is_empty() && ci.state != "none" => Some(Mark {
            name: "ci".into(),
            result: ci.state.clone(),
            commit: short(ci.head.as_deref().unwrap_or("")).to_string(),
        }),
        (_, Some(check)) => Some(Mark {
            name: "ci".into(),
            result: check.result.clone(),
            commit: short(&check.head).to_string(),
        }),
        _ => None,
    };
    if let Some(seen) = seen {
        for (name, value) in &seen.envs {
            marks.envs.insert(
                name.clone(),
                value
                    .get("head")
                    .and_then(serde_json::Value::as_str)
                    .map(|h| short(h).to_string()),
            );
        }
        if let Some(pr) = &seen.pr {
            marks.approved_by = pr.approved_by.clone();
        }
    }
    if let Some(text) = read_optional(&ctx.paths.ticket_doc(&ticket.key, "approved-plan.md"))? {
        marks.plan = Some(plan_hash(text.as_bytes())[..SHORT_HASH].to_string());
    }
    Ok(marks)
}

/// The marks as one short text, for the table.
pub fn marks_text(marks: &Marks) -> String {
    let mut parts = Vec::new();
    for job in &marks.jobs {
        parts.push(format!("{} {}@{}", job.name, job.result, job.commit));
    }
    if let Some(ci) = &marks.ci {
        parts.push(format!("ci {}@{}", ci.result, ci.commit));
    }
    for (name, head) in &marks.envs {
        parts.push(format!("{name}@{}", head.as_deref().unwrap_or("-")));
    }
    if !marks.approved_by.is_empty() {
        parts.push(format!("approved by {}", marks.approved_by.join(",")));
    }
    if parts.is_empty() {
        "-".into()
    } else {
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_of_a_pull_request_comes_from_the_last_look_at_the_same_one() {
        let ticket = |url: &str| {
            let counts = serde_json::json!({"seen": {"at": "2026-11-24T12:00:00Z",
                "pr": {"number": 7, "url": url}}});
            Ticket::of(TicketRow {
                key: "DEMO-12".into(),
                state: Some("ci".into()),
                pr: Some(7),
                counts: Some(counts.to_string()),
                ..TicketRow::default()
            })
            .unwrap()
        };
        let page = "https://github.com/demo/calc/pull/7";
        assert_eq!(pr_url(&ticket(page), Some(7)).as_deref(), Some(page));
        // Another pull request, no pull request, and a text that is no link of the web.
        assert_eq!(pr_url(&ticket(page), Some(8)), None);
        assert_eq!(pr_url(&ticket(page), None), None);
        assert_eq!(pr_url(&ticket(""), Some(7)), None);
        assert_eq!(pr_url(&ticket("javascript:alert(1)"), Some(7)), None);
    }

    #[test]
    fn the_page_of_the_ticket_comes_from_the_last_look_and_is_a_link_of_the_web() {
        let ticket = |seen: serde_json::Value| {
            let counts = serde_json::json!({ "seen": seen });
            Ticket::of(TicketRow {
                key: "DEMO-12".into(),
                state: Some("ci".into()),
                counts: Some(counts.to_string()),
                ..TicketRow::default()
            })
            .unwrap()
        };
        let page = "https://jira.example/browse/DEMO-12";
        let seen = |url: &str| serde_json::json!({"at": "2026-11-25T12:00:00Z", "issue_url": url});
        assert_eq!(issue_url(&ticket(seen(page))).as_deref(), Some(page));
        // A look with no page, and a text that is no link of the web.
        assert_eq!(issue_url(&ticket(serde_json::json!({"at": "x"}))), None);
        assert_eq!(issue_url(&ticket(seen("javascript:alert(1)"))), None);
    }

    fn known(outcome: Outcome) -> OpFact {
        OpFact::Known {
            outcome,
            detail: String::new(),
        }
    }

    #[test]
    fn the_first_entry_that_is_not_confirmed_names_its_state() {
        let push = ("git.push".to_string(), known(Outcome::Confirmed));
        let reply = |fact| ("review.reply".to_string(), fact);
        assert_eq!(entries_text(std::slice::from_ref(&push)), None);
        assert_eq!(
            entries_text(&[push.clone(), reply(known(Outcome::Executing))]).as_deref(),
            Some("runs review.reply")
        );
        assert_eq!(
            entries_text(&[
                push.clone(),
                reply(known(Outcome::Waiting {
                    command: "vision approve DEMO-12 review.reply abc".into()
                }))
            ])
            .as_deref(),
            Some("waits for your approval of review.reply. Run `vision needs`")
        );
        assert_eq!(
            entries_text(&[push.clone(), reply(OpFact::NotAsked)]).as_deref(),
            Some("next: review.reply")
        );
        assert_eq!(
            entries_text(&[reply(known(Outcome::Uncertain)), push]).as_deref(),
            Some("waits for the reconcile of review.reply, which is uncertain")
        );
    }
}
