//! `vision doctor`: tests the setup. It prints one line for each test, records each result in
//! the `health` table, and exits with code 1 when a test fails.

use anyhow::Result;
use serde::Serialize;

use crate::config::Config;
use crate::ctx::Ctx;
use crate::exit::Stop;
use crate::install;
use crate::ledger::{HealthRow, Ledger, SCHEMA_VERSION};
use crate::status::read_heartbeat;
use crate::util::process::find_program;
use crate::util::{git, time};

/// A heartbeat older than this many seconds is stale: three ticks were missed.
pub const FRESH_SECONDS: i64 = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

impl Level {
    fn word(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Warn => "warn",
            Level::Fail => "fail",
        }
    }
}

/// The result of one test.
#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub test: &'static str,
    pub result: Level,
    pub detail: String,
}

impl Check {
    fn new(test: &'static str, result: Level, detail: impl Into<String>) -> Check {
        Check {
            test,
            result,
            detail: detail.into(),
        }
    }
}

#[derive(Serialize)]
struct Report<'a> {
    ok: bool,
    tests: &'a [Check],
}

/// `vision doctor [--json]`.
pub fn run(ctx: &Ctx, json: bool) -> Result<()> {
    let (checks, ledger) = run_checks(ctx);
    if let Some(ledger) = &ledger {
        if let Err(e) = record(ledger, &checks) {
            eprintln!("warning: could not record the results in the health table: {e:#}");
        }
    }
    let failed = checks.iter().filter(|c| c.result == Level::Fail).count();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&Report {
                ok: failed == 0,
                tests: &checks
            })?
        );
    } else {
        print!("{}", render(&checks));
    }
    if failed > 0 {
        return Err(Stop::Reported(format!("{failed} test(s) failed")).into());
    }
    Ok(())
}

/// Runs each test in order. Gives the ledger when it opened, so that the results can be recorded.
pub fn run_checks(ctx: &Ctx) -> (Vec<Check>, Option<Ledger>) {
    let (ledger_check, ledger) = check_ledger(ctx);
    let mut checks = vec![
        check_home(ctx),
        check_config(ctx),
        ledger_check,
        check_heartbeat(ctx),
        check_git(ctx),
        check_claude(ctx),
        check_codex(ctx),
    ];
    checks.extend(check_plugins(ctx));
    checks.push(check_memory(ctx));
    checks.push(check_adapter(ctx));
    checks.extend(check_clones(ctx));
    checks.push(check_journal(ctx));
    checks.push(check_wiki(ctx, ledger.as_ref()));
    checks.push(check_archive(ctx));
    checks.push(check_sessions(ctx, ledger.as_ref()));
    (checks, ledger)
}

/// The archive of the sessions of Claude Code: off, or what the archive holds and what waits.
/// The test reads the folder of the sessions and the ledger, and writes nothing.
fn check_sessions(ctx: &Ctx, ledger: Option<&Ledger>) -> Check {
    let config = match ctx.config() {
        Ok(config) => config,
        Err(e) => return Check::new("sessions", Level::Fail, format!("{e:#}")),
    };
    if !config.sessions.enabled {
        return Check::new("sessions", Level::Ok, "off (sessions.enabled is false)");
    }
    let Some(ledger) = ledger else {
        return Check::new("sessions", Level::Fail, "the ledger does not open");
    };
    let projects = match config.sessions.projects_path() {
        Ok(projects) => projects,
        Err(e) => return Check::new("sessions", Level::Fail, format!("{e:#}")),
    };
    match crate::journal::sessions::health(ctx, ledger) {
        Ok(health) => {
            let detail = format!(
                "{} file(s) of {} session(s) archived ({} gzip); {} wait, {} of them still change; {} summar(y/ies)",
                health.archived,
                health.sessions,
                crate::util::fs::human_bytes(health.archive_bytes),
                health.waiting,
                health.changing,
                health.summaries,
            );
            if projects.is_dir() {
                Check::new("sessions", Level::Ok, detail)
            } else {
                Check::new(
                    "sessions",
                    Level::Warn,
                    format!("{detail}. The folder {} does not exist", projects.display()),
                )
            }
        }
        Err(e) => Check::new("sessions", Level::Fail, format!("{e:#}")),
    }
}

