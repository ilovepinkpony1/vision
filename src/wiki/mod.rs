//! The wiki of the agents (section 17): a git repo of Markdown pages at `$VISION_HOME/wiki`.
//!
//! The Librarian is its only writer. It files what the journal entries (section 16) and the
//! notes of `inbox/` learned and decided into topic pages, one run at a time. Each work turn and
//! the Judge read the wiki. The memory of the person (section 9) stays apart, and a decision of
//! the person always wins over a decision of an agent.
//!
//! - [`ensure`] makes the repo with its first files when it is missing.
//! - [`tick`] applies a run of the Librarian whose turn ended, and starts a run when entries or
//!   notes wait.
//! - [`search`] finds pages for `related.md` and for `vision wiki search`.
//! - [`lint`] tests the pages, and the changes of a run before Vision commits them.

mod commands;
pub mod librarian;
pub mod lint;
pub mod search;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::cli::WikiCommand;
use crate::ctx::Ctx;
use crate::paths::Paths;
use crate::tick::Pass;
use crate::util::fs::{atomic_write, ensure_dir};
use crate::util::git::{self, Author};

/// The text of `_schema.md` in a new wiki. After the first commit, the person owns the file.
pub const SCHEMA_TEXT: &str = include_str!("../../agents/wiki-schema.md");

/// The files at the root of the wiki that are not pages.
pub const ROOT_FILES: [&str; 4] = ["_schema.md", "_index.md", "SKILL.md", "log.md"];

/// The author of the first commit of the wiki.
const VISION_AUTHOR: Author<'static> = Author {
    name: "vision",
    email: "vision@localhost",
};

const INDEX_TEXT: &str = "---
name: _index
description: The catalog of the wiki. Read its first 60 lines before you open a page.
---
# Index

## Where to start

No page yet. The Librarian makes the pages from the journal.
";

const SKILL_TEXT: &str = "---
name: wiki-of-the-agents
description: How to read the wiki of the agents of Vision for this project. Read it before you search the wiki.
---
# How to use this wiki

1. Read the first 60 lines of `_index.md`. Its part \"Where to start\" names the pages to open first.
2. Open a page by its first 60 lines. A long page opens with \"Current picture\".
3. Search the wiki with Grep for an error text, a path, or a ticket key. Read only the lines that you need.
4. Each fact ends with its source and its date. A line with CONFLICT names two sources that disagree. A line that starts with \"was\" is history.
5. The wiki can lag behind the code. Test a fact that matters before you rely on it.
";

const LOG_TEXT: &str =
    "# Log of the Librarian\n\nOne line for each run, newest last. Vision writes this file.\n";

/// Makes the wiki repo with `_schema.md`, `_index.md`, `SKILL.md`, and `log.md` in one first
/// commit, when it is missing. Gives true when it made the repo.
pub fn ensure(paths: &Paths) -> Result<bool> {
    let dir = paths.wiki_dir();
    if dir.join(".git").exists() {
        return Ok(false);
    }
    ensure_dir(&dir)?;
    for (name, text) in [
        ("_schema.md", SCHEMA_TEXT),
        ("_index.md", INDEX_TEXT),
        ("SKILL.md", SKILL_TEXT),
        ("log.md", LOG_TEXT),
    ] {
        let path = dir.join(name);
        if !path.exists() {
            atomic_write(&path, text.as_bytes())?;
        }
    }
    git::init(&dir)?;
    git::commit_all(&dir, "Start the wiki", VISION_AUTHOR)?;
    Ok(true)
}

/// The folder of the wiki that a work turn reads, made when it is missing, as its real path:
/// the sandbox compares real paths.
pub fn turn_dir(paths: &Paths) -> Result<PathBuf> {
    ensure(paths)?;
    let dir = paths.wiki_dir();
    std::fs::canonicalize(&dir).with_context(|| format!("could not read {}", dir.display()))
}

/// Each page of a wiki folder: each Markdown file under it, but not the files of
/// [`ROOT_FILES`], the `.git` folder, or the `.vision` folder of a turn. Sorted by path.
pub fn pages(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_pages(dir, dir, &mut out);
    out.sort();
    out
}

fn collect_pages(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if name.starts_with('.') || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect_pages(root, &path, out);
        } else if name.ends_with(".md") && !(dir == root && ROOT_FILES.contains(&name.as_str())) {
            out.push(path);
        }
    }
}

/// The path of a file relative to the wiki folder, with `/`, such as `tools/precheck.md`.
pub fn rel(dir: &Path, path: &Path) -> String {
    path.strip_prefix(dir)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The slug of a page: its file name without `.md`, the target of a `[[slug]]` link.
pub fn slug_of(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The held lock of the wiki repo. The system releases it when the process ends.
#[derive(Debug)]
pub struct WikiLock {
    _file: std::fs::File,
}

/// Takes the lock of the wiki repo, which Vision holds while it commits or merges there, and
/// waits up to 30 seconds for it.
pub fn lock(wiki: &Path) -> Result<WikiLock> {
    let path = wiki.join(".git").join("vision.lock");
    let file =
        crate::util::fs::lock_exclusive(&path, std::time::Duration::from_secs(30), "the wiki")?;
    Ok(WikiLock { _file: file })
}

/// The tick hook. It never fails the tick: each problem goes to the log, and a later tick
/// tries again.
pub fn tick(pass: &mut Pass) {
    if let Err(e) = librarian::tick(pass) {
        pass.ctx.log(&format!("librarian: {e:#}"));
    }
}

/// `vision wiki ...`.
pub fn run(ctx: &Ctx, command: WikiCommand) -> Result<()> {
    commands::run(ctx, command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_leave_out_the_root_files_and_hidden_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for path in [
            "_index.md",
            "SKILL.md",
            "tools/precheck.md",
            "errors/enoent.md",
            "tickets/PR-1.md",
            ".vision/turns/x/entries/a.md",
            "areas/_index.md",
            "areas/notes.txt",
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "x").unwrap();
        }
        let found: Vec<String> = pages(root).iter().map(|p| rel(root, p)).collect();
        assert_eq!(
            found,
            [
                "areas/_index.md",
                "errors/enoent.md",
                "tickets/PR-1.md",
                "tools/precheck.md"
            ]
        );
        assert_eq!(slug_of(&root.join("tickets/PR-1.md")), "PR-1");
    }
}
