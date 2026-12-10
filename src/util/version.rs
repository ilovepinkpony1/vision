//! The version text of `vision --version`: the version of the package, and for a release build
//! the commit of its source, with `dirty` when that source had a change that no commit holds.
//!
//! `build.rs` includes this file with `#[path]`, so it uses only the standard library. The
//! library includes it only for its tests.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The folders and the files of the package whose text goes into the binary.
const SOURCES: [&str; 6] = [
    "src",
    "agents",
    "adapters",
    "build.rs",
    "Cargo.toml",
    "Cargo.lock",
];

/// The source of a build in a git repo.
#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    /// The short id of the commit.
    pub commit: String,
    /// True when a file of the binary has a change that no commit holds.
    pub dirty: bool,
    /// The paths whose change makes this answer old: the folders and the files of the binary,
    /// and the files of git that change when the commit changes.
    pub watch: Vec<PathBuf>,
}

/// The version text, such as `0.1.0`, `0.1.0 (04868cd)`, or `0.1.0 (04868cd, dirty)`.
pub fn text(package: &str, source: Option<&Source>) -> String {
    match source {
        Some(source) if source.dirty => format!("{package} ({}, dirty)", source.commit),
        Some(source) => format!("{package} ({})", source.commit),
        None => package.to_string(),
    }
}

/// The source of the package in `dir`. `None` when git does not run, when the repo has no
/// commit, or when `dir` is not the top folder of a git repo: a package in a folder of the repo
/// of a different project has no commit of its own.
pub fn source(dir: &Path) -> Option<Source> {
    let git = |args: &[&str]| -> Option<String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .ok()?;
        output.status.success().then(|| {
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_string()
        })
    };
    let top = git(&["rev-parse", "--show-toplevel"])?;
    if Path::new(&top).canonicalize().ok()? != dir.canonicalize().ok()? {
        return None;
    }
    let commit = git(&["rev-parse", "--short", "HEAD"])?;
    let mut status = vec!["status", "--porcelain", "--"];
    status.extend(SOURCES);
    let dirty = !git(&status)?.is_empty();
    // A commit, a checkout, and a reset each write HEAD, its log, or the ref of its branch.
    let mut names = vec!["HEAD".to_string(), "logs/HEAD".to_string()];
    names.extend(git(&["symbolic-ref", "-q", "HEAD"]));
    let mut watch: Vec<PathBuf> = SOURCES.iter().map(PathBuf::from).collect();
    for name in names {
        watch.push(dir.join(git(&["rev-parse", "--git-path", &name])?));
    }
    // A path that does not exist would make each build run the build script again.
    watch.retain(|path| dir.join(path).exists());
    Some(Source {
        commit,
        dirty,
        watch,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::util::git::{self, Author};

    #[test]
    fn the_text_names_the_commit_and_a_dirty_source() {
        assert_eq!(text("0.1.0", None), "0.1.0");
        let mut source = Source {
            commit: "04868cd".into(),
            dirty: false,
            watch: Vec::new(),
        };
        assert_eq!(text("0.1.0", Some(&source)), "0.1.0 (04868cd)");
        source.dirty = true;
        assert_eq!(text("0.1.0", Some(&source)), "0.1.0 (04868cd, dirty)");
    }

    #[test]
    fn the_source_is_the_commit_of_the_package_and_only_a_file_of_the_binary_makes_it_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        // No repo, and a repo with no commit: no source.
        assert_eq!(source(repo), None);
        git::init(repo).unwrap();
        assert_eq!(source(repo), None);
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(repo.join("docs")).unwrap();
        fs::write(repo.join("src/lib.rs"), "one").unwrap();
        fs::write(repo.join("docs/notes.md"), "one").unwrap();
        let author = Author {
            name: "t",
            email: "t@localhost",
        };
        git::commit_all(repo, "one", author).unwrap();
        let commit = git::run(repo, &["rev-parse", "--short", "HEAD"]).unwrap();
        let clean = source(repo).unwrap();
        assert_eq!((clean.commit.as_str(), clean.dirty), (commit.trim(), false));
        // The answer is old when a source of the binary changes or when the commit changes. A
        // source that does not exist, such as Cargo.toml here, is not in the list.
        assert_eq!(clean.watch[0], PathBuf::from("src"));
        assert!(
            clean.watch[1..].iter().any(|p| p.ends_with(".git/HEAD")),
            "{:?}",
            clean.watch
        );
        assert!(
            clean.watch.iter().all(|p| repo.join(p).exists()),
            "{:?}",
            clean.watch
        );
        // A file that does not go into the binary does not make the source dirty.
        fs::write(repo.join("docs/notes.md"), "two").unwrap();
        assert!(!source(repo).unwrap().dirty);
        // A changed file of the binary does, and a new file does too.
        fs::write(repo.join("src/lib.rs"), "two").unwrap();
        assert!(source(repo).unwrap().dirty);
        git::run(repo, &["checkout", "-q", "--", "src/lib.rs"]).unwrap();
        assert!(!source(repo).unwrap().dirty);
        fs::write(repo.join("src/new.rs"), "new").unwrap();
        assert!(source(repo).unwrap().dirty);
        // A package in a folder of the repo of a different project has no commit of its own.
        assert_eq!(source(&repo.join("src")), None);
    }
}