/// The wiki of the agents: its pages, what waits for the Librarian, the last good run, and the
/// tests of its pages. The test writes nothing.
fn check_wiki(ctx: &Ctx, ledger: Option<&Ledger>) -> Check {
    let dir = ctx.paths.wiki_dir();
    if !dir.join(".git").exists() {
        return Check::new(
            "wiki",
            Level::Warn,
            "the wiki is missing. The next work turn or `vision init` makes it",
        );
    }
    let pages = crate::wiki::pages(&dir).len();
    let waiting = ledger
        .and_then(|l| crate::wiki::librarian::waiting(ctx, l).ok())
        .map_or(0, |w| w.len());
    let last = ledger
        .and_then(|l| crate::wiki::librarian::last_applied(l).ok().flatten())
        .map_or_else(
            || "no run yet".to_string(),
            |at| format!("the last run at {at}"),
        );
    let detail = format!(
        "{pages} page(s); {waiting} journal entr(y/ies) and note(s) wait for the Librarian; {last}"
    );
    let streak = ledger
        .and_then(|l| crate::wiki::librarian::failure_streak(l).ok())
        .unwrap_or(0);
    let auto = ctx.config().map_or(true, |c| c.librarian.auto);
    let detail = if auto {
        detail
    } else {
        format!("{detail}. librarian.auto is false, so only `vision wiki file` starts a run")
    };
    let problems = crate::wiki::lint::lint(&dir);
    if streak >= crate::wiki::librarian::FAILURES_FOR_NOTICE {
        Check::new(
            "wiki",
            Level::Warn,
            format!(
                "{detail}. The last {streak} runs failed, so the tick starts no run. Read log/vision.log, then run `vision wiki file`"
            ),
        )
    } else if problems.is_empty() {
        Check::new("wiki", Level::Ok, detail)
    } else {
        Check::new(
            "wiki",
            Level::Warn,
            format!(
                "{detail}. `vision wiki lint` finds {} problem(s)",
                problems.len()
            ),
        )
    }
}

/// The journal: the count of its entries.
fn check_journal(ctx: &Ctx) -> Check {
    let entries = crate::journal::entry_files(&ctx.paths.journal_dir()).len();
    Check::new("journal", Level::Ok, format!("{entries} entr(y/ies)"))
}

/// The archive: off, the local folder and its size, or the bucket and whether the aws program
/// answers for its prefix.
fn check_archive(ctx: &Ctx) -> Check {
    let archive = match ctx.config() {
        Ok(config) => &config.archive,
        Err(e) => return Check::new("archive", Level::Fail, format!("{e:#}")),
    };
    if !archive.on() {
        return Check::new(
            "archive",
            Level::Ok,
            "off (archive.dir and archive.bucket are empty)",
        );
    }
    match crate::journal::archive::Store::new(archive).and_then(|store| store.probe()) {
        Ok(text) => Check::new("archive", Level::Ok, text),
        Err(e) => Check::new("archive", Level::Fail, format!("{e:#}")),
    }
}

/// The plugins of `claude.plugins`, by name, with the number of their skills. A folder that
/// does not exist or that holds no plugin fails. With no folder in the list, there is no line.
fn check_plugins(ctx: &Ctx) -> Option<Check> {
    let config = ctx.config().ok()?;
    if config.claude.plugins.is_empty() {
        return None;
    }
    let mut found = Vec::new();
    let mut problems = Vec::new();
    for entry in &config.claude.plugins {
        let dir = match crate::paths::expand_tilde(entry) {
            Ok(dir) => dir,
            Err(e) => {
                problems.push(format!("`{entry}`: {e:#}"));
                continue;
            }
        };
        match crate::turn::find_plugins(&dir) {
            Ok(plugins) if plugins.is_empty() => problems.push(format!(
                "`{entry}` holds no plugin: neither it nor a folder in it has .claude-plugin/plugin.json"
            )),
            Ok(plugins) => found.extend(plugins.into_iter().map(|p| {
                format!(
                    "{} ({} skill{}) at {}",
                    p.name,
                    p.skills,
                    if p.skills == 1 { "" } else { "s" },
                    crate::paths::tilde_display(&p.dir)
                )
            })),
            Err(e) => problems.push(format!("`{entry}`: {e:#}")),
        }
    }
    let list = if found.is_empty() {
        "no plugin".to_string()
    } else {
        found.join("; ")
    };
    Some(if problems.is_empty() {
        Check::new(
            "plugins",
            Level::Ok,
            format!("{list}. Each work turn gets them with the tool Skill"),
        )
    } else {
        Check::new(
            "plugins",
            Level::Fail,
            format!(
                "{}. Fix claude.plugins in config.toml. Found: {list}",
                problems.join("; ")
            ),
        )
    })
}

