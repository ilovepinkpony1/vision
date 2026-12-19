//! The adapter (section 11): the step list and the scripts that know one project.
//!
//! The library API that the pipeline and the executor build on:
//!
//! - [`load`] and [`load_with`] find the adapter of the configuration key `project` (see
//!   [`locate`] for the order of the places) and give the parsed and tested [`Adapter`].
//! - [`Adapter`] holds the steps in the order of the file (the first one is the entry), the
//!   branch pattern, the base ref, the verbs, the jobs, the envs, and the folder whose `bin/`
//!   answers the calls of the executor.
//! - [`Step`] and [`StepKind`] give each step with its typed keys, and [`Entry`] one item of
//!   `after`, `before`, or `start`, with its arguments.
//!
//! Only the executor starts the scripts of an adapter: see [`crate::executor`].

mod find;
mod model;
pub mod when;

use std::path::Path;

use anyhow::Result;
use serde_json::{Map, Value};

use crate::config::Config;
use crate::ctx::Ctx;
use crate::paths::Paths;

pub use find::{locate, Located, Origin};
pub use model::{
    cap_names, disk_answers, requested_job, Adapter, AdapterAgent, AskStep, CheckStep, Entry,
    EntryKind, Expect, Gate, GateRule, HumanStep, Job, JobEnv, JobStep, Kinds, LocalTime, Member,
    ResumeRule, Severity, Step, StepKind, TurnStep, Verb, WaitStep, Width, BASE_MERGE,
    BASE_MERGE_JOB, CHANGED, COMMITS, CR_NET_MAX, DEFAULT_AGENT_EFFORT, DEFAULT_BASE,
    DEFAULT_BRANCH, DEFAULT_EVERY, DEFAULT_ROUNDS, DEFAULT_WIDTH_DOC, DEFAULT_WIDTH_FILES,
    FINDINGS, HEAD_STATE, HEAD_STATES, JOB_REQUEST, MAX_ROUNDS, MINOR, NARROW, NONE, QA_BLOCK,
    SAME, WIDE,
};

/// The name of the step list in an adapter folder.
pub const FILE: &str = "adapter.toml";

/// The adapter of the configuration of `ctx`.
pub fn load(ctx: &Ctx) -> Result<Adapter> {
    if let Some(adapter) = ctx.kept_adapter() {
        return Ok(adapter);
    }
    let adapter = load_with(ctx.config()?, &ctx.paths)?;
    ctx.keep_adapter(&adapter);
    Ok(adapter)
}

/// Finds the adapter of `config.project`, parses its `adapter.toml`, and tests it. A turn step
/// names an agent of Vision or an agent of `[agents]` of the file, and each agent of `[agents]`
/// has its role file.
pub fn load_with(config: &Config, paths: &Paths) -> Result<Adapter> {
    let located = locate(config, paths)?;
    let mut adapter = Adapter::read(&located.dir)?;
    adapter.origin = Some(located.origin);
    adapter.check_agents()?;
    Ok(adapter)
}

/// True for a name that a document of the ticket folder can have, such as `plan.md` or
/// `ci-log.txt`: letters, digits, `.`, `-`, and `_`, starting with a letter or a digit, with no
/// folder part, and up to 100 characters.
pub fn valid_document_name(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && name != "turns"
}

/// The extensions of the kinds of image that a document can hold.
pub const IMAGE_EXTENSIONS: [&str; 4] = ["png", "jpg", "gif", "webp"];

/// The extension of an image from its first bytes: one of [`IMAGE_EXTENSIONS`]. `None` for
/// other bytes. The name of an image document ends with this extension.
pub fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("webp")
    } else {
        None
    }
}

/// One reference to a document of the ticket folder in a text argument: `{doc:NAME}`, or
/// `{doc?:NAME}` for a document that can be missing. `start..end` is the place of the
/// reference in the text.
#[derive(Clone, Debug, PartialEq)]
pub struct DocRef<'a> {
    pub start: usize,
    pub end: usize,
    pub name: &'a str,
    pub optional: bool,
}

