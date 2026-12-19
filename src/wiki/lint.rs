//! The tests of the wiki (section 17): the tests of each page, and the tests of the changes of
//! one run of the Librarian before Vision commits them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::executor::gates::token_form;
use crate::executor::Secrets;
use crate::paths::TicketKey;

/// The biggest page, in bytes.
pub const MAX_PAGE_BYTES: usize = 100 * 1024;
/// The biggest page that a run can make bigger, in bytes. A run can change a bigger page, but
/// the page grows at most by [`GROWTH_SLACK_BYTES`].
const MAX_GROWING_PAGE_BYTES: usize = 10 * 1024;
/// How much a page over [`MAX_GROWING_PAGE_BYTES`] can grow in one run, in bytes: room for a
/// link to a renamed page, but not for a new fact line.
const GROWTH_SLACK_BYTES: usize = 100;
/// The longest description that a run can make longer, in characters.
const MAX_DESCRIPTION_CHARS: usize = 300;
/// The part of all fact lines that one run can remove.
const MAX_REMOVED_PART: f64 = 0.10;
/// Below this many fact lines, the limit of [`MAX_REMOVED_PART`] does not apply yet.
const MIN_FACTS_FOR_LIMIT: usize = 20;

/// The root files that no agent edits: the person owns `_schema.md`, and Vision writes
/// `log.md`. A run must leave them as they are, so their size never refuses a run.
const FIXED_FILES: [&str; 2] = ["_schema.md", "log.md"];

/// A page that a run deleted, and the page that took its lines, as paths from the wiki root.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub from: String,
    pub to: String,
}

/// The problems of the pages of a wiki folder. An empty list means that the wiki passes.
pub fn lint(dir: &Path) -> Vec<String> {
    lint_sizes_except(dir, &[])
}

/// [`lint`] with no size test for the root files of `skip`.
fn lint_sizes_except(dir: &Path, skip: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    for name in ["_schema.md", "_index.md", "SKILL.md"] {
        if !dir.join(name).is_file() {
            problems.push(format!("{name} is missing"));
        }
    }
    for name in super::ROOT_FILES
        .iter()
        .filter(|name| !skip.contains(*name))
    {
        if let Ok(meta) = std::fs::metadata(dir.join(name)) {
            if meta.len() > MAX_PAGE_BYTES as u64 {
                problems.push(format!("{name} is over 100 KB"));
            }
        }
    }
    let index = std::fs::read_to_string(dir.join("_index.md")).unwrap_or_default();
    let listed = links(&index);
    let mut slugs = BTreeSet::new();
    for path in super::pages(dir) {
        let rel = super::rel(dir, &path);
        let slug = super::slug_of(&path);
        let Ok(text) = std::fs::read_to_string(&path) else {
            problems.push(format!("{rel} is not UTF-8 text"));
            continue;
        };
        problems.extend(page_problems(&rel, &slug, &text));
        if !listed.contains(&slug) {
            problems.push(format!("_index.md has no line for [[{slug}]] ({rel})"));
        }
        if !slugs.insert(slug.clone()) {
            problems.push(format!(
                "two pages have the slug {slug}: a link names a slug, so give one of them another name"
            ));
        }
    }
    for slug in &listed {
        if !slugs.contains(slug) {
            problems.push(format!(
                "_index.md names [[{slug}]], but no page has that slug"
            ));
        }
    }
    problems
}

