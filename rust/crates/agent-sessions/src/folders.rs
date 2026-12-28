//! Which working directories of recorded sessions are not project folders:
//! a disk's root, a temporary directory, or a hidden folder in a home
//! directory, where agents run for themselves (`~/.some-agent/…`).
//!
//! Session files on one machine can hold paths of another form, for example
//! a Linux path recorded inside WSL and read on Windows. The rule therefore
//! follows the form of the recorded path, never the host: a path with a
//! drive letter, a UNC prefix or backslashes follows Windows rules
//! (case-insensitive), any other path POSIX rules. The rule reads no file
//! system: the directory may be gone, and its hidden attribute is not looked
//! up.

use lithe_platform::paths::simplify_verbatim_path;
use lithe_platform::Platform;
use serde::Serialize;
use std::path::PathBuf;

/// Why a working directory is not a project folder of the user's. A host
/// folds such directories together, after the projects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderCategory {
    /// The root of a disk or of a network share: `/`, `C:\`, `\\server\share`.
    Root,
    /// A temporary directory or something below one: `/tmp`, `/var/tmp`,
    /// `/private/var/folders` (macOS), `/dev/shm` (Linux), `%TEMP%` under
    /// `AppData\Local\Temp`, `C:\Windows\Temp`, `C:\Temp` (Windows).
    Temporary,
    /// A folder whose first part below a home directory starts with `.`,
    /// such as `~/.codex/…`, in the user's own home or any directory that has
    /// the form of a home (`/Users/<name>`, `/home/<name>`, `/root`,
    /// `C:\Users\<name>`).
    Hidden,
}

/// Temporary directories of POSIX systems. Each matches itself and every
/// path below it.
const POSIX_TEMPORARY: [&str; 7] = [
    "/tmp",
    "/var/tmp",
    "/var/folders",
    "/private/tmp",
    "/private/var/tmp",
    "/private/var/folders",
    "/dev/shm",
];

/// Temporary directories of Windows below a drive, lowercase with `/`.
const WINDOWS_TEMPORARY: [&str; 3] = ["/windows/temp", "/temp", "/tmp"];

/// The category of the working directory `cwd`, `None` for a project folder
/// or a path that is not absolute. `user_home` is the user's home directory,
/// as the host gave it to the session cache.
pub fn folder_category(cwd: &str, user_home: Option<&str>) -> Option<FolderCategory> {
    let path = Normalized::of(cwd)?;
    if path.is_root() {
        return Some(FolderCategory::Root);
    }
    if path.is_temporary() {
        return Some(FolderCategory::Temporary);
    }
    let home = user_home.and_then(Normalized::of);
    let below = |base: &str| {
        path.rest
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix('/'))
    };
    let own_home = home
        .filter(|home| home.drive == path.drive && !home.rest.is_empty())
        .and_then(|home| below(&home.rest));
    let below_home = own_home.or_else(|| path.below_home_form());
    if below_home.is_some_and(|rest| rest.starts_with('.')) {
        return Some(FolderCategory::Hidden);
    }
    None
}

/// An absolute path in one comparable form: forward slashes, no trailing
/// slash, and for Windows paths a lowercase text with the drive or share
/// apart.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Normalized {
    /// `Some("c:")` for a drive path, `Some("//server/share")` for a UNC
    /// path, `None` for a POSIX path.
    drive: Option<String>,
    /// The rest of the path from its first `/`, empty at the root.
    rest: String,
}

