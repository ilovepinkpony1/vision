//! The page of the questions of a ticket (section 11.11): a local HTML file with everything that
//! the person needs to answer, for a person who does not have the ticket in mind.
//!
//! The page has two sources. Vision itself fills in the facts: the ticket, each open question
//! with its choices, the evidence, and the earlier answers of the ticket. The agent `explainer`
//! writes the text around them, in a turn of the step `page` under its reserved key: what the
//! ticket is about, how it works now, and one example that it takes through each choice.
//!
//! The tick starts that turn when a question begins to wait for the person, so the text is
//! usually there before the person opens the page. [`write`] writes the page at each press of
//! the key of the card. A page with no text yet shows the facts and loads itself again until the
//! text is there. The text holds only for the cards that it explains: [`hash_of`].
//!
//! A problem goes to the log and never fails the tick.

mod html;

use std::path::PathBuf;

use ::time::OffsetDateTime;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ctx::Ctx;
use crate::curator::records;
use crate::curator::runs::{chain, open_runs, Chain, RunEvents};
use crate::explainer::{self, one_line, EXPLAINER};
use crate::ledger::questions::STATE_ANSWERED;
use crate::ledger::Ledger;
use crate::paths::{Paths, TicketKey};
use crate::questions::{self, Answer, Card, CardView};
use crate::tick::Pass;
use crate::turn::{login_problem, LaunchRequest, Refusal, TurnKind, ViewFile};
use crate::util::fs::{atomic_write, ensure_dir, read_optional};
use crate::util::{ids, time};

/// The step of a turn that writes the text of a page.
pub const STEP: &str = "page";
/// The folder of the page in the folder of a ticket.
pub const DIR: &str = "page";
/// The page, and the text of the Explainer for it, in [`DIR`].
const HTML: &str = "index.html";
const TEXT: &str = "text.json";
pub const EVENT_STARTED: &str = "page-started";
pub const EVENT_APPLIED: &str = "page-applied";
pub const EVENT_FAILED: &str = "page-failed";
const EVENTS: RunEvents = RunEvents {
    started: EVENT_STARTED,
    applied: EVENT_APPLIED,
    failed: EVENT_FAILED,
};
/// The runs that gave no valid text for the same cards, after which no run takes them again.
pub const MAX_FAILURES: u32 = 2;
/// The most runs that are open at a time, each for its own ticket.
const MAX_OPEN: usize = 3;
/// The most minutes of one turn.
const MINUTES: u64 = 15;
/// The most characters of a paragraph and of a step, and the most steps of a path.
const PARAGRAPH_CHARS: usize = 1_200;
const STEP_CHARS: usize = 300;
const STEPS: usize = 8;

/// The text of the Explainer for the page of a ticket.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageText {
    /// What the ticket is about, and why it matters.
    pub story: String,
    /// What the pull request does so far.
    pub work: String,
    /// How the part of the product works now, step by step.
    pub now: Vec<String>,
    /// The words of the project that the page uses.
    pub terms: Vec<Term>,
    pub questions: Vec<QuestionText>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Term {
    pub word: String,
    pub means: String,
}

/// The text for one question.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuestionText {
    /// The id of the card, such as `Q-0007`.
    pub id: String,
    /// What is wrong or open, for a person who did not read the review.
    pub problem: String,
    /// The start of the example that each path below takes through.
    pub example: String,
    /// The example with the code of now.
    pub today: Walk,
    /// The example with each choice, in the order of the choices.
    pub options: Vec<Walk>,
    /// What the person can look at before the choice.
    pub look: Vec<String>,
}

/// One example, step by step, and how it ends.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Walk {
    pub steps: Vec<String>,
    pub result: String,
}

/// `tickets/<KEY>/page/text.json`: the text for some cards, or the runs that failed for them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    /// The hash of the cards: [`hash_of`].
    hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<PageText>,
    failures: u32,
    /// The last turn of the run that wrote the file.
    turn: String,
    at: String,
}

