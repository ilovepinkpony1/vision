//! The idle move (section 6, step 7): a tick with no other work moves one ticket by `idle` of
//! its wait step, such as a pull request whose branch lacks old work of its base.
//!
//! A tick has other work when it started an action, or when a ticket works or waits for work:
//! a turn of it runs, a job of it runs or waits, it waits for a slot, the Judge has cards of it,
//! or it is at a step that does more than watch. A ticket that waits for the person is no work:
//! a ticket under a flag such as needs-you, at a human step, or whose cards wait for answers.
//! The turns of the Judge, the Curator, the Librarian, and the Explainer are no work of a
//! ticket either.

use std::collections::BTreeSet;

use ::time::OffsetDateTime;
use anyhow::Result;
use serde_json::json;

use super::decide::{decide, Next};
use super::machine::{active_tickets, gather, look, move_to_with, Ticket};
use super::slots::only_watches;
use super::state::{WAITS_FOR_LIMIT, WAITS_FOR_SLOT};
use crate::adapter::{self, Adapter, StepKind};
use crate::ctx::Ctx;
use crate::executor;
use crate::ledger::questions::{
    STATE_ASKED, STATE_JUDGING, STATE_NEW, STATE_PROPOSED, STATE_RECORDING,
};
use crate::ledger::Ledger;
use crate::tick::Pass;

/// Tick step 7, after the actions of a tick that started none: when no ticket works, one ticket
/// moves by `idle` of its wait step. Of the tickets whose last look found an idle move, the one
/// that watched the longest goes first. A new look confirms the move: a ticket whose idle move
/// went, or that moves another way now, waits for a later tick. A failure goes to the log and
/// never fails the tick.
pub(super) fn tick(pass: &mut Pass) {
    if let Err(e) = idle_move(pass.ctx, &pass.ledger, pass.now) {
        pass.ctx
            .log(&format!("pipeline: the idle move failed: {e:#}"));
    }
}

fn idle_move(ctx: &Ctx, ledger: &Ledger, now: OffsetDateTime) -> Result<()> {
    let tickets = active_tickets(ledger)?;
    if tickets.is_empty() {
        return Ok(());
    }
    let adapter = adapter::load(ctx)?;
    let any_idle = adapter
        .steps
        .iter()
        .any(|s| matches!(&s.kind, StepKind::Wait(wait) if !wait.idle.is_empty()));
    if !any_idle {
        return Ok(());
    }
    let card_keys = |states: &[&str]| -> Result<BTreeSet<String>> {
        Ok(ledger
            .questions_in_states(states)?
            .into_iter()
            .map(|card| card.ticket)
            .collect())
    };
    let judged = card_keys(&[STATE_NEW, STATE_JUDGING, STATE_RECORDING])?;
    let asking = card_keys(&[STATE_PROPOSED, STATE_ASKED])?;
    if other_work(ctx, ledger, &adapter, &tickets, &judged, &asking)?.is_some() {
        return Ok(());
    }
    let mut ready: Vec<(String, Ticket)> = tickets
        .into_iter()
        .filter(|t| t.flags.is_empty() && !asking.contains(t.key.as_str()))
        .filter_map(|t| {
            let visit = t.visit();
            visit.idle.as_ref()?;
            Some((visit.since.clone().unwrap_or_default(), t))
        })
        .collect();
    ready.sort_by(|a, b| a.0.cmp(&b.0));
    let Some((_, mut ticket)) = ready.into_iter().next() else {
        return Ok(());
    };
    let Some(step) = adapter.step(ticket.state()).cloned() else {
        return Ok(());
    };
    let StepKind::Wait(wait) = &step.kind else {
        return Ok(());
    };
    look(ctx, ledger, &mut ticket, &step, wait, now)?;
    let Some(hit) = ticket.visit().idle.clone() else {
        ctx.log(&format!(
            "pipeline: {} has no idle move after a new look",
            ticket.key
        ));
        return Ok(());
    };
    // The watch, an interrupt, a conflict, the limit, and each flag win over the idle move: the
    // next tick acts on them.
    let facts = gather(ctx, ledger, &adapter, &ticket, &step, now, false)?;
    if !matches!(decide(&facts), Next::Nothing(_)) {
        return Ok(());
    }
    move_to_with(
        ctx,
        ledger,
        &adapter,
        &mut ticket,
        &step,
        &hit.to,
        &hit.idle_how(),
        Some(&json!({"idle": hit.path, "value": hit.value})),
    )
}

/// The first work that keeps the tick from an idle move, in words, or `None` when no ticket
/// works. `judged` are the tickets with cards at the Judge, and `asking` those with cards that
/// wait for the person.
fn other_work(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    tickets: &[Ticket],
    judged: &BTreeSet<String>,
    asking: &BTreeSet<String>,
) -> Result<Option<String>> {
    for ticket in tickets {
        let key = ticket.key.as_str();
        if ledger.running_turns_of_ticket(key)? > 0 {
            return Ok(Some(format!("a turn of {key} runs")));
        }
        if !executor::runs::of_ticket(&ctx.paths, key).is_empty() {
            return Ok(Some(format!("a job of {key} runs or waits")));
        }
        if let Some(flag) = ticket
            .flags
            .iter()
            .find(|f| *f == WAITS_FOR_SLOT || *f == WAITS_FOR_LIMIT)
        {
            return Ok(Some(format!("{key} has the flag {flag}")));
        }
        if judged.contains(key) {
            return Ok(Some(format!("the Judge has cards of {key}")));
        }
        // A flag such as needs-you, and the cards of a turn, wait for the person.
        if !ticket.flags.is_empty() || asking.contains(key) {
            continue;
        }
        let Some(step) = adapter.step(ticket.state()) else {
            continue;
        };
        let rests = match &step.kind {
            StepKind::Human(_) | StepKind::End => true,
            StepKind::Wait(_) => only_watches(ctx, ledger, ticket, step)?,
            _ => false,
        };
        if !rests {
            return Ok(Some(format!("{key} works at the step {}", step.id)));
        }
    }
    Ok(None)
}