/// One line `clone` for each entry of `clones`: its path, "worktree of <main checkout>" for a
/// git worktree, and the names of its `env` keys and its `adapter` keys. The folder must exist
/// and be the top folder of a git work tree, and the common git folder of a worktree must
/// exist. A name that the `env` of one clone sets, and that another clone and `claude.env` do
/// not set, is a warning on the line of that other clone: a session there runs without it,
/// and a project that separates its clones by such a name uses the values of its primary
/// clone. With no clone, there is no line.
fn check_clones(ctx: &Ctx) -> Vec<Check> {
    let Ok(config) = ctx.config() else {
        return Vec::new();
    };
    let mut checks = Vec::new();
    for (at, entry) in config.clones.iter().enumerate() {
        let dir = match crate::paths::expand_tilde(&entry.path) {
            Ok(dir) => dir,
            Err(e) => {
                checks.push(Check::new("clone", Level::Fail, format!("{e:#}")));
                continue;
            }
        };
        let shown = crate::paths::tilde_display(&dir);
        if !dir.is_dir() {
            checks.push(Check::new(
                "clone",
                Level::Fail,
                format!("{shown} does not exist. Make the clone there, or remove it from clones in config.toml"),
            ));
            continue;
        }
        if !git::is_repo_root(&dir) {
            checks.push(Check::new(
                "clone",
                Level::Fail,
                not_a_work_tree(&dir, &shown),
            ));
            continue;
        }
        let mut detail = shown.clone();
        if git::worktree_common_dir(&dir).is_some() {
            match git::worktrees(&dir)
                .ok()
                .and_then(|trees| trees.into_iter().next())
            {
                Some(main) if main.bare => detail.push_str(&format!(
                    ", worktree of the bare repo {}",
                    real_display(&main.path)
                )),
                Some(main) => {
                    detail.push_str(&format!(", worktree of {}", real_display(&main.path)))
                }
                None => detail.push_str(", a worktree"),
            }
        }
        if !entry.env.is_empty() {
            let names: Vec<&str> = entry.env.keys().map(String::as_str).collect();
            detail.push_str(&format!("; env {}", names.join(", ")));
        }
        if !entry.adapter.is_empty() {
            let keys: Vec<&str> = entry.adapter.keys().map(String::as_str).collect();
            detail.push_str(&format!("; adapter {}", keys.join(", ")));
        }
        // Each name that another clone sets, and that neither this clone nor claude.env sets,
        // with the first clone that sets it.
        let mut lacks: std::collections::BTreeMap<&str, String> = Default::default();
        for (other_at, other) in config.clones.iter().enumerate() {
            for name in other.env.keys() {
                if other_at == at
                    || entry.env.contains_key(name)
                    || config.claude.env.contains_key(name)
                {
                    continue;
                }
                lacks.entry(name.as_str()).or_insert_with(|| {
                    crate::paths::expand_tilde(&other.path)
                        .map(|path| crate::paths::tilde_display(&path))
                        .unwrap_or_else(|_| other.path.clone())
                });
            }
        }
        if lacks.is_empty() {
            checks.push(Check::new("clone", Level::Ok, detail));
        } else {
            let names: Vec<String> = lacks
                .iter()
                .map(|(name, by)| format!("{name} (set by {by})"))
                .collect();
            let it = if names.len() == 1 { "it" } else { "them" };
            checks.push(Check::new(
                "clone",
                Level::Warn,
                format!(
                    "{detail}. Its env lacks {}, and claude.env does not set {it}, so a session in this clone runs without {it}. Set {it} in the env of this clone or in claude.env",
                    names.join(", ")
                ),
            ));
        }
    }
    checks
}

