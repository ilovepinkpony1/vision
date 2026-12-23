//! The answers that the person looks at after the fact (section 8.4): each answer that Vision
//! gave alone, and each answer of the person for which the Judge offers a rule.
//!
//! The ticket goes on in the meantime. `vision answers --ok ID` ends the look, `vision correct`
//! takes a different choice, and `vision answers --always ID` also makes the offered rule a
//! principle of the person. An item goes away when its ticket ends, because no undo can reach
//! the work after the merge. `vision answers` still lists the answer.

use std::collections::BTreeSet;

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::json;

use super::card::{letter, Answer};
use super::view::ChoiceView;
use super::{rules, Agents, Question, Reply};
use crate::ctx::Ctx;
use crate::ledger::questions::seen_mark;
use crate::ledger::{Event, Ledger};
use crate::memory::model::ALL_AGENTS;
use crate::memory::store::short;
use crate::memory::{split_because, DecisionId, Memory, NewPrinciple, PrincipleId};
use crate::models;
use crate::pipeline::state::Counts;
use crate::snapshot::{Need, NeedKind};

/// One answer for the look of the person, as data for the app and for `vision needs --json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct TakenView {
    pub id: String,
    pub ticket: String,
    pub agent: String,
    pub step: String,
    pub question: String,
    pub example: String,
    pub choices: Vec<ChoiceView>,
    /// The number of the choice that the answer took, from 1. `None` for an answer in words.
    pub choice: Option<usize>,
    pub answer: String,
    /// True for an answer that Vision gave alone, false for an answer of the person.
    pub alone: bool,
    /// True when the answer is only the recommended choice of the agent.
    pub recommended: bool,
    pub reason: String,
    pub sources: Vec<String>,
    /// The rule that the person can make of the repeated choice.
    pub always: Option<String>,
    pub command: String,
}

impl TakenView {
    /// Where the answer comes from, in one sentence.
    pub fn origin(&self) -> String {
        if !self.alone {
            return "You chose this before for the same kind of question.".into();
        }
        if self.recommended {
            return "No past choice of yours fits, so Vision took the recommended choice.".into();
        }
        if self.sources.is_empty() {
            return "The evidence gives this answer.".into();
        }
        format!("Your past choice: {}.", self.sources.join(", "))
    }
}

/// The rule that the Judge offers for an answer: only for the answer that the Judge gave or
/// proposed, and only with a past decision as its evidence.
fn offered(question: &Question) -> Option<String> {
    let entry = question.view.judge.as_ref()?;
    let rule = entry.always.as_deref()?.trim();
    let same = entry
        .reply(&question.card)
        .zip(question.answer.as_ref())
        .is_some_and(|(judged, answer)| judged.same(&answer.reply(), &question.card));
    (same && !rule.is_empty() && !evidence(question).is_empty()).then(|| rule.to_string())
}

/// The past decisions behind an answer: the ones that the Judge named, and its own.
fn evidence(question: &Question) -> Vec<DecisionId> {
    let mut ids: Vec<DecisionId> = question
        .sources()
        .iter()
        .filter_map(|s| DecisionId::parse(s).ok())
        .collect();
    if ids.is_empty() {
        return ids;
    }
    ids.extend(
        question
            .row
            .decision
            .as_deref()
            .and_then(|d| DecisionId::parse(d).ok()),
    );
    ids.sort();
    ids.dedup();
    ids
}

/// The keys of the tickets that reached their end.
fn ended(ledger: &Ledger) -> Result<BTreeSet<String>> {
    Ok(ledger
        .tickets()?
        .into_iter()
        .filter(|row| Counts::of(row).finished.is_some())
        .map(|row| row.key)
        .collect())
}

/// The answers that wait for the look of the person, oldest first.
pub(crate) fn waiting(ledger: &Ledger) -> Result<Vec<Question>> {
    let rows = ledger.questions_to_look_at()?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ended = ended(ledger)?;
    let mut agents = Agents::default();
    let mut out = Vec::new();
    for row in rows.into_iter().filter(|r| !ended.contains(&r.ticket)) {
        let question = Question::load(ledger, row, &mut agents)?;
        let alone = question.answer.as_ref().is_some_and(Answer::by_judge);
        if alone || offered(&question).is_some() {
            out.push(question);
        }
    }
    Ok(out)
}

/// [`waiting`] as data.
pub fn taken_views(ledger: &Ledger) -> Result<Vec<TakenView>> {
    Ok(waiting(ledger)?.iter().map(view).collect())
}

fn view(question: &Question) -> TakenView {
    let answer = question.answer.clone().unwrap_or_default();
    TakenView {
        id: question.row.id.clone(),
        ticket: question.row.ticket.clone(),
        agent: question.agent.clone(),
        step: question.step.clone(),
        question: question.card.text.trim().to_string(),
        example: question.card.example.trim().to_string(),
        choices: super::view::choice_views(&question.card),
        choice: answer.choice.map(|i| i + 1),
        alone: answer.by_judge(),
        recommended: question.row.basis.as_deref() == Some(rules::RECOMMENDATION),
        answer: answer.text,
        reason: answer.why.trim().to_string(),
        sources: question.sources(),
        always: offered(question),
        command: command(&question.row.id),
    }
}

/// The commands for one item, for a reader with no app.
pub(crate) fn command(id: &str) -> String {
    format!("vision answers --ok {id}, or vision correct {id} \"RIGHT ANSWER\"")
}

/// One need for each answer that waits for the look of the person. It never stops a ticket.
pub(crate) fn needs(ledger: &Ledger) -> Result<Vec<Need>> {
    Ok(taken_views(ledger)?
        .into_iter()
        .map(|t| Need {
            kind: NeedKind::Taken,
            text: format!(
                "{} \"{}\" for: {}",
                if t.alone { "Vision took" } else { "you took" },
                short(&t.answer, 40),
                short(&t.question, 100)
            ),
            ticket: Some(t.ticket),
            id: t.id,
        })
        .collect())
}

