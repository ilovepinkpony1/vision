//! The way back of a ticket after a late correction (section 11.3). The person can change an
//! answer that Vision gave alone while the ticket already waits, such as for a review or for its
//! merge. No later turn changes the work then, so the ticket goes back to the step that does.
//!
//! `vision correct` marks its event with `rework` when no turn that changes the work got the
//! message. At a wait or human step, the tick takes the ticket back once for these events.

use anyhow::Result;
use serde_json::Value;

use super::commands::{move_for_correction, refuse_busy};
use super::machine::Ticket;
use crate::adapter::{Adapter, Step, StepKind};
use crate::ctx::Ctx;
use crate::ledger::Ledger;
use crate::questions::batch;
use crate::turn::TurnKind;

/// The answer key of an ask step for a changed answer.
const CHANGED: &str = "changed";

/// A correction that no turn that changes the work got.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    card: String,
    text: String,
    to: Step,
}

/// Takes the ticket back when a correction waits for it. Gives true when it moved.
pub(super) fn take_back(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    ticket: &Ticket,
    step: &Step,
) -> Result<bool> {
    if !matches!(step.kind, StepKind::Wait(_) | StepKind::Human(_)) {
        return Ok(false);
    }
    let pending = pending(ledger, adapter, ticket)?;
    // Each correction needs its own step. The earliest one comes first, and the ticket then
    // passes the later ones again.
    let place = |step: &Step| adapter.steps.iter().position(|s| s.id == step.id);
    let Some(first) = pending.iter().min_by_key(|p| place(&p.to)) else {
        return Ok(false);
    };
    if let Err(why) = refuse_busy(ctx, ledger, &ticket.key) {
        ctx.log(&format!(
            "pipeline: the correction for {} waits: {why:#}",
            ticket.key
        ));
        return Ok(false);
    }
    let cards: Vec<String> = pending.iter().map(|p| p.card.clone()).collect();
    let texts: Vec<&str> = pending.iter().map(|p| p.text.as_str()).collect();
    let line = move_for_correction(ctx, ledger, ticket.clone(), &first.to, &cards, &texts)?;
    ctx.log(&format!("pipeline: a correction of the person: {line}"));
    Ok(true)
}

fn pending(ledger: &Ledger, adapter: &Adapter, ticket: &Ticket) -> Result<Vec<Pending>> {
    let rows = ledger.pending_corrections(ticket.key.as_str())?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    // The turns that change the work, oldest first: the step still exists, and it runs a turn.
    let mut works: Vec<(String, Step)> = Vec::new();
    for turn in ledger.turns_of_ticket(ticket.key.as_str())? {
        if turn.kind.as_deref() != Some(TurnKind::Worker.as_str()) {
            continue;
        }
        let step = turn.step.as_deref().and_then(|s| adapter.step(s));
        if let (Some(started), Some(step)) = (turn.started, step) {
            if matches!(step.kind, StepKind::Turn(_)) {
                works.push((started, step.clone()));
            }
        }
    }
    works.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out: Vec<Pending> = Vec::new();
    for (at, detail) in rows {
        // A turn that changes the work started after the correction, so it got the message.
        if works.iter().any(|(started, _)| *started > at) {
            continue;
        }
        let detail: Value = serde_json::from_str(&detail).unwrap_or_default();
        let Some(card) = detail["card"].as_str() else {
            continue;
        };
        let Some(row) = ledger.question(card)? else {
            continue;
        };
        let created = row.created.clone().unwrap_or_default();
        let to = match works.iter().find(|(started, _)| *started > created) {
            Some((_, step)) => Some(step.clone()),
            None => before_the_work(ledger, adapter, &row.turn)?,
        };
        if let Some(to) = to {
            out.push(Pending {
                card: card.to_string(),
                text: detail["text"].as_str().unwrap_or("").to_string(),
                to,
            });
        }
    }
    Ok(out)
}

/// The step for a correction before a turn changed the work: the step of the ask step for a
/// changed answer, else the step that asked.
fn before_the_work(ledger: &Ledger, adapter: &Adapter, asking: &str) -> Result<Option<Step>> {
    let id = match batch::parse(asking) {
        Some(found) => adapter
            .step(&found.step)
            .and_then(|s| s.on.get(CHANGED).cloned()),
        None => ledger.turn(asking)?.and_then(|t| t.step),
    };
    Ok(id
        .and_then(|id| adapter.step(&id).cloned())
        .filter(|s| matches!(s.kind, StepKind::Turn(_))))
}
