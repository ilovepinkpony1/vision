//! `vision inspect`, `vision tasks`, and `vision task show | approve | reject | open | done |
//! reopen` (section 11.9).

use std::path::Path;

use ::time::OffsetDateTime;
use anyhow::{bail, Context, Result};
use serde_json::json;

use super::tasks::{self, State, Task};
use super::{session, Start, EVENT_TASK, INSPECTOR};
use crate::cli::TaskCommand;
use crate::ctx::Ctx;
use crate::ledger::Event;
use crate::util::time;

/// `vision inspect`: starts a run of the Inspector now.
pub fn inspect(ctx: &Ctx) -> Result<()> {
    ctx.require_setup()?;
    let ledger = ctx.ledger()?;
    match super::start(ctx, &ledger, "the person asked", time::now())? {
        Start::Started { turn } => println!(
            "Started the Inspector turn {turn}. A later tick makes a task of each proposal. `vision tasks` shows them."
        ),
        Start::Busy { turn } if turn.is_empty() => {
            println!("A turn of the Inspector runs now. A later tick applies it.")
        }
        Start::Busy { turn } => {
            println!("A run of the Inspector is open ({turn}). A later tick applies it.")
        }
    }
    Ok(())
}

/// `vision tasks [--all] [--json]`: the open tasks and the tasks that ended in the last days,
/// or each task.
pub fn list(ctx: &Ctx, all: bool, json: bool) -> Result<()> {
    ctx.require_setup()?;
    let now = time::now();
    let tasks = if all {
        tasks::ordered(tasks::list(&ctx.paths))
    } else {
        tasks::shown(tasks::list(&ctx.paths), now)
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&tasks)?);
        return Ok(());
    }
    if tasks.is_empty() {
        let hours = ctx.config()?.inspector.every_hours;
        let when = if hours == 0 {
            "The Inspector starts no run by itself: inspector.every_hours is 0 in config.toml."
                .to_string()
        } else {
            format!("The Inspector looks for a new task each {hours} hour(s).")
        };
        println!("No Vision task waits. {when} Run `vision inspect` to start a run now.");
        return Ok(());
    }
    println!(
        "{:<6} {:<9} {:<8} {:<8} {:>4}  TITLE",
        "ID", "STATE", "SEVERITY", "AREA", "AGE"
    );
    for task in &tasks {
        println!(
            "{:<6} {:<9} {:<8} {:<8} {:>4}  {}",
            task.id,
            task.state.as_str(),
            task.severity,
            task.area,
            age(task, now),
            task.title
        );
    }
    let proposed = tasks.iter().filter(|t| t.state == State::Proposed).count();
    if proposed > 0 {
        println!(
            "\n{proposed} task(s) wait for your decision: `vision task show ID`, then `vision task approve ID --open` or `vision task reject ID \"WHY\"`."
        );
    }
    Ok(())
}

/// The time since the last change of the state of a task, such as `3h`.
pub fn age(task: &Task, now: OffsetDateTime) -> String {
    time::parse_rfc3339(task.changed()).map_or_else(
        |_| "-".to_string(),
        |at| time::short_age(time::seconds_between(at, now)),
    )
}

/// `vision task ...`.
pub fn run(ctx: &Ctx, command: TaskCommand) -> Result<()> {
    ctx.require_setup()?;
    match command {
        TaskCommand::Show { id, json } => show(ctx, &id, json),
        TaskCommand::Approve { id, open } => approve(ctx, &id, open),
        TaskCommand::Reject { id, why } => reject(ctx, &id, &why),
        TaskCommand::Open { id, herdr } => session::open(ctx, &id, herdr),
        TaskCommand::Done { id, text, report } => done(ctx, &id, text, report.as_deref()),
        TaskCommand::Reopen { id, why } => reopen(ctx, &id, why.as_deref().unwrap_or("")),
    }
}

