//! The pipeline (section 11.3): it moves each ticket through the steps of the adapter, and it
//! owns the ticket commands.
//!
//! - The tick hooks: [`test_end_facts`] (step 5), [`select_actions`] (step 6), [`set_flag`]
//!   (step 7), [`idle_move`] (step 7, when the tick has no other work), and
//!   [`launch_request`], which turns a step into the request of a turn.
//! - [`decide`] holds the decisions as pure functions; the hooks only gather the facts and
//!   apply the answer.
//! - [`needs`] gives the plans that wait for approval and the tickets that need the person;
//!   [`status_rows`] gives the rows of `vision status`.
//! - [`run`] is `vision pick`, `take`, `plan`, `approve-plan`, `log`, `diff`, `stop`, `retry`,
//!   and `report`.
//!
//! The core knows no project: the steps, the verbs, and the jobs are data of `adapter.toml`.

mod ask;
pub mod commands;
pub mod decide;
pub mod docs;
pub mod facts;
pub mod follow;
pub mod gates;
pub mod git_verbs;
mod idle;
pub mod kind;
mod machine;
pub mod refusals;
mod repair;
mod request;
pub mod resume;
mod rework;
pub mod rounds;
pub mod slots;
pub mod state;
mod team;
pub mod view;

use anyhow::Result;

use crate::cli::PipelineCommand;
use crate::ctx::Ctx;
use crate::ledger::Ledger;
use crate::snapshot::Need;
use crate::tick::{Action, FlagSet, Pass, TurnStart};
use crate::turn::LaunchRequest;

pub use commands::{
    diff_of, hash_fits, money, plan_of, render_report, report_of, step_order, timeline, DiffView,
    LogEntry, Measures, PlanView, Report, BY_HAND,
};
pub use machine::{crash_point, CRASH_CODE, CRASH_ENV};
pub(crate) use view::web_pages;
pub use view::{drop_stopped, plan_hash, stopped_keys, unread_notices, TicketView, SHORT_HASH};

/// `vision pick`, `take`, `plan`, `approve-plan`, `log`, `diff`, `stop`, `retry`, `report`, and
/// `kind`.
pub fn run(ctx: &Ctx, command: PipelineCommand) -> Result<()> {
    match command {
        PipelineCommand::Pick { json } => commands::pick(ctx, json),
        PipelineCommand::Take { keys, step } => commands::take(ctx, &keys, step.as_deref()),
        PipelineCommand::Plan { key } => commands::plan(ctx, &key),
        PipelineCommand::ApprovePlan { key, hash } => commands::approve_plan(ctx, &key, &hash),
        PipelineCommand::Log { key, json } => commands::log(ctx, &key, json),
        PipelineCommand::Diff { key, json } => commands::diff(ctx, &key, json),
        PipelineCommand::Stop { key } => commands::stop(ctx, &key),
        PipelineCommand::Remove { key } => commands::remove(ctx, &key),
        PipelineCommand::Retry {
            key,
            step,
            new_branch,
        } => commands::retry(ctx, &key, step.as_deref(), new_branch),
        PipelineCommand::Report { key, week, json } => {
            commands::report(ctx, key.as_ref(), week, json)
        }
        PipelineCommand::Kind { key, name } => kind::kind_command(ctx, &key, &name),
    }
}

/// Tick step 5: for each ticket, read the facts of its step and test its end facts.
pub fn test_end_facts(pass: &mut Pass) -> Result<()> {
    machine::test_end_facts(pass)
}

/// Tick step 6: the next action of each ticket. A ticket with nothing to do has no action.
pub fn select_actions(pass: &mut Pass) -> Result<Vec<Action>> {
    machine::select_actions(pass)
}

/// Tick step 7 for [`Action::SetFlag`]: set the flag on the ticket.
pub fn set_flag(pass: &mut Pass, flag: &FlagSet) -> Result<()> {
    machine::set_flag(pass, flag)
}

/// Tick step 7, after a tick that started no action: when no ticket works, one ticket moves by
/// `idle` of its wait step. A failure goes to the log and never fails the tick.
pub fn idle_move(pass: &mut Pass) {
    idle::tick(pass)
}

/// The launch request of a turn step: the working folder, the facts of the step, the session
/// view, and the expected documents of `start`, for [`crate::turn::launch`].
pub fn launch_request(pass: &mut Pass, start: &TurnStart) -> Result<LaunchRequest> {
    request::build(pass.ctx, &pass.ledger, start)
}

/// The plans that wait for `vision approve-plan`, and the tickets with the flag "needs you"
/// or "paused".
pub fn needs(ctx: &Ctx, ledger: &Ledger) -> Result<Vec<Need>> {
    view::needs(ctx, ledger)
}

/// The notices that wait until the person reads them (section 15).
pub fn notice_needs(ledger: &Ledger) -> Result<Vec<Need>> {
    view::notice_needs(ledger)
}

/// The rows of `vision status`, one for each ticket. `needs` are the needs of each module.
pub fn status_rows(ctx: &Ctx, ledger: &Ledger, needs: &[Need]) -> Result<Vec<TicketView>> {
    view::rows(ctx, ledger, needs)
}
