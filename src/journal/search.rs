//! The search of the journal (section 16) for the person, and the document `related.md` of a
//! work turn. The search reads the entry files: an entry is a hit when it holds a word of the
//! query, the entries with more words come first, and the newest first among equals.
//!
//! [`related_text`] gives `related.md`: the best pages of the wiki (section 17) for the title of
//! the ticket, the paths of its plan or its diff, and the error text of its inputs.

use std::path::PathBuf;

use serde::Serialize;

use super::entry::{self, EntryFile};
use super::entry_files;
use super::errors::cut;
use crate::paths::Paths;

/// Words that a query of the local search skips.
const STOP_WORDS: [&str; 24] = [
    "the", "and", "for", "with", "that", "this", "from", "into", "are", "was", "not", "but", "has",
    "have", "its", "can", "all", "one", "out", "use", "add", "fix", "new", "when",
];
/// The most error lines of the inputs that a turn searches with.
const MAX_ERROR_QUERIES: usize = 3;
/// The most paths in the query of a turn.
const MAX_PATHS: usize = 12;
/// The words that make a line of an input an error line.
const ERROR_WORDS: [&str; 8] = [
    "error",
    "fail",
    "panic",
    "exception",
    "traceback",
    "fatal",
    "undefined",
    "not found",
];

/// One entry that a search found.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hit {
    pub id: String,
    pub ticket: String,
    pub step: String,
    pub path: PathBuf,
    /// The first line of the summary of the entry.
    pub summary: String,
    #[serde(skip)]
    pub text: String,
}

fn hit_of(file: EntryFile) -> Hit {
    let summary = entry::section(&file.text, "Summary")
        .and_then(|s| s.lines().next())
        .map(|s| cut(s.trim(), 160))
        .unwrap_or_default();
    Hit {
        id: file.id,
        ticket: file.ticket,
        step: file.step,
        path: file.path,
        summary,
        text: file.text,
    }
}

/// The words of the queries for the local search: lowercase, at least 3 characters, no stop
/// word, each one once. A path or a hash stays one word.
pub fn words(queries: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for query in queries {
        for raw in query.split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    ',' | ';'
                        | '"'
                        | '\''
                        | '`'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | '<'
                        | '>'
                        | '|'
                        | '='
                )
        }) {
            let word = raw
                .trim_matches(|c: char| matches!(c, '.' | ':' | '!' | '?' | '*' | '#'))
                .to_lowercase();
            if word.chars().count() < 3 || STOP_WORDS.contains(&word.as_str()) {
                continue;
            }
            if !out.contains(&word) {
                out.push(word);
            }
        }
    }
    out
}

/// Searches the entry files of the journal with the words of the queries.
pub fn search(paths: &Paths, queries: &[String], limit: usize) -> Vec<Hit> {
    let words = words(queries);
    if words.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut scored: Vec<(usize, Hit)> = Vec::new();
    for path in entry_files(&paths.journal_dir()) {
        let Some(file) = entry::read_entry(&path) else {
            continue;
        };
        let lower = file.text.to_lowercase();
        let score = words.iter().filter(|w| lower.contains(w.as_str())).count();
        if score > 0 {
            scored.push((score, hit_of(file)));
        }
    }
    // A stable sort keeps the newest first among equal scores.
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    scored.into_iter().take(limit).map(|(_, hit)| hit).collect()
}

/// What a work turn searches with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelatedInput {
    /// The key of the ticket of the turn. Its own page of the wiki can be related, and the page
    /// of another ticket only when a query names that ticket.
    pub ticket: Option<String>,
    pub title: Option<String>,
    /// The paths of the approved plan or of the diff.
    pub paths: Vec<String>,
    /// The error lines of the inputs of the turn, such as a CI log or a QA report.
    pub errors: Vec<String>,
}

impl RelatedInput {
    /// The queries: the title, the paths in one query, and each error line.
    pub fn queries(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(title) = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            out.push(title.to_string());
        }
        if !self.paths.is_empty() {
            out.push(self.paths.join(" "));
        }
        out.extend(self.errors.iter().cloned());
        out
    }
}

/// The text of `related.md`: the best pages of the wiki for the turn, or `None` when no page
/// fits or `limit` is 0.
pub fn related_text(paths: &Paths, input: &RelatedInput, limit: usize) -> Option<String> {
    let queries = input.queries();
    if limit == 0 || queries.is_empty() {
        return None;
    }
    let own = input.ticket.as_deref().map(str::to_lowercase);
    let named = words(&queries);
    let keep = |page: &str| {
        let Some(key) = page
            .strip_prefix("tickets/")
            .and_then(|rest| rest.strip_suffix(".md"))
        else {
            return true;
        };
        let key = key.to_lowercase();
        own.as_deref() == Some(key.as_str()) || named.iter().any(|word| names_key(word, &key))
    };
    let hits = crate::wiki::search::search_pages(&paths.wiki_dir(), &queries, limit, keep);
    (!hits.is_empty()).then(|| crate::wiki::search::render_related(&hits))
}