/// The problems of one page: its front matter, its name, its description, its slug, and its
/// size.
fn page_problems(rel: &str, slug: &str, text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if text.len() > MAX_PAGE_BYTES {
        problems.push(format!("{rel} is over 100 KB: split it into linked pages"));
    }
    let slug_ok = if rel.starts_with("tickets/") {
        TicketKey::parse(slug).is_ok()
    } else {
        !slug.is_empty()
            && !slug.starts_with('-')
            && !slug.ends_with('-')
            && slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    if !slug_ok {
        problems.push(format!(
            "{rel}: the file name must be a slug of lowercase letters, digits, and hyphens (a ticket key under tickets/)"
        ));
    }
    let Some(front) = front_matter(text) else {
        problems.push(format!("{rel} has no front matter"));
        return problems;
    };
    let value = |key: &str| front_value(front, key);
    match value("name:") {
        Some(name) if name == slug => {}
        Some(name) => problems.push(format!(
            "{rel}: the name {name} differs from the file name {slug}"
        )),
        None => problems.push(format!("{rel}: the front matter has no name")),
    }
    if value("description:").is_none_or(|d| d.is_empty()) {
        problems.push(format!("{rel}: the front matter has no description"));
    }
    problems
}

/// The front matter of a page, between the first `---` line and the next one.
fn front_matter(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    Some(&rest[..end])
}

/// The value of the line of `front` that starts with `key`, such as `name:`, without quotes.
fn front_value(front: &str, key: &str) -> Option<String> {
    front
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .map(|v| v.trim().trim_matches('"').trim().to_string())
}

/// The count of the characters of the description of a page, or 0 when it has none.
fn description_chars(text: &str) -> usize {
    front_matter(text)
        .and_then(|front| front_value(front, "description:"))
        .map_or(0, |d| d.chars().count())
}

/// The problems of a page that a run changed or added: the page and its description must not
/// grow past their limits. `olds` holds the texts of the page before the run: its own text, and
/// the text of each page that the run merged into it.
fn growth_problems(rel: &str, text: &str, olds: &[&String]) -> Vec<String> {
    let mut problems = Vec::new();
    let old_bytes: usize = olds.iter().map(|t| t.len()).sum();
    if text.len() > MAX_GROWING_PAGE_BYTES && text.len() > old_bytes + GROWTH_SLACK_BYTES {
        problems.push(format!(
            "{rel} has {} bytes, and {old_bytes} before the run: a page over {MAX_GROWING_PAGE_BYTES} bytes can grow by at most {GROWTH_SLACK_BYTES} bytes in one run, so condense it",
            text.len()
        ));
    }
    let old_chars = olds.iter().map(|t| description_chars(t)).max().unwrap_or(0);
    let chars = description_chars(text);
    if chars > MAX_DESCRIPTION_CHARS && chars > old_chars {
        problems.push(format!(
            "{rel}: the description has {chars} characters: write at most {MAX_DESCRIPTION_CHARS}"
        ));
    }
    problems
}

/// The slugs that the `[[slug]]` links of a text name. `[[slug|label]]` names `slug`.
pub fn links(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find("]]") else {
            break;
        };
        let inner = &rest[..end];
        let slug = inner.split('|').next().unwrap_or("").trim();
        if !slug.is_empty() && !slug.contains('\n') {
            out.insert(slug.to_string());
        }
        rest = &rest[end + 2..];
    }
    out
}

/// The problems of the changes of one run: `base` holds the wiki before the run, `copy` the
/// wiki after it. The pages must pass [`lint`], but with no size test for [`FIXED_FILES`]: they
/// must not change, so the run cannot make them shorter. The copy holds only Markdown files and
/// no link, a page is gone only when `moved` names the page that took its lines, a run removes
/// at most a tenth of all fact lines, and no changed file holds a secret. A changed page over
/// [`MAX_GROWING_PAGE_BYTES`] must not grow by more than [`GROWTH_SLACK_BYTES`], and a
/// description over [`MAX_DESCRIPTION_CHARS`] must not grow.
pub fn check_run(base: &Path, copy: &Path, moved: &[Move], secrets: &Secrets) -> Vec<String> {
    let mut problems = lint_sizes_except(copy, &FIXED_FILES);
    for name in FIXED_FILES {
        let read = |dir: &Path| std::fs::read(dir.join(name)).ok();
        if read(base) != read(copy) {
            problems.push(format!("{name} changed, but no agent edits it"));
        }
    }
    problems.extend(foreign_files(copy, copy));
    let before = texts(base);
    let after = texts(copy);
    for rel in before.keys() {
        if after.contains_key(rel) {
            continue;
        }
        match moved.iter().find(|m| m.from == *rel) {
            Some(m) if after.contains_key(&m.to) => {}
            Some(m) => problems.push(format!(
                "{rel} moved to {}, but that page does not exist",
                m.to
            )),
            None => problems.push(format!(
                "{rel} is gone, but the result names no page that took its lines"
            )),
        }
    }
    let facts_before = fact_count(before.values());
    let facts_after = fact_count(after.values());
    if facts_before >= MIN_FACTS_FOR_LIMIT
        && (facts_after as f64) < (facts_before as f64) * (1.0 - MAX_REMOVED_PART)
    {
        problems.push(format!(
            "the run removes {} of {facts_before} fact lines, more than a tenth",
            facts_before - facts_after
        ));
    }
    for (rel, text) in &after {
        if before.get(rel) == Some(text) {
            continue;
        }
        for (n, line) in text.lines().enumerate() {
            if let Some(what) = token_form(line) {
                problems.push(format!("{rel}:{}: a line looks like {what}", n + 1));
            }
        }
        if secrets.mask(text) != *text {
            problems.push(format!("{rel} holds the value of a secret of [secrets]"));
        }
        if super::ROOT_FILES.contains(&rel.as_str()) {
            continue;
        }
        let merged = moved
            .iter()
            .filter(|m| m.to == *rel && !after.contains_key(&m.from))
            .filter_map(|m| before.get(&m.from));
        let olds: Vec<&String> = before.get(rel).into_iter().chain(merged).collect();
        problems.extend(growth_problems(rel, text, &olds));
    }
    problems
}