/// Ends the look of the person at one answer. Gives false when it ended before.
fn seen(ledger: &Ledger, question: &Question, how: &str) -> Result<bool> {
    Ok(ledger
        .add_event(
            &Event::now("user", "answer-seen")
                .ticket(&question.row.ticket)
                .external_id(&seen_mark(&question.row.id))
                .detail(json!({"card": question.row.id, "how": how})),
        )?
        .is_some())
}

/// `vision answers --ok ID`.
pub fn ok_command(ctx: &Ctx, id: &str) -> Result<()> {
    ctx.require_setup()?;
    let ledger = ctx.ledger()?;
    let question = Question::find(&ledger, id)?;
    let qid = question.row.id.clone();
    let Some(answer) = &question.answer else {
        bail!("{qid} has no answer yet. Run `vision needs` to see the cards that wait for you");
    };
    if seen(&ledger, &question, "ok")? {
        println!("You kept the answer \"{}\" to {qid}.", answer.text);
    } else {
        println!("You looked at {qid} before. Nothing changed.");
    }
    Ok(())
}

/// `vision answers --always ID`.
pub fn always_command(ctx: &Ctx, id: &str) -> Result<()> {
    ctx.require_setup()?;
    let ledger = ctx.ledger()?;
    let memory = Memory::from_ctx(ctx)?;
    let question = Question::find(&ledger, id)?;
    let (principle, rule) = always(&ledger, &memory, &question)?;
    println!("Made the rule {principle}: {rule}");
    println!("It is active at once. To end it: vision memory retire {principle} --why \"W\"");
    Ok(())
}

/// Makes the rule that the Judge offers a principle of the person, and ends the look. A second
/// call finds the principle with the same rule and writes no second one.
fn always(ledger: &Ledger, memory: &Memory, question: &Question) -> Result<(PrincipleId, String)> {
    let Some(text) = offered(question) else {
        bail!(
            "{} has no rule to make. To write a rule yourself, run `vision memory teach all \"When X, make sure that Y, because Z\"`",
            question.row.id
        );
    };
    let (rule, because) = split_because(&text);
    let agent = match models::agent(&question.agent) {
        Some(spec) => spec.name.to_string(),
        None => ALL_AGENTS.to_string(),
    };
    let known = memory
        .principles_for(&agent)?
        .into_iter()
        .find(|p| p.rule.trim() == rule.trim());
    let id = match known {
        Some(found) => found.id,
        None => {
            memory
                .add_principle(&NewPrinciple {
                    agent,
                    kind: question.card.memory_kind(),
                    area: question.card.area.clone(),
                    by: memory.person().clone(),
                    evidence: evidence(question),
                    rule: rule.clone(),
                    because,
                    not_when: String::new(),
                })?
                .id
        }
    };
    seen(ledger, question, "always")?;
    Ok((id, rule))
}

/// The choice of a letter key on an item, when it is not the choice that the answer took.
pub fn other_choice(item: &TakenView, key: char) -> Option<&ChoiceView> {
    item.choices
        .iter()
        .find(|c| c.letter == Some(key) && Some(c.n) != item.choice)
}

/// The text of one item in the interactive view of `vision needs`.
pub(crate) fn item_text(item: &TakenView, n: usize, of: usize) -> String {
    let mut out = format!(
        "\n{}  {}  {} asked, and {} took an answer  ({n} of {of})\n\n{}\n\n",
        item.id,
        item.ticket,
        item.agent,
        if item.alone { "Vision" } else { "you" },
        item.question
    );
    for choice in &item.choices {
        let mark =
            letter(choice.n - 1).map_or_else(|| format!("{}.", choice.n), |l| format!("{l})"));
        let took = if Some(choice.n) == item.choice {
            "  <- taken"
        } else {
            ""
        };
        out.push_str(&format!(
            "  {mark} {}: {}{took}\n",
            choice.label,
            super::card::first_sentence(&choice.means)
        ));
    }
    if item.choice.is_none() {
        out.push_str(&format!("  Answer: {}\n", item.answer));
    }
    out.push_str(&format!("\n{}\n", item.origin()));
    if !item.reason.is_empty() {
        out.push_str(&format!("Why: {}\n", item.reason));
    }
    if let Some(rule) = &item.always {
        out.push_str(&format!("Always do this? {rule}\n"));
    }
    out.push_str(&format!(
        "\nEnter keeps it, a letter takes that choice instead{}, s skips, q leaves.\n",
        if item.always.is_some() {
            ", + makes it a rule"
        } else {
            ""
        }
    ));
    out
}

/// What the interactive view does with one item.
pub(crate) enum Look {
    Keep,
    Always,
    Change(Reply),
}

/// Applies the key of the person to one item. Gives the line that says what happened.
pub(crate) fn apply(
    ctx: &Ctx,
    ledger: &Ledger,
    memory: &Memory,
    id: &str,
    look: &Look,
) -> Result<String> {
    let question = Question::find(ledger, id)?;
    match look {
        Look::Keep => {
            seen(ledger, &question, "ok")?;
            Ok(format!("Kept the answer to {id}."))
        }
        Look::Always => {
            let (principle, rule) = always(ledger, memory, &question)?;
            Ok(format!("Made the rule {principle}: {rule}"))
        }
        Look::Change(reply) => {
            let right = reply.text(&question.card);
            let done = super::correct_card(ctx, ledger, memory, id, &right, None)?;
            Ok(format!(
                "Changed the answer to {id} to \"{right}\" as {}.",
                done.new
            ))
        }
    }
}