/// A path that git gives, for people: git gives a real path, so the path shows with `~` when
/// its real path is in the real path of the home folder, such as when the home is a link.
fn real_display(path: &std::path::Path) -> String {
    let plain = crate::paths::tilde_display(path);
    if plain.starts_with('~') {
        return plain;
    }
    let home = crate::paths::user_home().and_then(|home| Ok(home.canonicalize()?));
    match (path.canonicalize(), home) {
        (Ok(real), Ok(home)) if real == home => "~".to_string(),
        (Ok(real), Ok(home)) => match real.strip_prefix(&home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => plain,
        },
        _ => plain,
    }
}

/// Why a folder is not the top folder of a git work tree. A worktree whose git folder is gone,
/// such as after a move of the main checkout, names that folder.
fn not_a_work_tree(dir: &std::path::Path, shown: &str) -> String {
    let dot_git = dir.join(".git");
    if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).unwrap_or_default();
        if let Some(git_dir) = text.lines().find_map(|l| l.strip_prefix("gitdir:")) {
            let git_dir = dir.join(git_dir.trim());
            if !git_dir.is_dir() {
                return format!(
                    "{shown} is a git worktree, but its git folder {} is gone, so git does not work there. Run `git worktree repair` in the main checkout, or make the worktree again",
                    git_dir.display()
                );
            }
        }
    }
    format!("{shown} is not the top folder of a git work tree. Make a clone or a worktree there, or fix the path in clones")
}

/// The adapter of the key `project` loads, and its scripts are executable.
fn check_adapter(ctx: &Ctx) -> Check {
    let adapter = match Config::load(&ctx.paths)
        .and_then(|config| crate::adapter::load_with(&config, &ctx.paths))
    {
        Ok(adapter) => adapter,
        Err(e) => return Check::new("adapter", Level::Fail, format!("{e:#}")),
    };
    let summary = format!(
        "{} from {}: {} steps, {} verbs, {} jobs",
        adapter.name,
        adapter.dir.display(),
        adapter.steps.len(),
        adapter.verbs.len(),
        adapter.jobs.len()
    );
    if let Some(name) = &adapter.builtin {
        // The loader accepts only a known name, and this binary answers the calls.
        return Check::new(
            "adapter",
            Level::Ok,
            format!(
                "{summary}, with the built-in scripts {}{name}",
                crate::adapters::PREFIX
            ),
        );
    }
    let missing: Vec<String> = ["observe", "act", "job"]
        .iter()
        .map(|name| adapter.script_path(name))
        .filter(|path| find_program(&path.display().to_string()).is_none())
        .map(|path| path.display().to_string())
        .collect();
    if missing.is_empty() {
        Check::new("adapter", Level::Ok, summary)
    } else {
        Check::new(
            "adapter",
            Level::Warn,
            format!(
                "{summary}, but {} is missing or not executable",
                missing.join(", ")
            ),
        )
    }
}

fn check_home(ctx: &Ctx) -> Check {
    let paths = &ctx.paths;
    let home = paths.home().display();
    if !paths.home().is_dir() {
        return Check::new(
            "home",
            Level::Fail,
            format!("{home} does not exist. Run `vision init`"),
        );
    }
    let files = [
        ("config.toml", paths.config()),
        ("ledger.sqlite", paths.ledger()),
    ];
    let folders = [
        ("log/", paths.log_dir()),
        ("claude/", paths.claude_dir()),
        ("sandbox/", paths.sandbox_dir()),
        ("skills/", paths.skills_dir()),
        ("memory/", paths.memory_dir()),
        ("adapters/", paths.adapters_dir()),
        ("tickets/", paths.tickets_dir()),
    ];
    let missing: Vec<&str> = files
        .iter()
        .filter(|(_, path)| !path.is_file())
        .chain(folders.iter().filter(|(_, path)| !path.is_dir()))
        .map(|(name, _)| *name)
        .collect();
    if missing.is_empty() {
        Check::new("home", Level::Ok, format!("{home} has each part"))
    } else {
        Check::new(
            "home",
            Level::Fail,
            format!(
                "{home} lacks {}. Run `vision init` to make them",
                missing.join(", ")
            ),
        )
    }
}

fn check_config(ctx: &Ctx) -> Check {
    match Config::load(&ctx.paths) {
        Ok(_) => Check::new("config", Level::Ok, "config.toml is valid"),
        Err(e) => Check::new("config", Level::Fail, format!("{e:#}")),
    }
}