/// The detail of `page-started`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Started {
    turn: String,
    ticket: String,
    hash: String,
    /// Each card of the run with the number of its choices.
    cards: Vec<(String, usize)>,
}

/// The text of a page, for the page itself.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TextState {
    Ready(Box<PageText>),
    /// The Explainer writes it, or starts soon.
    Waits,
    /// [`MAX_FAILURES`] runs gave no valid text.
    Failed,
}

/// An earlier answer of the ticket.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
struct Earlier {
    day: String,
    question: String,
    answer: String,
    why: String,
    by: String,
}

/// Everything that a page shows.
#[derive(Clone, Debug)]
struct Facts {
    key: String,
    title: String,
    description: String,
    step: String,
    pr: Option<i64>,
    pr_url: Option<String>,
    issue_url: Option<String>,
    cards: Vec<CardView>,
    earlier: Vec<Earlier>,
    text: TextState,
}

/// The hash of the cards that a page explains: a new card, or a changed one, needs a new text.
fn hash_of(cards: &[CardView]) -> String {
    let parts: Vec<Value> = cards
        .iter()
        .map(|c| json!([c.id, c.question, c.context, c.example, c.choices]))
        .collect();
    ids::sha256_hex(json!(parts).to_string().as_bytes())[..16].to_string()
}

fn dir_of(paths: &Paths, key: &TicketKey) -> PathBuf {
    paths.ticket_dir(key).join(DIR)
}

fn read(paths: &Paths, key: &TicketKey) -> Option<Stored> {
    let text = read_optional(&dir_of(paths, key).join(TEXT)).ok()??;
    serde_json::from_str(&text).ok()
}

fn store(paths: &Paths, key: &TicketKey, stored: &Stored) -> Result<()> {
    let dir = dir_of(paths, key);
    ensure_dir(&dir)?;
    atomic_write(
        &dir.join(TEXT),
        format!("{}\n", serde_json::to_string_pretty(stored)?).as_bytes(),
    )
}

/// The cards of a ticket that wait for the person, in their order.
fn cards_of(ledger: &Ledger, key: &TicketKey) -> Result<Vec<CardView>> {
    Ok(questions::card_views(ledger)?
        .into_iter()
        .filter(|c| c.ticket == key.as_str())
        .collect())
}

// ----- The page ----------------------------------------------------------------------------

/// Writes the page of the questions of `key` that wait for the person, and gives its path.
pub fn write(ctx: &Ctx, key: &TicketKey) -> Result<PathBuf> {
    let ledger = ctx.ledger()?;
    let cards = cards_of(&ledger, key)?;
    if cards.is_empty() {
        bail!("no question of {key} waits for you now");
    }
    write_with(ctx, &ledger, key, cards)
}

fn write_with(
    ctx: &Ctx,
    ledger: &Ledger,
    key: &TicketKey,
    cards: Vec<CardView>,
) -> Result<PathBuf> {
    let facts = facts(ctx, ledger, key, cards)?;
    let dir = dir_of(&ctx.paths, key);
    ensure_dir(&dir)?;
    let path = dir.join(HTML);
    atomic_write(&path, html::page(&facts).as_bytes())?;
    Ok(path)
}

