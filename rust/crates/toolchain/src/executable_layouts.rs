//! Which installation root a native executable path belongs to.
//!
//! A tool definition declares the relative positions its executables sit at
//! inside an installation. A host looks an executable up on PATH, or reads one
//! the user typed into settings, and asks which installation root it belongs
//! to. Core answers with the path syntax and case rules of the platform the
//! host observed, not of the machine running Core, and reads no file.

use crate::paths;
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};

/// Longest executable path one request may carry, in bytes.
const MAX_PATH_BYTES: usize = 4096;

/// Longest declared layout path one request may carry, in bytes.
const MAX_LAYOUT_PATH_BYTES: usize = 256;

/// Largest number of layouts one request may carry.
const MAX_LAYOUTS: usize = 8;

/// The platform names a layout and a request may name.
const PLATFORMS: [&str; 3] = ["macos", "linux", "windows"];

/// One declared executable position inside an installation.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecutableLayout {
    /// `/`-separated path of the executable below the installation root.
    pub path: String,
    /// Platform names the layout applies to; empty means every platform.
    #[serde(default)]
    pub platforms: Vec<String>,
}

/// Whether `value` is a bounded relative path without traversal, as a tool
/// definition's `executableLayouts.path` must be.
fn declared_layout_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LAYOUT_PATH_BYTES
        && !value.chars().any(char::is_control)
        && !value.contains(['\\', ':', '?', '[', ']', '{', '}', '*'])
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Whether two texts name the same path text under the observed case rules.
fn same_text(left: &str, right: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        left == right
    } else {
        left.to_lowercase() == right.to_lowercase()
    }
}