fn check_ledger(ctx: &Ctx) -> (Check, Option<Ledger>) {
    let ledger = match Ledger::open(&ctx.paths.ledger()) {
        Ok(ledger) => ledger,
        Err(e) => return (Check::new("ledger", Level::Fail, format!("{e:#}")), None),
    };
    let check = match ledger.schema_version() {
        Ok(version) if version == SCHEMA_VERSION => {
            let migrated = ledger
                .migrated_from()
                .map(|from| format!(", migrated from version {from} now"))
                .unwrap_or_default();
            Check::new(
                "ledger",
                Level::Ok,
                format!("schema version {version}{migrated}"),
            )
        }
        Ok(version) => Check::new(
            "ledger",
            Level::Fail,
            format!("schema version {version}, but this vision needs {SCHEMA_VERSION}"),
        ),
        Err(e) => Check::new("ledger", Level::Fail, format!("{e:#}")),
    };
    (check, Some(ledger))
}

fn check_heartbeat(ctx: &Ctx) -> Check {
    let last = match read_heartbeat(&ctx.paths) {
        Ok(last) => last,
        Err(e) => {
            return Check::new(
                "heartbeat",
                Level::Fail,
                format!("{e:#}. Run `vision tick`"),
            )
        }
    };
    let age = last.map(|at| time::seconds_between(at, time::now()));
    if let Some(age) = age.filter(|age| *age <= FRESH_SECONDS) {
        return Check::new(
            "heartbeat",
            Level::Ok,
            format!("the last tick was {} ago", time::short_age(age)),
        );
    }
    let what = match age {
        Some(age) => format!("the last tick was {} ago", time::short_age(age)),
        None => "no tick yet".to_string(),
    };
    if install::is_installed(&ctx.paths) {
        Check::new(
            "heartbeat",
            Level::Fail,
            format!(
                "{what}, but the timer is installed. Run `vision tick` to see the error, and read {}",
                install::error_log(&ctx.paths).display()
            ),
        )
    } else {
        Check::new(
            "heartbeat",
            Level::Warn,
            format!(
                "{what}, and the timer is not installed. Run `vision install` to tick each minute"
            ),
        )
    }
}

/// git runs. The detail also names the author of each commit of a session.
fn check_git(ctx: &Ctx) -> Check {
    match git::version() {
        Ok(version) => {
            let commits = ctx.config().ok().map(|config| {
                let (name, email) = crate::turn::identity(&config.user, &config.git);
                format!("; sessions commit as {name} <{email}>")
            });
            Check::new(
                "git",
                Level::Ok,
                format!("{version}{}", commits.unwrap_or_default()),
            )
        }
        Err(e) => Check::new("git", Level::Fail, format!("{e:#}")),
    }
}

fn check_claude(ctx: &Ctx) -> Check {
    let bin = match ctx.claude_bin() {
        Ok(bin) => bin,
        Err(e) => {
            return Check::new(
                "claude",
                Level::Fail,
                format!("could not read claude.bin: {e:#}"),
            )
        }
    };
    match find_program(&bin) {
        Some(path) => Check::new("claude", Level::Ok, path.display().to_string()),
        None => Check::new(
            "claude",
            Level::Fail,
            format!(
                "`{bin}` is not found. Install Claude Code, or set claude.bin in config.toml or VISION_CLAUDE_BIN"
            ),
        ),
    }
}