fn show(ctx: &Ctx, id: &str, json: bool) -> Result<()> {
    let task = tasks::read(&ctx.paths, id)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&task)?);
        return Ok(());
    }
    println!("{}  {}", task.id, task.title);
    println!(
        "{} · severity {} · area {} · proposed {}",
        task.state_text(),
        task.severity,
        task.area,
        task.created
    );
    for (name, text) in [
        ("Finding", &task.finding),
        ("Example", &task.example),
        ("Effect now", &task.effect),
        ("Proposed fix", &task.fix),
    ] {
        println!("\n{name}:\n  {text}");
    }
    if !task.evidence.is_empty() {
        println!("\nEvidence:");
        for item in &task.evidence {
            println!("  {item}");
        }
    }
    if let Some(earlier) = &task.again_of {
        println!("\nThe task {earlier} was about the same problem, and its fix did not hold.");
    }
    if let Some(why) = &task.why {
        println!("\nYou said: {why}");
    }
    if let Some(brief) = &task.brief {
        println!("\nThe brief of its last session: {brief}");
    }
    if let Some(report) = &task.report {
        println!("\nReport of the fix:\n{report}");
    }
    Ok(())
}

/// Records a change of a task as an event of the ledger.
pub fn record(ctx: &Ctx, task: &Task, what: &str, why: Option<&str>) -> Result<()> {
    let event = Event::now("user", EVENT_TASK)
        .ticket(INSPECTOR)
        .detail(json!({
            "task": task.id,
            "what": what,
            "title": task.title,
            "why": why,
        }));
    ctx.ledger()?.add_event(&event)?;
    ctx.log(&format!("inspector: the Vision task {} is {what}", task.id));
    Ok(())
}

fn approve(ctx: &Ctx, id: &str, open: bool) -> Result<()> {
    let task = tasks::approve(&ctx.paths, id, time::now())?;
    record(ctx, &task, "approved", None)?;
    let id = &task.id;
    if !open {
        println!("Approved {id}. Run `vision task open {id}` to start the session of its fix.");
        return Ok(());
    }
    if let Some(why) = session::busy(&tasks::list(&ctx.paths), id) {
        println!("Approved {id}. It waits: {why}.");
        return Ok(());
    }
    if !ctx.config()?.herdr.enabled {
        println!(
            "Approved {id}. [herdr] is off in config.toml, so run `vision task open {id}` in a terminal to start the session of its fix."
        );
        return Ok(());
    }
    println!("Approved {id}.");
    session::open(ctx, id, true)
}

fn reject(ctx: &Ctx, id: &str, why: &str) -> Result<()> {
    let task = tasks::reject(&ctx.paths, id, why, time::now())?;
    record(ctx, &task, "rejected", task.why.as_deref())?;
    println!(
        "Rejected {}. The Inspector reads your reason and does not propose this problem again.",
        task.id
    );
    Ok(())
}

fn done(ctx: &Ctx, id: &str, text: Option<String>, report: Option<&Path>) -> Result<()> {
    let report = match (report, text) {
        (Some(_), Some(_)) => bail!("give the report as a text or with --report FILE, not both"),
        (Some(file), None) => std::fs::read_to_string(file)
            .with_context(|| format!("could not read the report {}", file.display()))?,
        (None, Some(text)) => text,
        (None, None) => String::new(),
    };
    let task = tasks::done(&ctx.paths, id, &report, time::now())?;
    record(ctx, &task, "done", None)?;
    println!(
        "{} is done. Its report is {}.",
        task.id,
        tasks::task_dir(&ctx.paths, &task.id)
            .join(tasks::REPORT)
            .display()
    );
    // The next approved task gets its session now, when a tab can open for it.
    let next = tasks::list(&ctx.paths)
        .into_iter()
        .find(|t| t.state == State::Approved);
    if let Some(next) = next {
        if ctx.config()?.herdr.enabled {
            if let Err(e) = session::open(ctx, &next.id, true) {
                eprintln!(
                    "warning: the session of the next task {} did not open: {e:#}. Run `vision task open {}`",
                    next.id, next.id
                );
            }
        } else {
            println!(
                "The task {} is approved and waits: run `vision task open {}` to start the session of its fix.",
                next.id, next.id
            );
        }
    }
    Ok(())
}

fn reopen(ctx: &Ctx, id: &str, why: &str) -> Result<()> {
    let task = tasks::reopen(&ctx.paths, id, why, time::now())?;
    record(ctx, &task, "opened again", task.why.as_deref())?;
    println!(
        "{} is approved again. Run `vision task open {}` to start a session of its fix.",
        task.id, task.id
    );
    Ok(())
}
