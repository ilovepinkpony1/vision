//! Vision takes a ticket from a tracker to a pull request that is ready to merge.
//!
//! The specification is `docs/design.md`. This crate is one binary with a library: `main.rs`
//! parses the command line and calls [`run`].

pub mod adapter;
pub mod adapters;
pub mod app;
pub mod cli;
pub mod config;
pub mod ctx;
pub mod curator;
pub mod doctor;
pub mod escapes;
pub mod executor;
pub mod exit;
pub mod explainer;
pub mod friendly;
pub mod init;
pub mod inspector;
pub mod install;
pub mod journal;
pub mod ledger;
pub mod lock;
pub mod login;
pub mod mechanic;
pub mod memory;
pub mod models;
pub mod page;
pub mod paths;
pub mod pipeline;
pub mod questions;
pub mod running;
pub mod snapshot;
pub mod status;
pub mod tick;
pub mod turn;
pub mod util;
pub mod wiki;

use anyhow::Result;

use cli::{Cli, Command};
use ctx::Ctx;

/// Runs one parsed command line.
pub fn run(cli: Cli) -> Result<()> {
    // A call of a built-in adapter and `vision app-token` need no home of Vision: the executor
    // starts the first one with a plain environment, and a secret command runs the second one.
    match &cli.command {
        Command::AdapterScript { name, script } => return adapter_script(name, script),
        Command::AppToken(args) => return adapters::jira_github::app_token::command(args),
        _ => {}
    }
    let ctx = Ctx::from_env();
    if let Command::Prompt = cli.command {
        // The shell prompt must never fail loudly, even without a home.
        status::prompt(ctx.ok().as_ref());
        return Ok(());
    }
    dispatch(&ctx?, cli.command)
}

/// `vision adapter-script NAME SCRIPT`: the call wrote its own output, so only its exit code
/// is left.
fn adapter_script(name: &str, script: &str) -> Result<()> {
    match adapters::run_script(name, script) {
        0 => Ok(()),
        code => Err(exit::Stop::Exit(code).into()),
    }
}

fn dispatch(ctx: &Ctx, command: Command) -> Result<()> {
    match command {
        Command::Init => init::run(ctx),
        Command::Config { json } => config::show(ctx, json),
        Command::Status { json } => status::status(ctx, json),
        Command::Watch => status::watch(ctx),
        Command::Prompt => {
            status::prompt(Some(ctx));
            Ok(())
        }
        Command::Tick => tick::command(ctx),
        Command::On => status::switch(ctx, false),
        Command::Off => status::switch(ctx, true),
        Command::Doctor { json } => doctor::run(ctx, json),
        Command::Pipeline(command) => pipeline::run(ctx, command),
        Command::Turn(command) => turn::run(ctx, command),
        Command::Discuss { key, herdr } => app::discuss::command(ctx, &key, herdr),
        Command::Unblock { herdr } => app::unblock::command(ctx, herdr),
        Command::Questions(command) => questions::run(ctx, command),
        Command::Memory(args) => memory::run(ctx, args),
        Command::Curate => curator::run(ctx),
        Command::Inspect => inspector::commands::inspect(ctx),
        Command::Tasks { all, json } => inspector::commands::list(ctx, all, json),
        Command::Task(command) => inspector::commands::run(ctx, command),
        Command::Model(args) => models::run(ctx, args),
        Command::Executor(command) => executor::run(ctx, command),
        Command::Journal(command) => journal::run(ctx, command),
        Command::Archive(args) => journal::run_archive(ctx, args),
        Command::Sessions(command) => journal::sessions::run(ctx, command),
        Command::Wiki(command) => wiki::run(ctx, command),
        Command::Install { print } => install::install(ctx, print),
        Command::Uninstall { print } => install::uninstall(ctx, print),
        Command::AdapterScript { name, script } => adapter_script(&name, &script),
        Command::AppToken(args) => adapters::jira_github::app_token::command(&args),
    }
}
