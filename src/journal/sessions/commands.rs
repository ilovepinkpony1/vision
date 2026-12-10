//! `vision sessions archive | search | fetch`.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Result};
use serde::Serialize;

use super::summary::{self, SessionEntry};
use super::{archive, plan, record_run, session_key, summary_entries};
use crate::cli::SessionsCommand;
use crate::ctx::Ctx;
use crate::journal::archive::Store;
use crate::journal::errors::cut;
use crate::journal::search::words;

/// The hits of `vision sessions search` with no `--limit`.
const DEFAULT_LIMIT: usize = 10;

pub fn run(ctx: &Ctx, command: SessionsCommand) -> Result<()> {
    ctx.require_setup()?;
    match command {
        SessionsCommand::Archive { dry_run } => archive_command(ctx, dry_run),
        SessionsCommand::Search { text, json, limit } => search_command(ctx, &text, json, limit),
        SessionsCommand::Fetch { session, to } => fetch_command(ctx, &session, to),
    }
}

fn archive_command(ctx: &Ctx, dry_run: bool) -> Result<()> {
    let config = ctx.config()?;
    if !config.sessions.enabled {
        bail!("the archive of the sessions is off. Set sessions.enabled = true in config.toml, with archive.dir or archive.bucket");
    }
    let ledger = ctx.ledger()?;
    let plan = plan(ctx, &ledger, SystemTime::now())?;
    if dry_run {
        println!(
            "{} session file(s) wait for the archive, {} summar(y/ies) wait, {} file(s) still change, {} file(s) are in the archive. Nothing changed",
            plan.copies.len(),
            plan.summaries.len(),
            plan.changing,
            plan.archived
        );
        for file in &plan.copies {
            println!("copy     {}", session_key(&config.archive, &file.rel));
        }
        for row in &plan.summaries {
            println!("summary  {}", row.session);
        }
        return Ok(());
    }
    let store = Store::new(&config.archive)?;
    let report = archive(ctx, &ledger, &store, &plan, None)?;
    record_run(&ledger, "user", &report)?;
    println!(
        "{} session file(s) went to the archive ({}); {} were there already; {} summar(y/ies) written; {} file(s) still change",
        report.copied.len(),
        crate::util::fs::human_bytes(report.bytes),
        report.same,
        report.summaries,
        plan.changing + report.moved
    );
    for failure in &report.failed {
        println!("failed: {failure}");
    }
    if !report.failed.is_empty() {
        bail!(
            "{} step(s) of the archive of the sessions failed",
            report.failed.len()
        );
    }
    Ok(())
}

/// One session that a search found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Hit {
    session: String,
    project: String,
    /// The day of the start, such as 2026-11-02.
    date: String,
    started: Option<String>,
    title: Option<String>,
    first_ask: Option<String>,
    archive: Option<String>,
    entry: PathBuf,
}

fn hit_of(entry: SessionEntry) -> Hit {
    Hit {
        date: entry
            .started
            .as_deref()
            .map(|s| s.chars().take(10).collect())
            .unwrap_or_default(),
        session: entry.session,
        project: entry.project,
        started: entry.started,
        title: entry.title,
        first_ask: entry.first_ask,
        archive: entry.archive,
        entry: entry.path,
    }
}

fn search_command(ctx: &Ctx, text: &str, json: bool, limit: Option<usize>) -> Result<()> {
    if text.trim().is_empty() {
        bail!("give a text to search for, such as `vision sessions search \"export\"`");
    }
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, 100);
    let hits = local_search(&ctx.paths.session_journal_dir(), text, limit);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "hits": hits }))?
        );
        return Ok(());
    }
    if hits.is_empty() {
        println!("No session fits.");
        return Ok(());
    }
    println!("{} session(s):", hits.len());
    for hit in &hits {
        println!("{}  {}  {}", hit.session, hit.date, hit.project);
        if let Some(ask) = &hit.first_ask {
            println!("    {}", cut(ask, 160));
        }
        if let Some(key) = &hit.archive {
            println!("    archive: {key}");
        }
    }
    println!("Bring one back with `vision sessions fetch SESSION-ID --to DIR`.");
    Ok(())
}

/// The plain search over the summary files: more words of the query first, the newest
/// session first among equals.
fn local_search(journal: &Path, text: &str, limit: usize) -> Vec<Hit> {
    let words = words(&[text.to_string()]);
    if words.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, SessionEntry)> = summary_entries(journal)
        .into_iter()
        .filter_map(|p| summary::read_entry(&p))
        .filter_map(|entry| {
            let lower = entry.text.to_lowercase();
            let score = words.iter().filter(|w| lower.contains(w.as_str())).count();
            (score > 0).then_some((score, entry))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.started.cmp(&a.1.started)));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, entry)| hit_of(entry))
        .collect()
}

fn fetch_command(ctx: &Ctx, session: &str, to: Option<PathBuf>) -> Result<()> {
    let ledger = ctx.ledger()?;
    let to = match to {
        Some(to) => to,
        None => std::env::current_dir()?,
    };
    let files = super::fetch(ctx, &ledger, session, &to)?;
    println!("{} file(s) of the session are back:", files.len());
    for file in &files {
        println!("{}", file.display());
    }
    Ok(())
}
