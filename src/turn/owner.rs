//! The Claude sign-in that owns a session (section 7.3). Claude Code writes the line
//! `{"type":"session-owner","accountUuid":…,"organizationUuid":…}` into the transcript of a
//! session, and keeps the login of the person in `oauthAccount` of `.claude.json`. If the person
//! did not allow such a change before, in a dialog of Claude Code, Claude Code continues a session
//! of another sign-in only after a question: an interactive session asks in its pane, and `-p`
//! refuses. A copy (`--fork-session`) goes on with no question. The copy gets an owner line too:
//! the login now, or the old owner when the person allowed the change.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

/// One sign-in of Claude Code: an account and its organization.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SignIn {
    account: Option<String>,
    organization: Option<String>,
}

/// True when another sign-in than the login of Claude Code now started the session `session`,
/// so that a resume must continue a copy of it. `config_dir` is the `CLAUDE_CONFIG_DIR` of the
/// sessions. With none, Claude Code keeps its folder and `.claude.json` in `home`. A session
/// with no transcript or with no owner line resumes in place, as before.
pub fn needs_copy(config_dir: Option<&Path>, home: Option<&Path>, session: &str) -> bool {
    if session.is_empty() || !session.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return false;
    }
    let (claude_dir, login_file) = match (config_dir, home) {
        (Some(dir), _) => (dir.to_path_buf(), dir.join(".claude.json")),
        (None, Some(home)) => (home.join(".claude"), home.join(".claude.json")),
        (None, None) => return false,
    };
    let Some(owner) = session_owner(&claude_dir.join("projects"), session) else {
        return false;
    };
    login(&login_file).as_ref() != Some(&owner)
}

/// The last owner line of the transcript `<projects>/<folder>/<session>.jsonl`. Claude Code
/// names the folder after the working folder of the session.
fn session_owner(projects: &Path, session: &str) -> Option<SignIn> {
    let name = format!("{session}.jsonl");
    let file = std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .find_map(|entry| File::open(entry.path().join(&name)).ok())?;
    const MARK: &[u8] = b"\"session-owner\"";
    BufReader::new(file)
        .split(b'\n')
        .map_while(Result::ok)
        .filter(|line| line.windows(MARK.len()).any(|w| w == MARK))
        .filter_map(|line| serde_json::from_slice::<Value>(&line).ok())
        .filter(|value| value["type"] == "session-owner")
        .last()
        .map(|value| sign_in(&value))
}

/// The login of Claude Code now: `oauthAccount` of `.claude.json`. None for no login, such as
/// a key of the API.
fn login(file: &Path) -> Option<SignIn> {
    let value: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    value.get("oauthAccount").map(sign_in)
}

fn sign_in(value: &Value) -> SignIn {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    SignIn {
        account: text("accountUuid"),
        organization: text("organizationUuid"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SESSION: &str = "0b9d3c2e-1f4a-4b6c-9d8e-7f6a5b4c3d2e";

    /// Writes the transcript of `SESSION` with its owner lines into the folder `claude` of Claude
    /// Code, and the login into `login_file`.
    fn write(
        claude: &Path,
        owners: &[(&str, &str)],
        login_file: &Path,
        login: Option<(&str, &str)>,
    ) {
        let project = claude.join("projects").join("-work-clone");
        std::fs::create_dir_all(&project).unwrap();
        let mut lines = vec![json!({"type": "user", "sessionId": SESSION}).to_string()];
        for (account, organization) in owners {
            lines.push(
                json!({"type": "session-owner", "accountUuid": account,
                       "organizationUuid": organization, "via": "login", "sessionId": SESSION})
                .to_string(),
            );
        }
        std::fs::write(
            project.join(format!("{SESSION}.jsonl")),
            lines.join("\n") + "\n",
        )
        .unwrap();
        let config = match login {
            Some((account, organization)) => json!({"oauthAccount":
                {"accountUuid": account, "organizationUuid": organization}}),
            None => json!({"numStartups": 3}),
        };
        std::fs::write(login_file, config.to_string()).unwrap();
    }

    /// A folder of `CLAUDE_CONFIG_DIR`, with `.claude.json` in it.
    fn claude_dir(owners: &[(&str, &str)], login: Option<(&str, &str)>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), owners, &dir.path().join(".claude.json"), login);
        dir
    }

    #[test]
    fn a_session_of_another_account_or_organization_needs_a_copy() {
        for login in [("account-b", "org-a"), ("account-a", "org-b")] {
            let dir = claude_dir(&[("account-a", "org-a")], Some(login));
            assert!(needs_copy(Some(dir.path()), None, SESSION), "{login:?}");
        }
    }

    #[test]
    fn the_last_owner_line_counts_and_the_same_sign_in_resumes_in_place() {
        let dir = claude_dir(
            &[("account-a", "org-a"), ("account-b", "org-b")],
            Some(("account-b", "org-b")),
        );
        assert!(!needs_copy(Some(dir.path()), None, SESSION));
        let dir = claude_dir(
            &[("account-b", "org-b"), ("account-a", "org-a")],
            Some(("account-b", "org-b")),
        );
        assert!(needs_copy(Some(dir.path()), None, SESSION));
    }

    #[test]
    fn a_session_with_no_owner_line_or_no_transcript_resumes_in_place() {
        let dir = claude_dir(&[], Some(("account-b", "org-b")));
        assert!(!needs_copy(Some(dir.path()), None, SESSION));
        let other = "1c0e4d3f-2a5b-4c7d-8e9f-0a1b2c3d4e5f";
        assert!(!needs_copy(Some(dir.path()), None, other));
        assert!(!needs_copy(Some(dir.path()), None, "../projects"));
    }

    #[test]
    fn a_line_that_is_not_utf_8_does_not_hide_a_later_owner_line() {
        let dir = claude_dir(&[], Some(("account-b", "org-b")));
        let file = dir
            .path()
            .join("projects")
            .join("-work-clone")
            .join(format!("{SESSION}.jsonl"));
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.extend_from_slice(b"{\"type\":\"user\",\"text\":\"\xff\xfe\"}\n");
        let owner = json!({"type": "session-owner", "accountUuid": "account-a",
            "organizationUuid": "org-a", "via": "login", "sessionId": SESSION});
        bytes.extend_from_slice(format!("{owner}\n").as_bytes());
        std::fs::write(&file, bytes).unwrap();
        assert!(needs_copy(Some(dir.path()), None, SESSION));
    }

    #[test]
    fn a_session_with_an_owner_and_no_login_now_needs_a_copy() {
        let dir = claude_dir(&[("account-a", "org-a")], None);
        assert!(needs_copy(Some(dir.path()), None, SESSION));
    }

    #[test]
    fn with_no_config_dir_the_folders_are_in_the_home() {
        let home = tempfile::tempdir().unwrap();
        write(
            &home.path().join(".claude"),
            &[("account-a", "org-a")],
            &home.path().join(".claude.json"),
            Some(("account-b", "org-b")),
        );
        assert!(needs_copy(None, Some(home.path()), SESSION));
        assert!(!needs_copy(None, None, SESSION));
    }
}
