//! `{mise}` in the value of `PATH` of a session (section 7.3): the folders of the tools that
//! mise gives for the clone, such as its Ruby and its Node. A session then follows the versions
//! that the project pins, and a change of a version needs no change of the configuration.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::process::is_executable;

/// The entry of `PATH` that stands for the folders of mise.
pub const TOKEN: &str = "{mise}";

/// The most time of `mise bin-paths`.
const TIMEOUT: Duration = Duration::from_secs(20);

/// The value of `PATH` with the entry `{mise}` replaced by the folders that `mise bin-paths`
/// prints in `dir`, each one that exists, in its order. Vision finds the program `mise` in the
/// other entries of the value. A value with no such entry comes back as it is. When mise is in
/// no entry, fails, or names a folder that does not exist, the second value says why, so that
/// the caller can log it. With no `dir`, as for a turn with no clone, the entry goes away.
pub fn expand_path(path: &str, dir: Option<&Path>) -> (String, Option<String>) {
    let entries: Vec<&str> = path.split(':').collect();
    if !entries.contains(&TOKEN) {
        return (path.to_string(), None);
    }
    let rest: Vec<&str> = entries.iter().copied().filter(|e| *e != TOKEN).collect();
    let rest_text = rest.join(":");
    let Some(dir) = dir else {
        return (rest_text, None);
    };
    let Some(mise) = rest
        .iter()
        .map(|entry| Path::new(entry).join("mise"))
        .find(|p| is_executable(p))
    else {
        return (
            rest_text,
            Some(format!(
                "PATH has {TOKEN}, but no other folder of PATH has the program mise"
            )),
        );
    };
    let folders = match bin_paths(&mise, dir, &rest_text) {
        Ok(folders) => folders,
        Err(why) => return (rest_text, Some(why)),
    };
    let (found, missing): (Vec<PathBuf>, Vec<PathBuf>) =
        folders.into_iter().partition(|f| f.is_dir());
    let mut out: Vec<String> = Vec::new();
    for entry in entries {
        if entry == TOKEN {
            out.extend(found.iter().map(|f| f.display().to_string()));
        } else {
            out.push(entry.to_string());
        }
    }
    let warning = (!missing.is_empty()).then(|| {
        format!(
            "mise names folders that do not exist: {}. Run `mise install` in {}",
            missing
                .iter()
                .map(|m| m.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
            dir.display()
        )
    });
    (out.join(":"), warning)
}

/// Expands `{mise}` in the value of `PATH` of `env`, as [`expand_path`] does. Gives the
/// warning of [`expand_path`].
pub fn expand_env(env: &mut BTreeMap<String, String>, dir: Option<&Path>) -> Option<String> {
    let path = env.get("PATH")?;
    let (expanded, warning) = expand_path(path, dir);
    env.insert("PATH".to_string(), expanded);
    warning
}

/// The folders that `mise bin-paths` prints in `dir`, one for each line, with `path` as the
/// value of `PATH` of mise. The error says why there are none.
fn bin_paths(mise: &Path, dir: &Path, path: &str) -> Result<Vec<PathBuf>, String> {
    let mut child = Command::new(mise)
        .arg("bin-paths")
        .current_dir(dir)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start {} bin-paths: {e}", mise.display()))?;
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "mise bin-paths in {} took more than {} seconds",
                    dir.display(),
                    TIMEOUT.as_secs()
                ));
            }
            Err(e) => return Err(format!("could not wait for mise bin-paths: {e}")),
        }
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut stdout);
    }
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut stderr);
    }
    if !status.success() {
        return Err(format!(
            "mise bin-paths failed in {} ({status}): {}",
            dir.display(),
            stderr.trim()
        ));
    }
    Ok(stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A folder with a program `mise` that prints `lines` for `bin-paths`, or fails.
    fn fake_mise(lines: &[&str], ok: bool) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let script = if ok {
            format!(
                "#!/bin/sh\n[ \"$1\" = bin-paths ] || exit 3\nprintf '%s\\n' {}\n",
                lines
                    .iter()
                    .map(|l| format!("'{l}'"))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        } else {
            "#!/bin/sh\necho 'mise ERROR no such tool' >&2\nexit 1\n".to_string()
        };
        let path = dir.path().join("mise");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    #[test]
    fn a_path_without_the_token_stays_as_it_is() {
        let (path, warning) = expand_path("/a/bin:/usr/bin", Some(Path::new("/tmp")));
        assert_eq!(path, "/a/bin:/usr/bin");
        assert_eq!(warning, None);
    }

    #[test]
    fn the_token_becomes_the_folders_of_mise_in_their_place() {
        let tools = tempfile::tempdir().unwrap();
        let ruby = tools.path().join("ruby/4.0.10/bin");
        let node = tools.path().join("node/26/bin");
        std::fs::create_dir_all(&ruby).unwrap();
        std::fs::create_dir_all(&node).unwrap();
        let bin = fake_mise(&[ruby.to_str().unwrap(), node.to_str().unwrap()], true);
        let clone = tempfile::tempdir().unwrap();
        let value = format!("/session-bin:{TOKEN}:{}:/usr/bin", bin.path().display());
        let (path, warning) = expand_path(&value, Some(clone.path()));
        assert_eq!(
            path,
            format!(
                "/session-bin:{}:{}:{}:/usr/bin",
                ruby.display(),
                node.display(),
                bin.path().display()
            )
        );
        assert_eq!(warning, None);
    }

    #[test]
    fn a_folder_that_does_not_exist_stays_out_and_the_warning_names_it() {
        let tools = tempfile::tempdir().unwrap();
        let ruby = tools.path().join("ruby/4.0.10/bin");
        std::fs::create_dir_all(&ruby).unwrap();
        let pnpm = tools.path().join("npm-pnpm/12.28.0/node_modules/.bin");
        let bin = fake_mise(&[ruby.to_str().unwrap(), pnpm.to_str().unwrap()], true);
        let clone = tempfile::tempdir().unwrap();
        let value = format!("{TOKEN}:{}", bin.path().display());
        let (path, warning) = expand_path(&value, Some(clone.path()));
        assert_eq!(path, format!("{}:{}", ruby.display(), bin.path().display()));
        let warning = warning.unwrap();
        assert!(warning.contains("npm-pnpm/12.28.0"), "{warning}");
        assert!(warning.contains("mise install"), "{warning}");
    }

    #[test]
    fn a_failure_of_mise_drops_the_token_and_says_why() {
        let bin = fake_mise(&[], false);
        let clone = tempfile::tempdir().unwrap();
        let value = format!("{TOKEN}:{}", bin.path().display());
        let (path, warning) = expand_path(&value, Some(clone.path()));
        assert_eq!(path, bin.path().display().to_string());
        assert!(warning.unwrap().contains("no such tool"));
    }

    #[test]
    fn without_mise_or_a_clone_the_token_goes_away() {
        let empty = tempfile::tempdir().unwrap();
        let value = format!("{TOKEN}:{}", empty.path().display());
        let (path, warning) = expand_path(&value, Some(empty.path()));
        assert_eq!(path, empty.path().display().to_string());
        assert!(warning
            .unwrap()
            .contains("no other folder of PATH has the program mise"));
        let (path, warning) = expand_path(&value, None);
        assert_eq!(path, empty.path().display().to_string());
        assert_eq!(warning, None);
    }
}
