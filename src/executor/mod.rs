//! The executor (section 12): the only door to the outside. It holds the secrets, and it alone
//! starts the scripts of the adapter.
//!
//! The library API that the pipeline builds on:
//!
//! - Facts: [`observe_queue`] and [`observe_ticket`] call `bin/observe` and give typed values;
//!   [`TicketFacts::watch_text`] gives the value of a `watch` path for `on`.
//! - Operations: [`request`] records an operation as `pending` with its idempotency key, tests
//!   the gates when the verb has `leaves`, and runs it when the mode of the verb allows. It
//!   gives an [`OperationResult`] whose [`Outcome`] says what happened and whether the person is
//!   needed ([`Outcome::needs_you`]). [`lookup`] reads the stored operation of a request without
//!   running anything. [`reconcile`] asks `act` again about each `executing` or `uncertain`
//!   operation. [`approve`] runs an operation that waits for the person, and [`waiting`] gives
//!   each such operation as data.
//! - Modes: [`mode_of`] gives the mode of a verb, and [`change_mode`] moves it on the ladder.
//! - Jobs and reads: [`job`] runs a job and stores its checks and its documents, and
//!   [`job_passed`] says whether a job passed at a commit. [`read`] serves a read verb that a
//!   turn asked for, and gives its documents.
//! - The script runner is [`Runner`] with [`Secrets`]; the gates are the pure functions of
//!   [`gates`].
//!
//! Each call that changes state must run under the lock of the tick: inside a tick, or after
//! [`crate::lock::TickLock::try_acquire`], as `vision approve` does. A refused gate ends a
//! command with [`crate::exit::Stop::GateRefused`] (exit code 2).

mod clean;
mod commands;
mod context;
pub mod gates;
mod jobs;
mod observe;
mod ops;
pub mod runs;
mod scripts;

use anyhow::Result;

use crate::cli::ExecutorCommand;
use crate::ctx::Ctx;
use crate::ledger::Ledger;
use crate::snapshot::Need;
use crate::tick::{JobRun, OperationRun, Pass};

pub use clean::{Document, DOCUMENT_MAX, RESERVED_DOCUMENTS};
pub use context::{diff, short, TicketContext};
pub use jobs::{
    job, job_command, job_passed, job_passed_with, job_source, read, write_documents, JobCall,
    JobResult, ReadAnswer, JOB_CHECK,
};
pub use observe::{
    observe_outside, observe_queue, observe_ticket, seen_comments, CiFacts, PrFacts, QueueTicket,
    TicketFacts, SEEN_COMMENTS,
};
pub use ops::{
    approve, approve_command, args_hash, change_mode, commit_arg, demoted, idempotency_key, lookup,
    mode_of, once_key, operation, operations_of, promoted, reconcile, release_failed, request,
    waiting, OpState, OperationResult, Outcome, SetValues, APPROVED_PLAN, LADDER,
};
pub use scripts::{
    Answer, Builtin, Runner, Script, ScriptError, Secrets, SessionEnv, DEFAULT_TIMEOUT, PASSED_ENV,
};

/// `vision approve`, `promote`, and `demote`.
pub fn run(ctx: &Ctx, command: ExecutorCommand) -> Result<()> {
    ctx.require_setup()?;
    match command {
        ExecutorCommand::Approve {
            key,
            verb,
            commit,
            op,
        } => commands::approve(ctx, &key, &verb, &commit, op.as_deref()),
        ExecutorCommand::Promote { verb } => commands::ladder(ctx, &verb, true),
        ExecutorCommand::Demote { verb } => commands::ladder(ctx, &verb, false),
        ExecutorCommand::JobRun { id } => runs::run_command(ctx, &id),
    }
}

/// Tick step 3: reconcile each operation in the state `executing` or `uncertain`.
/// An `uncertain` operation never runs again by itself.
pub fn reconcile_operations(pass: &mut Pass) -> Result<()> {
    reconcile(pass.ctx, &pass.ledger)?;
    Ok(())
}

/// Tick step 7 for [`crate::tick::Action::RunJob`]: ask for a run of the job in the background,
/// unless one of the same job of the ticket waits or runs. A later pass collects its checks and
/// its documents ([`runs::collect`]). A job that does not pass is a result, not an error.
pub fn run_job(pass: &mut Pass, run: &JobRun) -> Result<()> {
    if runs::in_flight_of(&pass.ctx.paths, run.ticket.as_str(), &run.job).is_some() {
        return Ok(());
    }
    runs::request(pass.ctx, &pass.ledger, run, None)?;
    Ok(())
}

/// Tick step 4: collect each job that ended in the background, and start the waiting ones.
pub fn collect_runs(pass: &mut Pass) -> Result<()> {
    runs::collect(pass.ctx, &pass.ledger)
}

/// Tick step 7 for [`crate::tick::Action::RunOperation`]: record the operation as `pending`
/// with its idempotency key, test the gates, and run it when the mode of its verb allows.
/// A refused, held, or failed operation is a result, which the pipeline reads with [`lookup`].
pub fn run_operation(pass: &mut Pass, operation: &OperationRun) -> Result<()> {
    request(pass.ctx, &pass.ledger, operation)?;
    Ok(())
}

/// The operations that wait for `vision approve`. `Need.id` is `<verb> <commit>`.
pub fn needs(_ctx: &Ctx, ledger: &Ledger) -> Result<Vec<Need>> {
    ops::needs(ledger)
}