/// True when a word of a query names a ticket key, such as `pr-12` in `pr-12:` or in
/// `tickets/pr-12.md`, but not in `pr-123`. Both are lowercase.
fn names_key(word: &str, key: &str) -> bool {
    word.match_indices(key).any(|(at, _)| {
        let before = word[..at].chars().next_back();
        let after = word[at + key.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// The error lines of an input document: the lines that name an error, at most
/// [`MAX_ERROR_QUERIES`], each one cut.
pub fn error_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| {
            let lower = line.to_lowercase();
            line.chars().any(char::is_alphanumeric) && ERROR_WORDS.iter().any(|w| lower.contains(w))
        })
        .filter(|line| crate::executor::gates::token_form(line).is_none())
        .take(MAX_ERROR_QUERIES)
        .map(|line| cut(line, 200))
        .collect()
}

/// The paths that a plan names: each word with a `/` or a file extension, such as
/// `src/report.rs` or `calc.py`.
pub fn plan_paths(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '`' | '(' | ')' | '"' | '\'' | ',' | ';' | '[' | ']')
    }) {
        let word = raw.trim_matches(|c: char| matches!(c, '.' | ':' | '*'));
        let has_extension = word.rsplit_once('.').is_some_and(|(stem, ext)| {
            stem.trim_start_matches('.').len() >= 2
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic())
        });
        let pathlike = (word.contains('/') || has_extension)
            && !word.contains("://")
            && word.len() <= 200
            && word
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'));
        if pathlike
            && word.chars().any(|c| c.is_ascii_alphabetic())
            && !out.iter().any(|p| p == word)
        {
            out.push(word.to_string());
        }
        if out.len() >= MAX_PATHS {
            break;
        }
    }
    out
}

/// The paths of a diff, at most [`MAX_PATHS`].
pub fn diff_paths(names: &str) -> Vec<String> {
    names
        .lines()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .take(MAX_PATHS)
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_a_query_skip_short_and_common_words() {
        assert_eq!(
            words(&[
                "Fix the export of src/report.rs, abc1234!".into(),
                "the report".into()
            ]),
            ["export", "src/report.rs", "abc1234", "report"]
        );
    }

    #[test]
    fn a_plan_names_its_paths() {
        let plan = "# Plan\n\nChange `src/report.rs` and app/models/order.rb (see https://x.example/a.b).\nTest in test_report.py. Version 1.2 and e.g. stay.";
        assert_eq!(
            plan_paths(plan),
            ["src/report.rs", "app/models/order.rb", "test_report.py"]
        );
    }

    #[test]
    fn related_md_gets_another_ticket_page_only_when_a_query_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let page = |path: &str, name: &str| {
            let file = paths.wiki_dir().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(
                file,
                format!("---\nname: {name}\ndescription: d\n---\n- The export of the report fails with a timeout.\n"),
            )
            .unwrap();
        };
        page("tickets/PR-1.md", "PR-1");
        page("tickets/PR-2.md", "PR-2");
        page("tickets/PR-23.md", "PR-23");
        page("errors/export-timeout.md", "export-timeout");
        let related = |title: &str| {
            let input = RelatedInput {
                ticket: Some("PR-1".into()),
                title: Some(title.into()),
                ..RelatedInput::default()
            };
            related_text(&paths, &input, 10).unwrap_or_default()
        };
        let text = related("The export of the report");
        assert!(text.contains("## tickets/PR-1.md"), "{text}");
        assert!(text.contains("## errors/export-timeout.md"), "{text}");
        assert!(!text.contains("## tickets/PR-2.md"), "{text}");
        let text = related("The export of the report again, as in PR-2.");
        assert!(text.contains("## tickets/PR-2.md"), "{text}");
        assert!(!text.contains("## tickets/PR-23.md"), "{text}");
        assert!(names_key("tickets/pr-2.md", "pr-2"));
        assert!(!names_key("pr-23", "pr-2"));
        assert!(!names_key("xpr-2", "pr-2"));
    }

    #[test]
    fn the_error_lines_of_an_input_come_first() {
        let log = "Run tests\nok 1\nFAIL: test_subtract (test_calc.SubtractTest)\nAssertionError: 3 != 2\nError: one\nerror: two\n";
        assert_eq!(
            error_lines(log),
            [
                "FAIL: test_subtract (test_calc.SubtractTest)",
                "AssertionError: 3 != 2",
                "Error: one"
            ]
        );
    }
}