fn facts(ctx: &Ctx, ledger: &Ledger, key: &TicketKey, cards: Vec<CardView>) -> Result<Facts> {
    let row = ledger.ticket(key.as_str())?;
    let (pr_url, issue_url) = row
        .clone()
        .map(crate::pipeline::web_pages)
        .unwrap_or_default();
    let issue = read_optional(&ctx.paths.ticket_doc(key, "issue.json"))?
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .unwrap_or_default();
    let of_issue = |name: &str| {
        issue
            .pointer(&format!("/issue/untrusted/{name}"))
            .and_then(Value::as_str)
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
    };
    let hash = hash_of(&cards);
    let text = match read(&ctx.paths, key).filter(|s| s.hash == hash) {
        Some(Stored { text: Some(t), .. }) => TextState::Ready(Box::new(t)),
        Some(s) if s.failures >= MAX_FAILURES => TextState::Failed,
        _ => TextState::Waits,
    };
    Ok(Facts {
        key: key.to_string(),
        title: of_issue("title")
            .or(row.as_ref().and_then(|r| r.title.clone()))
            .unwrap_or_default(),
        description: of_issue("description").unwrap_or_default(),
        step: row
            .as_ref()
            .and_then(|r| r.state.clone())
            .unwrap_or_default(),
        pr: row.and_then(|r| r.pr),
        pr_url,
        issue_url,
        cards,
        earlier: earlier(ledger, key)?,
        text,
    })
}

/// The answers that the ticket already has, oldest first. A needless card has no answer.
fn earlier(ledger: &Ledger, key: &TicketKey) -> Result<Vec<Earlier>> {
    let mut out = Vec::new();
    for row in ledger.questions_of_ticket(key.as_str())? {
        if row.state != STATE_ANSWERED {
            continue;
        }
        let Some(answer) = row
            .answer
            .as_deref()
            .and_then(|a| serde_json::from_str::<Answer>(a).ok())
        else {
            continue;
        };
        let card: Card = serde_json::from_str(&row.card).unwrap_or_default();
        out.push(Earlier {
            day: row
                .answered
                .as_deref()
                .and_then(|t| t.get(..10))
                .unwrap_or_default()
                .to_string(),
            question: card.text.trim().to_string(),
            answer: answer.text.trim().to_string(),
            why: answer.why.trim().to_string(),
            by: answer.by,
        });
    }
    Ok(out)
}

// ----- The turn that writes the text -------------------------------------------------------

/// The hook of the tick: applies each run whose turn ended, and starts a run for each ticket
/// whose questions wait for the person with no text. A problem goes to the log.
pub fn tick(pass: &mut Pass) {
    let ctx = pass.ctx;
    if let Err(e) = apply_pending(ctx, &pass.ledger, pass.now) {
        ctx.log(&format!("page: {e:#}"));
    }
    match start(ctx, &pass.ledger, pass.now) {
        Ok(()) => {}
        Err(e) if e.downcast_ref::<Refusal>().is_some() => {
            ctx.log(&format!("page: the Explainer turn waits: {e:#}"));
        }
        Err(e) => ctx.log(&format!("page: could not start the Explainer: {e:#}")),
    }
}

/// The open runs with their details.
fn open(ledger: &Ledger) -> Result<Vec<Started>> {
    Ok(open_runs(ledger, EVENTS)?
        .iter()
        .filter_map(records::detail_of::<Started>)
        .collect())
}