impl Normalized {
    fn of(path: &str) -> Option<Self> {
        let bytes = path.as_bytes();
        // `//server/…` names a share; a bare `//` is the POSIX root.
        let unc = path.starts_with("//") && bytes.get(2).is_some_and(|byte| *byte != b'/');
        let windows_form = path.contains('\\')
            || unc
            || bytes.get(1) == Some(&b':') && bytes[0].is_ascii_alphabetic();
        if !windows_form {
            if !path.starts_with('/') {
                return None;
            }
            return Some(Self {
                drive: None,
                rest: path.trim_end_matches('/').to_owned(),
            });
        }
        // Extended-length paths name the same directory without the prefix. The
        // recorded path follows Windows rules whatever the host is.
        let ordinary = simplify_verbatim_path(PathBuf::from(path), Platform::Windows);
        let text = ordinary.to_string_lossy().replace('\\', "/").to_lowercase();
        // A prefix the shared rule keeps marks a path that has no ordinary form,
        // such as a device namespace or a name ending in a dot. It is no folder
        // to classify, and it must not read as a share named `?`.
        if text.starts_with("//?/") {
            return None;
        }
        let text = text.trim_end_matches('/');
        let bytes = text.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            let rest = &text[2..];
            if !rest.is_empty() && !rest.starts_with('/') {
                // `C:folder` is relative to the drive's current directory.
                return None;
            }
            return Some(Self {
                drive: Some(text[..2].to_owned()),
                rest: rest.to_owned(),
            });
        }
        let share = text.strip_prefix("//")?;
        let mut parts = share.splitn(3, '/');
        let server = parts.next().filter(|server| !server.is_empty())?;
        let name = parts.next().unwrap_or_default();
        let rest = parts
            .next()
            .map(|rest| format!("/{rest}"))
            .unwrap_or_default();
        Some(Self {
            drive: Some(format!("//{server}/{name}")),
            rest,
        })
    }

    fn is_root(&self) -> bool {
        self.rest.is_empty()
    }

    fn is_temporary(&self) -> bool {
        let under = |base: &str| {
            self.rest == base
                || self
                    .rest
                    .strip_prefix(base)
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        match &self.drive {
            None => POSIX_TEMPORARY.iter().any(|base| under(base)),
            Some(drive) if drive.starts_with("//") => false,
            Some(_) => {
                WINDOWS_TEMPORARY.iter().any(|base| under(base))
                    || self.home_relative().is_some_and(|(_, rest)| {
                        rest == "appdata/local/temp" || rest.starts_with("appdata/local/temp/")
                    })
            }
        }
    }

    /// The rest below a directory that has the form of a home, when the path
    /// is below one: `/Users/<name>/`, `/home/<name>/`, `/root/` or a drive's
    /// `/Users/<name>/`.
    fn below_home_form(&self) -> Option<&str> {
        self.home_relative().map(|(_, rest)| rest)
    }

    /// The home part and the rest below it, for a path below a directory
    /// that has the form of a home.
    fn home_relative(&self) -> Option<(&str, &str)> {
        let rest = self.rest.strip_prefix('/')?;
        if self.drive.is_none() {
            if let Some(below) = rest.strip_prefix("root/") {
                return Some(("root", below));
            }
        }
        let (top, after) = rest.split_once('/')?;
        let users = match &self.drive {
            None => top == "Users" || top == "home",
            Some(drive) => !drive.starts_with("//") && top == "users",
        };
        if !users {
            return None;
        }
        let (name, below) = after.split_once('/')?;
        (!name.is_empty()).then_some((name, below))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// The shared cases of `rust/fixtures/agents/folder-categories-v1.json`:
    /// macOS, Linux and Windows paths, each checked on every host.
    #[test]
    fn folder_categories_match_the_shared_cases() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../fixtures/agents/folder-categories-v1.json"
        ))
        .expect("the fixture is JSON");
        let cases = fixture["cases"].as_array().expect("cases");
        assert!(cases.len() >= 30, "the fixture keeps every form covered");
        for case in cases {
            let cwd = case["cwd"].as_str().expect("cwd");
            let home = case["userHome"].as_str();
            let expected = case["category"].as_str();
            let actual = folder_category(cwd, home).map(|category| {
                serde_json::to_value(category)
                    .expect("a category serializes")
                    .as_str()
                    .expect("as a string")
                    .to_owned()
            });
            assert_eq!(actual.as_deref(), expected, "{cwd} (home {home:?})");
        }
    }

    #[test]
    fn relative_paths_have_no_category() {
        for path in ["", "project", "./tmp", "C:tmp", "~/.codex"] {
            assert_eq!(folder_category(path, Some("/Users/me")), None, "{path}");
        }
    }

    /// A recorded extended-length path names the same directory as its ordinary
    /// form, on any host, with the prefix in either case and either separator.
    #[test]
    fn extended_length_paths_classify_like_their_ordinary_form() {
        for (verbatim, ordinary, expected) in [
            (r"\\?\C:\", r"C:\", Some(FolderCategory::Root)),
            (
                r"\\?\UNC\server\share",
                r"\\server\share",
                Some(FolderCategory::Root),
            ),
            (
                r"\\?\unc\SERVER\Share",
                r"\\SERVER\Share",
                Some(FolderCategory::Root),
            ),
            (
                r"\\?\C:\Windows\Temp\run",
                r"C:\Windows\Temp\run",
                Some(FolderCategory::Temporary),
            ),
            (
                "//?/C:/Temp/run",
                "C:/Temp/run",
                Some(FolderCategory::Temporary),
            ),
            (
                r"\\?\C:\Users\Me\.codex\work",
                r"C:\Users\Me\.codex\work",
                Some(FolderCategory::Hidden),
            ),
            (r"\\?\C:\work\repo", r"C:\work\repo", None),
        ] {
            assert_eq!(folder_category(verbatim, None), expected, "{verbatim}");
            assert_eq!(folder_category(ordinary, None), expected, "{ordinary}");
        }
    }

    /// A verbatim path that keeps its prefix has no ordinary form to classify. It
    /// is treated as a project folder, and the prefix never reads as a share.
    #[test]
    fn verbatim_paths_without_an_ordinary_form_have_no_category() {
        for path in [
            r"\\?\C:\Windows\Temp\run.",
            r"\\?\C:\Windows\Temp\run ",
            r"\\?\C:\Windows\Temp\CON",
            r"\\?\C:\Windows\Temp\..\run",
            r"\\?\Volume{fixture}\Users\Me\.codex",
            r"\\?\UNC\server",
        ] {
            assert_eq!(folder_category(path, None), None, "{path}");
        }
    }
}