/// The installation root `executable` belongs to under `layouts`, or `None`
/// when no layout for `platform` places it inside one.
///
/// `executable` is a native absolute path; a path Core cannot normalize, or a
/// layout the platform does not declare, matches nothing. The answer keeps the
/// case of the executable's own text, so a host can observe and store it.
pub fn executable_layout_home(
    executable: &str,
    layouts: &[ExecutableLayout],
    platform: &str,
    case_sensitive: bool,
) -> Option<String> {
    let normalized = paths::normalize(executable, platform, true)?;
    let windows = paths::rules(platform).is_windows();
    for layout in layouts {
        if !layout.platforms.is_empty() && !layout.platforms.iter().any(|name| name == platform) {
            continue;
        }
        if !declared_layout_path(&layout.path) {
            continue;
        }
        // Match complete `/`-separated components from the end so byte-length
        // differences under case folding or multi-byte characters never slice
        // mid-character.
        let mut home = normalized.as_str();
        let mut matched = true;
        for part in layout.path.rsplit('/') {
            let Some((before, segment)) = home.rsplit_once('/') else {
                matched = false;
                break;
            };
            if !same_text(segment, part, case_sensitive) {
                matched = false;
                break;
            }
            home = before;
        }
        if !matched || home.is_empty() {
            continue;
        }
        // A drive or UNC share that is the whole home keeps its root separator;
        // a bare UNC server (`//server`) has no share and is not a valid home.
        let candidate = if windows && home.len() == 2 && home.ends_with(':') {
            format!("{home}/")
        } else {
            home.to_owned()
        };
        // Always pass `case_sensitive = true` to preserve the executable's own case.
        let Some(root) = paths::normalize(&candidate, platform, true) else {
            continue;
        };
        return Some(root);
    }
    None
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExecutableLayoutHomeRequest {
    executable: String,
    layouts: Vec<ExecutableLayout>,
    platform: String,
    case_sensitive: bool,
}

/// `toolchains.executableLayoutHome`: the installation root an executable path
/// belongs to, or `null` when no declared layout places it inside one.
pub fn executable_layout_home_command(payload: Value) -> Result<Value, CoreError> {
    let request: ExecutableLayoutHomeRequest =
        serde_json::from_value(payload).map_err(|_| invalid())?;
    if request.executable.is_empty()
        || request.layouts.len() > MAX_LAYOUTS
        || request
            .layouts
            .iter()
            .any(|layout| layout.path.len() > MAX_LAYOUT_PATH_BYTES)
        || !PLATFORMS.contains(&request.platform.as_str())
    {
        return Err(invalid());
    }
    if request.executable.len() > MAX_PATH_BYTES {
        // The executable is what a host observed, not what it declared: a path this long is one
        // Core cannot read, so it names no installation. Answering it keeps one unusual path
        // from failing every other tool a host loads.
        return Ok(json!({"home": null}));
    }
    let home = executable_layout_home(
        &request.executable,
        &request.layouts,
        &request.platform,
        request.case_sensitive,
    );
    Ok(json!({"home": home}))
}

fn invalid() -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        "Invalid executable layout request",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(path: &str, platforms: &[&str]) -> ExecutableLayout {
        ExecutableLayout {
            path: path.to_owned(),
            platforms: platforms.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn a_declared_layout_names_the_home_below_it() {
        let layouts = [layout("bin/cc", &[])];
        assert_eq!(
            executable_layout_home("/opt/jdk/bin/cc", &layouts, "linux", true).as_deref(),
            Some("/opt/jdk")
        );
        assert_eq!(
            executable_layout_home("/opt/jdk/other/cc", &layouts, "linux", true),
            None
        );
        assert_eq!(
            executable_layout_home("/opt/xbin/cc", &layouts, "linux", true),
            None
        );
        assert_eq!(
            executable_layout_home("/bin/cc", &layouts, "linux", true),
            None
        );
    }

    #[test]
    fn only_the_layouts_of_the_observed_platform_are_read() {
        let layouts = [
            layout("bin/tool.cmd", &["windows"]),
            layout("bin/tool", &["macos", "linux"]),
        ];
        assert_eq!(
            executable_layout_home(r"C:\Tools\jdk\bin\tool.cmd", &layouts, "windows", false)
                .as_deref(),
            Some("C:/Tools/jdk")
        );
        assert_eq!(
            executable_layout_home("/opt/jdk/bin/tool", &layouts, "linux", true).as_deref(),
            Some("/opt/jdk")
        );
        assert_eq!(
            executable_layout_home(r"C:\Tools\jdk\bin\tool.cmd", &layouts, "linux", true),
            None
        );
    }

    #[test]
    fn case_follows_the_observed_workspace() {
        let layouts = [layout("bin/CC", &[])];
        assert_eq!(
            executable_layout_home(r"C:\Tools\jdk\bin\cc", &layouts, "windows", false).as_deref(),
            Some("C:/Tools/jdk")
        );
        assert_eq!(
            executable_layout_home("/opt/jdk/bin/cc", &layouts, "linux", true),
            None
        );
    }

    #[test]
    fn a_drive_root_keeps_its_separator() {
        let layouts = [layout("bin/cc.exe", &["windows"])];
        assert_eq!(
            executable_layout_home(r"C:\bin\cc.exe", &layouts, "windows", false).as_deref(),
            Some("C:/")
        );
    }

    #[test]
    fn a_unc_share_root_keeps_its_separator_and_rejects_a_bare_server() {
        let layouts = [layout("bin/cc.exe", &["windows"])];
        assert_eq!(
            executable_layout_home(r"\\server\share\bin\cc.exe", &layouts, "windows", false)
                .as_deref(),
            Some("//server/share/")
        );
        assert_eq!(
            executable_layout_home(r"\\server\bin\cc.exe", &layouts, "windows", false),
            None
        );
    }

    #[test]
    fn a_non_ascii_directory_names_the_home_without_panicking() {
        let layouts = [layout("bin/java", &[])];
        assert_eq!(
            executable_layout_home("/opt/工具/bin/java", &layouts, "linux", true).as_deref(),
            Some("/opt/工具")
        );
        // The cut point falls inside a multi-byte character; the layout is skipped.
        assert_eq!(
            executable_layout_home("/opt/工具/java", &layouts, "linux", true),
            None
        );
    }

    #[test]
    fn unusable_input_matches_nothing() {
        let layouts = [layout("bin/cc", &[])];
        for executable in ["", "bin/cc", "/opt/jdk/../jdk/bin/cc", "/opt/jdk/./bin/cc"] {
            assert_eq!(
                executable_layout_home(executable, &layouts, "linux", true),
                None,
                "{executable}"
            );
        }
        for path in ["", "/bin/cc", "bin/../cc", "bin\\cc", "C:bin/cc", "bin/*"] {
            assert_eq!(
                executable_layout_home("/opt/jdk/bin/cc", &[layout(path, &[])], "linux", true),
                None,
                "{path}"
            );
        }
    }

    #[test]
    fn requests_reject_unbounded_or_unknown_input() {
        let layouts = json!([{"path": "bin/cc"}]);
        for payload in [
            json!({"layouts": layouts, "platform": "linux", "caseSensitive": true}),
            json!({"executable": "/opt/bin/cc", "platform": "linux", "caseSensitive": true}),
            json!({"executable": "/opt/bin/cc", "layouts": layouts, "caseSensitive": true}),
            json!({"executable": "/opt/bin/cc", "layouts": layouts, "platform": "solaris", "caseSensitive": true}),
            json!({"executable": "", "layouts": layouts, "platform": "linux", "caseSensitive": true}),
            json!({"executable": "/opt/bin/cc", "layouts": layouts, "platform": "linux", "caseSensitive": true, "extra": 1}),
        ] {
            assert!(
                matches!(
                    executable_layout_home_command(payload.clone())
                        .unwrap_err()
                        .code,
                    ErrorCode::InvalidRequest
                ),
                "{payload}"
            );
        }
        assert_eq!(
            executable_layout_home_command(json!({
                "executable": "/opt/jdk/bin/cc",
                "layouts": layouts,
                "platform": "linux",
                "caseSensitive": true
            }))
            .unwrap(),
            json!({"home": "/opt/jdk"})
        );
        assert_eq!(
            executable_layout_home_command(json!({
                "executable": "/opt/jdk/bin/other",
                "layouts": layouts,
                "platform": "linux",
                "caseSensitive": true
            }))
            .unwrap(),
            json!({"home": null})
        );
    }

    #[test]
    fn an_executable_longer_than_the_bound_names_no_installation() {
        let layouts = json!([{"path": "bin/cc"}]);
        let executable = format!("/opt/{}/bin/cc", "x".repeat(MAX_PATH_BYTES));
        assert_eq!(
            executable_layout_home_command(json!({
                "executable": executable,
                "layouts": layouts,
                "platform": "linux",
                "caseSensitive": true
            }))
            .unwrap(),
            json!({"home": null})
        );
        // A declaration Core cannot read still fails the request.
        assert!(matches!(
            executable_layout_home_command(json!({
                "executable": executable,
                "layouts": layouts,
                "platform": "solaris",
                "caseSensitive": true
            }))
            .unwrap_err()
            .code,
            ErrorCode::InvalidRequest
        ));
    }
}
