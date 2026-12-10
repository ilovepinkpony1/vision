//! `vision wiki file [--all] | lint | search`.

use anyhow::{bail, Result};

use super::librarian::{self, Start};
use super::{lint, pages, search};
use crate::cli::WikiCommand;
use crate::ctx::Ctx;
use crate::util::time;

/// The pages of `vision wiki search` with no `--limit`.
const DEFAULT_LIMIT: usize = 10;

pub fn run(ctx: &Ctx, command: WikiCommand) -> Result<()> {
    ctx.require_setup()?;
    match command {
        WikiCommand::File { all } => file(ctx, all),
        WikiCommand::Lint => lint_command(ctx),
        WikiCommand::Search { text, limit } => search_command(ctx, &text, limit),
    }
}

fn file(ctx: &Ctx, all: bool) -> Result<()> {
    let ledger = ctx.ledger()?;
    if all {
        let count = ledger.forget_filed()?;
        println!(
            "{count} journal entr(y/ies) wait for the Librarian again. The tick files them, at most {} in each run, one run at a time.",
            ctx.config()?.librarian.batch
        );
        return Ok(());
    }
    match librarian::start(ctx, &ledger, "the person asked", "user", time::now())? {
        Start::Started {
            turn,
            entries,
            notes,
        } => println!(
            "Started the Librarian turn {turn} with {entries} journal entr(y/ies) and {notes} note(s). A later tick tests its changes and commits them."
        ),
        Start::Nothing => println!("Nothing waits for the Librarian."),
        Start::Busy { turn } => {
            println!("A run of the Librarian is open ({turn}). A later tick applies it.")
        }
    }
    Ok(())
}

fn lint_command(ctx: &Ctx) -> Result<()> {
    let dir = ctx.paths.wiki_dir();
    if !dir.join(".git").exists() {
        bail!("the wiki is missing. Run `vision init` to make it");
    }
    let problems = lint::lint(&dir);
    if problems.is_empty() {
        println!("The wiki passes: {} page(s).", pages(&dir).len());
        return Ok(());
    }
    for problem in &problems {
        println!("{problem}");
    }
    bail!("the wiki has {} problem(s)", problems.len())
}

fn search_command(ctx: &Ctx, text: &str, limit: Option<usize>) -> Result<()> {
    if text.trim().is_empty() {
        bail!("give a text to search for, such as `vision wiki search \"ENOENT\"`");
    }
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, 100);
    let hits = search::search(&ctx.paths.wiki_dir(), &[text.to_string()], limit);
    if hits.is_empty() {
        println!("No page fits.");
        return Ok(());
    }
    for hit in &hits {
        println!("{}  {}", hit.page, hit.description);
        for line in &hit.lines {
            println!("    {line}");
        }
    }
    Ok(())
}