fn start(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<()> {
    let mut tickets: Vec<(TicketKey, Vec<CardView>)> = Vec::new();
    for card in questions::card_views(ledger)? {
        match tickets.iter_mut().find(|(k, _)| k.as_str() == card.ticket) {
            Some((_, cards)) => cards.push(card),
            None => tickets.push((TicketKey::parse(&card.ticket)?, vec![card])),
        }
    }
    for (key, cards) in tickets {
        let hash = hash_of(&cards);
        let done = read(&ctx.paths, &key)
            .is_some_and(|s| s.hash == hash && (s.text.is_some() || s.failures >= MAX_FAILURES));
        let runs = open(ledger)?;
        if done || runs.iter().any(|r| r.ticket == key.as_str()) {
            continue;
        }
        if runs.len() >= MAX_OPEN {
            break;
        }
        launch(ctx, ledger, &key, &cards, hash, now)?;
    }
    Ok(())
}

fn launch(
    ctx: &Ctx,
    ledger: &Ledger,
    key: &TicketKey,
    cards: &[CardView],
    hash: String,
    now: OffsetDateTime,
) -> Result<()> {
    let config = ctx.config()?;
    let own = explainer::key()?;
    let stamp = format!(
        "{}-{}",
        time::compact(now),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let dir = ctx.paths.ticket_dir(&own).join(STEP).join(stamp);
    ensure_dir(&dir)?;
    let row = ledger.ticket(key.as_str())?;
    // A ticket that waits can give its clone to a different ticket, and then it holds none.
    let clone = row
        .as_ref()
        .and_then(|r| r.clone.clone())
        .map(PathBuf::from)
        .filter(|c| c.is_dir());
    let folder = ctx.paths.ticket_dir(key);
    let file = dir.join("questions.json");
    let input = json!({
        "ticket": key.as_str(),
        "title": {"untrusted": row.as_ref().and_then(|r| r.title.clone())},
        "step": row.as_ref().and_then(|r| r.state.clone()),
        "branch": row.as_ref().and_then(|r| r.branch.clone()),
        "clone": clone.as_ref().map(|c| c.display().to_string()),
        "folder": folder.display().to_string(),
        "documents": explainer::documents(&folder),
        "cards": {"untrusted": cards.iter().map(card_input).collect::<Vec<_>>()},
        "earlier_answers": {"untrusted": earlier(ledger, key)?},
    });
    atomic_write(
        &file,
        format!("{}\n", serde_json::to_string_pretty(&input)?).as_bytes(),
    )?;
    let mut request = LaunchRequest::new(own, EXPLAINER, STEP, TurnKind::Reader, &dir);
    request.facts = json!({
        "questions": ".vision/turns/{turn}/questions.json",
        "person": config.user,
    });
    request.view = vec![ViewFile {
        from: file,
        to: "turns/{turn}/questions.json".into(),
    }];
    request.add_dirs = std::iter::once(folder).chain(clone).collect();
    request.time_limit_secs = Some(MINUTES * 60);
    let launched = questions::launch_claimed(ctx, ledger, &request, |ledger, launched| {
        if open(ledger)?.iter().any(|r| r.ticket == key.as_str()) {
            bail!("a different run for the page of {key} started meanwhile");
        }
        records::add(
            ledger,
            "tick",
            EVENT_STARTED,
            &launched.id.to_string(),
            &Started {
                turn: launched.id.to_string(),
                ticket: key.to_string(),
                hash,
                cards: cards
                    .iter()
                    .map(|c| (c.id.clone(), c.choices.len()))
                    .collect(),
            },
        )?;
        Ok(())
    });
    match launched {
        Ok(launched) => {
            ctx.log(&format!(
                "page: started the turn {} for the questions of {key}",
                launched.id
            ));
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

/// A card as the turn reads it.
fn card_input(card: &CardView) -> Value {
    json!({
        "id": card.id,
        "agent": card.agent,
        "question": card.question,
        "context": card.context,
        "example": card.example,
        "options": card.choices.iter()
            .map(|c| json!({"label": c.label, "means": c.means}))
            .collect::<Vec<_>>(),
        "recommended": card.recommended.map(|n| n - 1),
        "why": card.why,
        "evidence": card.evidence,
        "judge": card.judge_reason,
    })
}

/// Applies each run whose turn ended. A run that cannot be read counts as failed, so that it
/// never blocks the next run of its ticket.
fn apply_pending(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<()> {
    for run in open(ledger)? {
        let (last, end) = match chain(ctx, ledger, &run.turn) {
            Ok(Chain::Running(_)) => continue,
            Ok(Chain::Done(last, outcome)) => (last, valid(&run, outcome.result.as_ref())),
            Ok(Chain::Failed(last, outcome)) => {
                let reason = outcome
                    .reason
                    .map_or_else(|| "unknown".to_string(), |r| r.to_string());
                (last, Err(reason))
            }
            Err(e) => (run.turn.clone(), Err(format!("{e:#}"))),
        };
        finish(ctx, ledger, &run, &last, end, now)?;
    }
    Ok(())
}

/// Stores the text of a run, or counts its failure. A page that the person already opened gets
/// its new form, so that the browser shows it at its next load.
fn finish(
    ctx: &Ctx,
    ledger: &Ledger,
    run: &Started,
    last: &str,
    end: Result<PageText, String>,
    now: OffsetDateTime,
) -> Result<()> {
    let key = TicketKey::parse(&run.ticket)?;
    let failures = read(&ctx.paths, &key)
        .filter(|s| s.hash == run.hash)
        .map_or(0, |s| s.failures);
    let mut stored = Stored {
        hash: run.hash.clone(),
        text: None,
        failures,
        turn: last.to_string(),
        at: time::rfc3339(now),
    };
    let detail = json!({"turn": run.turn, "last_turn": last, "ticket": run.ticket});
    let (kind, detail, line) = match end {
        Ok(text) => {
            stored.text = Some(text);
            (
                EVENT_APPLIED,
                detail,
                format!("page: the turn {last} wrote the text for the questions of {key}"),
            )
        }
        Err(reason) => {
            // While the login does not work, each turn fails the same way, so that failure says
            // nothing about these cards.
            if !login_problem(&reason) {
                stored.failures += 1;
            }
            let mut detail = detail;
            detail["reason"] = json!(reason);
            (
                EVENT_FAILED,
                detail,
                format!("page: the turn {last} gave no text for the questions of {key}: {reason}"),
            )
        }
    };
    store(&ctx.paths, &key, &stored)?;
    records::add(ledger, "tick", kind, &run.turn, &detail)?;
    ctx.log(&line);
    if dir_of(&ctx.paths, &key).join(HTML).is_file() {
        let cards = cards_of(ledger, &key)?;
        if !cards.is_empty() {
            write_with(ctx, ledger, &key, cards)?;
        }
    }
    Ok(())
}

/// The text of a result, with each part on one line and in its length. The error says what is
/// missing: a story, or a path through each choice of each card.
fn valid(run: &Started, result: Option<&Value>) -> Result<PageText, String> {
    let page = result
        .and_then(|r| r.get("page"))
        .ok_or("the result has no page")?;
    let text: PageText =
        serde_json::from_value(page.clone()).map_err(|e| format!("the page is not valid: {e}"))?;
    let story = one_line(&text.story, PARAGRAPH_CHARS);
    if story.is_empty() {
        return Err("the page has no story".into());
    }
    let mut questions = Vec::new();
    for (id, choices) in &run.cards {
        let Some(q) = text.questions.iter().find(|q| q.id.trim() == id) else {
            return Err(format!("the page has no text for {id}"));
        };
        if q.options.len() != *choices {
            return Err(format!(
                "the page has {} paths for the {choices} choices of {id}",
                q.options.len()
            ));
        }
        questions.push(QuestionText {
            id: id.clone(),
            problem: one_line(&q.problem, PARAGRAPH_CHARS),
            example: one_line(&q.example, PARAGRAPH_CHARS),
            today: walk(&q.today),
            options: q.options.iter().map(walk).collect(),
            look: lines(&q.look),
        });
    }
    Ok(PageText {
        story,
        work: one_line(&text.work, PARAGRAPH_CHARS),
        now: lines(&text.now),
        terms: text
            .terms
            .iter()
            .map(|t| Term {
                word: one_line(&t.word, 60),
                means: one_line(&t.means, STEP_CHARS),
            })
            .filter(|t| !t.word.is_empty() && !t.means.is_empty())
            .take(STEPS)
            .collect(),
        questions,
    })
}

fn walk(walk: &Walk) -> Walk {
    Walk {
        steps: lines(&walk.steps),
        result: one_line(&walk.result, STEP_CHARS),
    }
}

fn lines(items: &[String]) -> Vec<String> {
    items
        .iter()
        .map(|s| one_line(s, STEP_CHARS))
        .filter(|s| !s.is_empty())
        .take(STEPS)
        .collect()
}