/// The references to documents in `text`, in order. The error names the first reference that
/// does not close, or that does not name a plain file of the ticket folder.
pub fn doc_refs(text: &str) -> Result<Vec<DocRef<'_>>, String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("{doc") {
        let start = from + found;
        let rest = &text[start + 4..];
        let (open, optional) = if rest.starts_with(':') {
            ("{doc:", false)
        } else if rest.starts_with("?:") {
            ("{doc?:", true)
        } else {
            from = start + 4;
            continue;
        };
        let after = start + open.len();
        let Some(len) = text[after..].find('}') else {
            return Err(format!("`{text}` opens {open} and never closes it"));
        };
        let name = &text[after..after + len];
        if !valid_document_name(name) {
            return Err(format!(
                "`{open}{name}}}` does not name a plain file of the ticket folder"
            ));
        }
        out.push(DocRef {
            start,
            end: after + len + 1,
            name,
            optional,
        });
        from = after + len + 1;
    }
    Ok(out)
}

/// A TOML value as JSON. A date or a time becomes its text.
pub fn toml_to_json(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => Value::from(*i),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(items) => Value::Array(items.iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => Value::Object(table_to_json(table)),
    }
}

/// A TOML table as a JSON object.
pub fn table_to_json(table: &toml::Table) -> Map<String, Value> {
    table
        .iter()
        .map(|(key, value)| (key.clone(), toml_to_json(value)))
        .collect()
}

/// The file of an adapter folder.
pub fn file_of(dir: &Path) -> std::path::PathBuf {
    dir.join(FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_names_have_no_folder_part() {
        for good in ["plan.md", "ci-log.txt", "issue-DEMO-12.json", "a_b"] {
            assert!(valid_document_name(good), "{good}");
        }
        for bad in [
            "",
            ".hidden",
            "../x",
            "a/b",
            "a b",
            "turns",
            &"x".repeat(101),
        ] {
            assert!(!valid_document_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_first_bytes_give_the_kind_of_an_image() {
        assert_eq!(image_extension(b"\x89PNG\r\n\x1a\n\0\0"), Some("png"));
        assert_eq!(image_extension(b"\xff\xd8\xff\xe0"), Some("jpg"));
        assert_eq!(image_extension(b"GIF89a.."), Some("gif"));
        assert_eq!(image_extension(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        for other in [b"".as_slice(), b"<svg", b"RIFF\0\0\0\0WAVE", b"%PDF-1.7"] {
            assert_eq!(image_extension(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_reference_names_a_document_that_must_exist_or_can_be_missing() {
        let text = "Title: {doc:pr.md}, {doc?:notes.md}, {document} {doc}";
        let refs = doc_refs(text).unwrap();
        assert_eq!(
            refs.iter()
                .map(|r| (r.name, r.optional, &text[r.start..r.end]))
                .collect::<Vec<_>>(),
            [
                ("pr.md", false, "{doc:pr.md}"),
                ("notes.md", true, "{doc?:notes.md}")
            ]
        );
        assert!(doc_refs("no reference").unwrap().is_empty());
        assert!(doc_refs("{doc?:pr.md")
            .unwrap_err()
            .contains("opens {doc?: and never closes it"));
        assert!(doc_refs("{doc:pr.md")
            .unwrap_err()
            .contains("opens {doc: and never closes it"));
        assert_eq!(
            doc_refs("{doc?:../x}").unwrap_err(),
            "`{doc?:../x}` does not name a plain file of the ticket folder"
        );
    }

    #[test]
    fn toml_becomes_json() {
        let value: toml::Table =
            toml::from_str("a = 1\nb = [true, \"x\"]\nc = { d = 1.5 }\n").unwrap();
        assert_eq!(
            Value::Object(table_to_json(&value)),
            serde_json::json!({"a": 1, "b": [true, "x"], "c": {"d": 1.5}})
        );
    }
}
