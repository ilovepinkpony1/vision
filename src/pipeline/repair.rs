//! The repair of a red env (section 11.3): one ticket at a time.
//!
//! The branch of an env holds the work of many tickets, so its red CI is one failure that each of
//! them sees. A wait step sends its ticket to the repair by the value red of the path
//! `envs.<name>.ci`. While another ticket is at the step of that move, or later in the repair, the
//! move waits: the ticket stays at its wait step, with no turn and no entry for a cap.

use std::collections::BTreeSet;

use ::time::OffsetDateTime;
use anyhow::Result;

use super::machine::{active_tickets, save, Ticket};
use super::state::{WAITS_FOR_LIMIT, WAITS_FOR_SLOT};
use crate::adapter::{Adapter, Step, StepKind};
use crate::ctx::Ctx;
use crate::ledger::Ledger;
use crate::util::time;

/// The value of `envs.<name>.ci` that starts a repair.
const RED: &str = "red";

/// The env whose red CI makes the move `how` of a wait step, with the path of its CI. `None` for
/// each other move.
fn red_env(ticket: &Ticket, step: &Step, how: &str) -> Option<(String, String)> {
    let StepKind::Wait(wait) = &step.kind else {
        return None;
    };
    let visit = ticket.visit();
    let path = match &visit.interrupt {
        Some(hit) if hit.how() == how => (hit.value == RED).then(|| hit.path.clone())?,
        _ if how == format!("on {RED}") => wait.watch.clone(),
        _ => return None,
    };
    let env = path.strip_prefix("envs.")?.strip_suffix(".ci")?.to_string();
    Some((env, path))
}

/// The steps of a repair from the step `to` on: the wait steps that a red `path` leads through,
/// such as one more run of the failed jobs, the step where that ends, such as the turn of the
/// fix, and the check and act steps after it, such as the push of the fix. The next step of
/// another kind ends the repair.
fn steps_from(adapter: &Adapter, path: &str, to: &str) -> BTreeSet<String> {
    let mut steps = BTreeSet::new();
    let mut open = vec![(to.to_string(), true)];
    while let Some((id, by_red)) = open.pop() {
        let Some(step) = adapter.step(&id) else {
            continue;
        };
        let follows = matches!(step.kind, StepKind::Check(_) | StepKind::Act(_));
        if !(by_red || follows) || !steps.insert(id) {
            continue;
        }
        match &step.kind {
            StepKind::Wait(wait) => {
                let on = (wait.watch == path).then(|| step.on.get(RED)).flatten();
                let red = on.or_else(|| wait.interrupt.get(path)?.get(RED));
                open.extend(red.map(|to| (to.clone(), true)));
            }
            kind => {
                open.extend(step.next.clone().map(|to| (to, false)));
                if let StepKind::Check(check) = kind {
                    open.push((check.fail.clone(), false));
                }
            }
        }
    }
    steps
}

/// True when the move `how` to the step `to` waits for the repair of another ticket. The visit
/// then forgets the red value, because the repair can end before the next look, and its limit
/// starts again, because the env takes no deploy during the repair. An interrupt of another path
/// that fired at the same look takes the place of the red one.
///
/// A ticket with a flag that the person clears holds no repair. So a repair that stopped never
/// blocks the env, and the next ticket starts one.
#[allow(clippy::too_many_arguments)]
pub(super) fn waits_for_other(
    ctx: &Ctx,
    ledger: &Ledger,
    adapter: &Adapter,
    ticket: &mut Ticket,
    step: &Step,
    to: &str,
    how: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let Some((env, path)) = red_env(ticket, step, how) else {
        return Ok(false);
    };
    let steps = steps_from(adapter, &path, to);
    let holder = active_tickets(ledger)?.into_iter().find(|other| {
        other.key != ticket.key
            && steps.contains(other.state())
            && other
                .flags
                .iter()
                .all(|f| f == WAITS_FOR_SLOT || f == WAITS_FOR_LIMIT)
    });
    let Some(holder) = holder else {
        return Ok(false);
    };
    let holder = holder.key.to_string();
    let at = time::rfc3339(now);
    let mut first = false;
    if let Some(visit) = ticket.counts.visit.as_mut() {
        first = visit.held_by.as_ref() != Some(&holder);
        if visit.interrupt.is_some() {
            visit.interrupt = visit.next_interrupt.take();
        } else {
            visit.watched = None;
        }
        visit.since = Some(at.clone());
        visit.held_by = Some(holder.clone());
    }
    save(ledger, ticket, &at, None)?;
    if first {
        ctx.log(&format!(
            "pipeline: {} waits at the step {} while {holder} repairs the red CI of the env {env}",
            ticket.key, step.id
        ));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps of the sample adapter for one env, with a review of the branch after a fix of
    /// the ticket.
    const STEPS: &str = r#"
name = "demo"
base = "origin/main"

[[step]]
id = "deployed"
kind = "wait"
watch = "envs.staging.deployed"
on = { "true" = "done" }
interrupt = { "envs.staging.ci" = { red = "rerun" } }

[[step]]
id = "rerun"
kind = "wait"
watch = "envs.staging.ci"
on = { green = "deployed", red = "fix" }

[[step]]
id = "fix"
kind = "turn"
agent = "builder"
turn = "worker"
expects = ["doc:ci-fix.md"]
cap = "ci_fix"
next = "fixed"

[[step]]
id = "fixed"
kind = "check"
doc = "ci-fix.md"
line = "Fixed in: staging"
next = "push-fix"
fail = "fixed-branch"

[[step]]
id = "push-fix"
kind = "act"
run = ["git.push"]
next = "deployed"

[[step]]
id = "fixed-branch"
kind = "check"
doc = "ci-fix.md"
line = "Fixed in: branch"
next = "review"
fail = "deployed"

[[step]]
id = "review"
kind = "turn"
agent = "reviewer"
turn = "worker"
expects = ["doc:review.md"]
next = "deployed"

[[step]]
id = "done"
kind = "end"

[verbs."git.push"]
mode = "auto"
"#;

    #[test]
    fn a_repair_goes_from_the_red_run_to_the_push_of_the_fix() {
        let adapter = Adapter::parse(STEPS, std::path::Path::new("/adapters/demo")).unwrap();
        let steps = |to: &str| -> Vec<String> {
            steps_from(&adapter, "envs.staging.ci", to)
                .into_iter()
                .collect()
        };
        assert_eq!(
            steps("rerun"),
            ["fix", "fixed", "fixed-branch", "push-fix", "rerun"]
        );
        // A ticket at the rerun waits only for a fix that started: two tickets at the rerun
        // never wait for each other.
        assert_eq!(steps("fix"), ["fix", "fixed", "fixed-branch", "push-fix"]);
    }
}