/// The text of each Markdown file of a wiki folder: each page and each root file.
fn texts(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let roots = super::ROOT_FILES.iter().map(|name| dir.join(name));
    for path in super::pages(dir).into_iter().chain(roots) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            out.insert(super::rel(dir, &path), text);
        }
    }
    out
}

/// The count of the fact lines: the lines that start with `- `.
fn fact_count<'a>(texts: impl Iterator<Item = &'a String>) -> usize {
    texts
        .flat_map(|t| t.lines())
        .filter(|line| line.trim_start().starts_with("- "))
        .count()
}

/// Each file of the copy that is not a Markdown file, and each link. Each hidden file and
/// folder at the root is left out, such as the `.vision` folder of the turn and the `.claude`
/// folder that Claude Code makes: the commit never copies them into the wiki.
fn foreign_files(root: &Path, dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if dir == root && name.starts_with('.') {
            continue;
        }
        let rel = super::rel(root, &path);
        match entry.file_type() {
            Ok(kind) if kind.is_symlink() => {
                out.push(format!("{rel} is a link: the wiki holds only files"))
            }
            Ok(kind) if kind.is_dir() => out.extend(foreign_files(root, &path)),
            Ok(_) if name.ends_with(".md") => {}
            _ => out.push(format!("{rel}: only Markdown pages belong in the wiki")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn wiki(root: &Path) {
        write(root, "_schema.md", "rules\n");
        write(root, "SKILL.md", "how\n");
        write(root, "log.md", "# Log\n");
        write(
            root,
            "_index.md",
            "## Where to start\n- [[precheck]] and [[PR-1|the ticket]]\n",
        );
        write(
            root,
            "tools/precheck.md",
            "---\nname: precheck\ndescription: the precheck. Read it when it fails.\n---\n- a fact [source: T1 | as-of: 2026-12-01]\n",
        );
        write(
            root,
            "tickets/PR-1.md",
            "---\nname: PR-1\ndescription: the ticket PR-1.\n---\n- did a thing\n",
        );
    }

    #[test]
    fn a_good_wiki_passes_and_a_broken_page_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        wiki(root);
        assert_eq!(lint(root), Vec::<String>::new());
        write(root, "errors/Bad_Name.md", "---\nname: other\n---\n- x\n");
        let problems = lint(root).join("\n");
        assert!(
            problems.contains("errors/Bad_Name.md: the file name must be a slug"),
            "{problems}"
        );
        assert!(
            problems.contains("the name other differs from the file name Bad_Name"),
            "{problems}"
        );
        assert!(problems.contains("has no description"), "{problems}");
        assert!(
            problems.contains("_index.md has no line for [[Bad_Name]]"),
            "{problems}"
        );
    }

    #[test]
    fn a_run_cannot_lose_a_page_change_the_schema_or_write_a_token() {
        let base = tempfile::tempdir().unwrap();
        let copy = tempfile::tempdir().unwrap();
        wiki(base.path());
        wiki(copy.path());
        let secrets = Secrets::default();
        assert_eq!(
            check_run(base.path(), copy.path(), &[], &secrets),
            Vec::<String>::new()
        );
        std::fs::remove_file(copy.path().join("tickets/PR-1.md")).unwrap();
        write(copy.path(), "_index.md", "- [[precheck]]\n");
        write(copy.path(), "_schema.md", "other rules\n");
        write(
            copy.path(),
            "tools/precheck.md",
            "---\nname: precheck\ndescription: d\n---\n- token ghp_0123456789abcdefghijklmnopqrstuvwxyz\n",
        );
        write(copy.path(), "tools/run.sh", "echo\n");
        let problems = check_run(base.path(), copy.path(), &[], &secrets).join("\n");
        assert!(problems.contains("tickets/PR-1.md is gone"), "{problems}");
        assert!(problems.contains("_schema.md changed"), "{problems}");
        assert!(
            problems.contains("looks like a personal access token"),
            "{problems}"
        );
        assert!(
            problems.contains("tools/run.sh: only Markdown pages"),
            "{problems}"
        );
        let moved = [Move {
            from: "tickets/PR-1.md".into(),
            to: "tools/precheck.md".into(),
        }];
        let problems = check_run(base.path(), copy.path(), &moved, &secrets).join("\n");
        assert!(!problems.contains("tickets/PR-1.md is gone"), "{problems}");
    }

    #[test]
    fn the_size_of_a_file_that_no_agent_edits_refuses_no_run() {
        let base = tempfile::tempdir().unwrap();
        let copy = tempfile::tempdir().unwrap();
        wiki(base.path());
        wiki(copy.path());
        let long = "a line of the log\n".repeat(MAX_PAGE_BYTES / 18 + 1);
        for root in [base.path(), copy.path()] {
            write(root, "log.md", &long);
            write(root, "_schema.md", &long);
        }
        let problems = lint(copy.path()).join("\n");
        assert!(problems.contains("log.md is over 100 KB"), "{problems}");
        assert!(problems.contains("_schema.md is over 100 KB"), "{problems}");
        let secrets = Secrets::default();
        assert_eq!(
            check_run(base.path(), copy.path(), &[], &secrets),
            Vec::<String>::new()
        );
        // The size of a root file that the Librarian edits still counts.
        let index = std::fs::read_to_string(copy.path().join("_index.md")).unwrap();
        write(copy.path(), "_index.md", &format!("{index}{long}"));
        assert_eq!(
            check_run(base.path(), copy.path(), &[], &secrets),
            ["_index.md is over 100 KB"]
        );
    }

    #[test]
    fn a_run_cannot_remove_more_than_a_tenth_of_the_facts() {
        let base = tempfile::tempdir().unwrap();
        let copy = tempfile::tempdir().unwrap();
        wiki(base.path());
        wiki(copy.path());
        let many: String = (0..30).map(|n| format!("- fact {n}\n")).collect();
        let few: String = (0..20).map(|n| format!("- fact {n}\n")).collect();
        let page = |facts: &str| format!("---\nname: precheck\ndescription: d\n---\n{facts}");
        write(base.path(), "tools/precheck.md", &page(&many));
        write(copy.path(), "tools/precheck.md", &page(&few));
        let problems = check_run(base.path(), copy.path(), &[], &Secrets::default()).join("\n");
        assert!(problems.contains("more than a tenth"), "{problems}");
    }

    #[test]
    fn a_page_over_10_kb_and_a_long_description_must_not_grow() {
        let base = tempfile::tempdir().unwrap();
        let copy = tempfile::tempdir().unwrap();
        wiki(base.path());
        let facts = |count: usize| -> String {
            (0..count)
                .map(|n| format!("- fact {n:03} of a long page that a run keeps short\n"))
                .collect()
        };
        let page = |slug: &str, description: &str, facts: &str| {
            format!("---\nname: {slug}\ndescription: {description}\n---\n{facts}")
        };
        let long = "d".repeat(400);
        write(
            base.path(),
            "tools/big.md",
            &page("big", &long, &facts(250)),
        );
        let big_before = std::fs::read_to_string(base.path().join("tools/big.md")).unwrap();
        assert!(
            big_before.len() > MAX_GROWING_PAGE_BYTES,
            "{}",
            big_before.len()
        );
        let check = |edit: &dyn Fn(&Path), moved: &[Move]| -> String {
            let _ = std::fs::remove_dir_all(copy.path());
            wiki(copy.path());
            write(copy.path(), "tools/big.md", &big_before);
            edit(copy.path());
            check_run(base.path(), copy.path(), moved, &Secrets::default()).join("\n")
        };

        let grown = check(
            &|dir| write(dir, "tools/big.md", &page("big", &long, &facts(253))),
            &[],
        );
        assert!(grown.contains("tools/big.md has 1"), "{grown}");
        assert!(
            grown.contains("can grow by at most 100 bytes in one run"),
            "{grown}"
        );
        let one_line = check(
            &|dir| write(dir, "tools/big.md", &page("big", &long, &facts(251))),
            &[],
        );
        assert!(!one_line.contains("can grow by at most"), "{one_line}");
        let same_size = check(
            &|dir| {
                let text = big_before.replace("fact 007", "fact 700");
                write(dir, "tools/big.md", &text);
            },
            &[],
        );
        assert!(!same_size.contains("can grow by at most"), "{same_size}");
        let new_page = check(
            &|dir| write(dir, "tools/new.md", &page("new", "n", &facts(250))),
            &[],
        );
        assert!(new_page.contains("tools/new.md has 1"), "{new_page}");
        let rename = |dir: &Path| {
            std::fs::remove_file(dir.join("tools/big.md")).unwrap();
            let text = big_before.replace("name: big", "name: big-page-of-facts");
            write(dir, "tools/big-page-of-facts.md", &text);
        };
        let moved = [Move {
            from: "tools/big.md".into(),
            to: "tools/big-page-of-facts.md".into(),
        }];
        let renamed = check(&rename, &moved);
        assert!(!renamed.contains("can grow by at most"), "{renamed}");
        assert!(!renamed.contains("the description has"), "{renamed}");
        let unnamed_move = check(&rename, &[]);
        assert!(
            unnamed_move.contains("can grow by at most"),
            "{unnamed_move}"
        );
        assert!(
            unnamed_move.contains("the description has 400"),
            "{unnamed_move}"
        );

        let longer = check(
            &|dir| {
                write(
                    dir,
                    "tools/big.md",
                    &page("big", &"d".repeat(401), &facts(250)),
                )
            },
            &[],
        );
        assert!(
            longer.contains("tools/big.md: the description has 401 characters: write at most 300"),
            "{longer}"
        );
        let shorter = check(
            &|dir| {
                write(
                    dir,
                    "tools/big.md",
                    &page("big", &"d".repeat(350), &facts(240)),
                )
            },
            &[],
        );
        assert!(!shorter.contains("the description has"), "{shorter}");
        let short_page = check(
            &|dir| {
                let text = page("precheck", &"p".repeat(301), "- a fact\n");
                write(dir, "tools/precheck.md", &text);
            },
            &[],
        );
        assert!(
            short_page.contains("tools/precheck.md: the description has 301 characters"),
            "{short_page}"
        );
        let index = check(
            &|dir| {
                let filler = "- a line of the catalog with no link in it\n".repeat(300);
                write(
                    dir,
                    "_index.md",
                    &format!("- [[precheck]] and [[PR-1]]\n{filler}"),
                );
            },
            &[],
        );
        assert!(!index.contains("can grow by at most"), "{index}");
        let fits = check(
            &|dir| {
                let text = page("precheck", &"p".repeat(300), "- a fact\n");
                write(dir, "tools/precheck.md", &text);
            },
            &[],
        );
        assert!(!fits.contains("the description has"), "{fits}");
    }

    #[test]
    fn links_name_their_slugs() {
        assert_eq!(
            links("see [[a]], [[b|B]] and [[ c ]] but not [[\n]] [[x"),
            ["a", "b", "c"].iter().map(|s| s.to_string()).collect()
        );
    }
}
