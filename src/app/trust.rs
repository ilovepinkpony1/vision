//! The trust of Claude Code in the home of Vision (section 15.3). A session of the person that
//! runs in the source of Vision gets the home with `--add-dir`. Claude Code asks "Yes, add it"
//! for each such folder that it does not trust, and the answer holds only for that session. So
//! before such a session opens, Vision saves the trust of the home in the file of Claude Code:
//! `projects["<home>"].hasTrustDialogAccepted = true` in `.claude.json`, which is what the dialog
//! "Yes, I trust this folder" of a session that starts in the home saves.
//!
//! The file is in `CLAUDE_CONFIG_DIR`, or else in the home folder of the person. With no file,
//! Claude Code never ran, and Vision writes nothing. The write keeps the permissions of the file,
//! because the file holds the login. A Claude Code process that writes the file in the same
//! moment can drop the key again, and then Claude Code asks one more time.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

/// The key of the trust of a folder in its entry of `projects`.
const KEY: &str = "hasTrustDialogAccepted";

/// The file of Claude Code that holds the trust of each folder, from `CLAUDE_CONFIG_DIR` and
/// `HOME` of this process. None with neither.
pub fn claude_file() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    var("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(PathBuf::from))
        .map(|dir| dir.join(".claude.json"))
}

/// Saves the trust of `folder` in the file `file` of Claude Code, under the path of the folder
/// and under its real path when that differs. True when it wrote the file. It writes nothing
/// when the file does not exist or when the folder has the trust already.
pub fn save(file: &Path, folder: &Path) -> Result<bool> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).with_context(|| format!("could not read {}", file.display())),
    };
    let mut value: Value = serde_json::from_str(&text)
        .with_context(|| format!("{} is not valid JSON", file.display()))?;
    let mut paths = vec![folder.display().to_string()];
    if let Ok(real) = fs::canonicalize(folder) {
        let real = real.display().to_string();
        if !paths.contains(&real) {
            paths.push(real);
        }
    }
    let Some(root) = value.as_object_mut() else {
        bail!("{} holds no JSON object", file.display());
    };
    let projects = root.entry("projects").or_insert_with(|| json!({}));
    let Some(projects) = projects.as_object_mut() else {
        bail!("projects in {} is not a JSON object", file.display());
    };
    let mut changed = false;
    for path in paths {
        let entry = projects.entry(path).or_insert_with(|| json!({}));
        let Some(entry) = entry.as_object_mut() else {
            continue;
        };
        if entry.get(KEY) != Some(&Value::Bool(true)) {
            entry.insert(KEY.to_string(), Value::Bool(true));
            changed = true;
        }
    }
    if !changed {
        return Ok(false);
    }
    let mut bytes = serde_json::to_vec_pretty(&value)?;
    bytes.push(b'\n');
    write_keeping_mode(file, &bytes)?;
    Ok(true)
}

/// Writes `bytes` to `file` through a temporary file in the same folder and a rename, with the
/// permissions of the old file, so that a reader never sees half a file and the file stays
/// private.
fn write_keeping_mode(file: &Path, bytes: &[u8]) -> Result<()> {
    let mode = fs::metadata(file)
        .map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(0o600);
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = file.with_file_name(format!(".{name}.vision-{}.tmp", std::process::id()));
    let written = (|| -> Result<()> {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&temp)
            .with_context(|| format!("could not create {}", temp.display()))?;
        out.set_permissions(fs::Permissions::from_mode(mode))?;
        out.write_all(bytes)?;
        out.sync_all()?;
        fs::rename(&temp, file)
            .with_context(|| format!("could not rename {} to {}", temp.display(), file.display()))
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written.with_context(|| format!("could not write {}", file.display()))
}

/// Saves the trust of the home of Vision before a session that gets it with `--add-dir`. A
/// problem prints one line and never stops the session: Claude Code then asks in the session.
pub fn trust_home(home: &Path) {
    let Some(file) = claude_file() else {
        return;
    };
    if let Err(e) = save(&file, home) {
        println!(
            "Vision could not save the trust of Claude Code in {}, so the session asks \"Yes, add it\": {e:#}",
            home.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(file: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
    }

    #[test]
    fn the_home_gets_the_trust_and_the_rest_of_the_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir(&home).unwrap();
        let file = dir.path().join(".claude.json");
        let before = json!({
            "oauthAccount": {"accountUuid": "a"},
            "projects": {"/work/vision": {"hasTrustDialogAccepted": true, "allowedTools": []}},
        });
        fs::write(&file, serde_json::to_string(&before).unwrap()).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();

        assert!(save(&file, &home).unwrap());

        let after = read(&file);
        let key = home.display().to_string();
        assert_eq!(after["projects"][&key][KEY], true);
        assert_eq!(after["oauthAccount"], before["oauthAccount"]);
        assert_eq!(
            after["projects"]["/work/vision"],
            before["projects"]["/work/vision"]
        );
        let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn an_entry_of_the_home_keeps_its_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir(&home).unwrap();
        let home = fs::canonicalize(&home).unwrap();
        let key = home.display().to_string();
        let file = dir.path().join(".claude.json");
        let before = json!({"projects": {&key: {"lastSessionId": "s", KEY: false}}});
        fs::write(&file, before.to_string()).unwrap();

        assert!(save(&file, &home).unwrap());

        let entry = &read(&file)["projects"][&key];
        assert_eq!(entry[KEY], true);
        assert_eq!(entry["lastSessionId"], "s");
    }

    #[test]
    fn a_trusted_home_and_a_missing_file_get_no_write() {
        let dir = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(dir.path()).unwrap();
        let file = dir.path().join(".claude.json");
        assert!(!save(&file, &home).unwrap());
        assert!(!file.exists());

        let text = json!({"projects": {home.display().to_string(): {KEY: true}}}).to_string();
        fs::write(&file, &text).unwrap();
        assert!(!save(&file, &home).unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn a_file_that_is_not_json_stays_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".claude.json");
        fs::write(&file, "{ not json").unwrap();
        assert!(save(&file, dir.path()).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ not json");
    }
}