/// The Codex CLI: not used, or its path and its version. The test asks the binary only for its
/// version: it makes no model call. A missing binary is a warning, because each agent on Codex
/// has its fallback on Claude.
fn check_codex(ctx: &Ctx) -> Check {
    let config = match ctx.config() {
        Ok(config) => config,
        Err(e) => return Check::new("codex", Level::Fail, format!("{e:#}")),
    };
    // The agents of the steps of the adapter, or each agent of Vision when the adapter does not
    // load. An agent that the adapter defines counts too.
    let adapter = crate::adapter::load(ctx).ok();
    let defined = adapter
        .as_ref()
        .map(|a| a.agents.clone())
        .unwrap_or_default();
    let named: Option<Vec<String>> = adapter.as_ref().map(|a| {
        a.steps
            .iter()
            .filter_map(|s| match &s.kind {
                crate::adapter::StepKind::Turn(turn) => Some(turn.agents()),
                _ => None,
            })
            .flatten()
            .map(str::to_string)
            .collect()
    });
    let users: Vec<String> = crate::models::names_in(&defined)
        .into_iter()
        .filter(|name| named.as_ref().is_none_or(|n| n.iter().any(|a| a == name)))
        .filter(|name| {
            crate::models::choice_in(config, &defined, name)
                .is_ok_and(|c| c.runner == crate::config::Runner::Codex)
        })
        .collect();
    if users.is_empty() {
        return Check::new("codex", Level::Ok, "not used: no agent runs on Codex");
    }
    let bin = match ctx.codex_bin() {
        Ok(bin) => bin,
        Err(e) => return Check::new("codex", Level::Fail, format!("{e:#}")),
    };
    let Some(path) = find_program(&bin) else {
        return Check::new(
            "codex",
            Level::Warn,
            format!(
                "`{bin}` is not found, so {} run on their fallback with Claude. Install the Codex CLI, or set codex.bin in config.toml or VISION_CODEX_BIN",
                users.join(", ")
            ),
        );
    };
    // The same test of the sandbox as at the start of each turn on Codex, with no model call.
    use crate::turn::codex;
    let hidden = codex::hidden_paths(crate::paths::user_home().ok().as_deref(), ctx.paths.home());
    let test = ctx.paths.home().join(format!(
        ".doctor-{}-{}",
        codex::SANDBOX_TEST,
        std::process::id()
    ));
    let program = path.display().to_string();
    if let Some(problem) =
        codex::sandbox_problem(&program, &test, &codex::permission_args(&hidden, &[]))
    {
        return Check::new(
            "codex",
            Level::Warn,
            format!(
                "{problem}, so {} run on their fallback with Claude",
                users.join(", ")
            ),
        );
    }
    match program_version(&path) {
        Some(version) => Check::new(
            "codex",
            Level::Ok,
            format!(
                "{} ({version}) for {}. Its sandbox hides the home of Vision and the private folders",
                path.display(),
                users.join(", ")
            ),
        ),
        None => Check::new(
            "codex",
            Level::Warn,
            format!(
                "{} did not say its version in 10 seconds, so {} can fall back to Claude",
                path.display(),
                users.join(", ")
            ),
        ),
    }
}

/// The first line of `<program> --version`, or `None` after 10 seconds or a failure.
fn program_version(path: &std::path::Path) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let output = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim().to_string();
    (output.status.success() && !line.is_empty()).then_some(line)
}

fn check_memory(ctx: &Ctx) -> Check {
    let dir = ctx.paths.memory_dir();
    if !dir.is_dir() {
        return Check::new(
            "memory",
            Level::Fail,
            format!("{} does not exist. Run `vision init`", dir.display()),
        );
    }
    if git::is_repo_root(&dir) {
        Check::new(
            "memory",
            Level::Ok,
            format!("{} is a git repo", dir.display()),
        )
    } else {
        Check::new(
            "memory",
            Level::Fail,
            format!(
                "{} is not a git repo. Run `vision init` to make it one",
                dir.display()
            ),
        )
    }
}

fn record(ledger: &Ledger, checks: &[Check]) -> Result<()> {
    let at = time::now_rfc3339();
    for check in checks {
        let detail = match check.result {
            Level::Warn => format!("warning: {}", check.detail),
            _ => check.detail.clone(),
        };
        ledger.add_health(&HealthRow {
            at: at.clone(),
            test: check.test.to_string(),
            ok: check.result != Level::Fail,
            detail,
        })?;
    }
    Ok(())
}

fn render(checks: &[Check]) -> String {
    let width = checks.iter().map(|c| c.test.len()).max().unwrap_or(0);
    let mut out = String::new();
    for check in checks {
        out.push_str(&format!(
            "{:<4}  {:<width$}  {}\n",
            check.result.word(),
            check.test,
            check.detail
        ));
    }
    let count = |level: Level| checks.iter().filter(|c| c.result == level).count();
    out.push_str(&format!(
        "{} tests: {} ok, {} warning(s), {} failed\n",
        checks.len(),
        count(Level::Ok),
        count(Level::Warn),
        count(Level::Fail)
    ));
    out
}
