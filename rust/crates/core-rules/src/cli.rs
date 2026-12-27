//! CLI invocation and owned shell registration rules; native adapters perform all I/O.

use crate::{RuleError, RuleErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};

/// Parses bounded launch arguments without probing native paths.
pub const PLAN_LAUNCH: &str = "application.cli.planLaunch";
/// Classifies a native path observation into an isolated editor or a project.
pub const OPEN_TARGET: &str = "application.cli.openTarget";
/// Produces an idempotent edit of only Lithe's owned registration.
pub const EDIT_REGISTRATION: &str = "application.cli.editRegistration";
const BEGIN: &str = "# >>> Lithe CLI >>>";
const END: &str = "# <<< Lithe CLI <<<";
const MAX_SOURCE: usize = 1024 * 1024;

fn invalid(reason: &str) -> RuleError {
    RuleError::new(RuleErrorCode::InvalidRequest, reason)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LaunchRequest {
    args: Vec<String>,
}

/// Resolves help, version, a single path or link and the leading launch markers.
///
/// Markers are recognized only in this order, before the path: `--cli` (the
/// managed launcher's process, which only starts a detached GUI child), then
/// `--new-window`, then `--`. `handOff` asks the host to give a window launch to
/// the copy already running on the same user data instead of opening a second
/// workbench beside it; `--new-window` launches, and the launcher process
/// itself, keep their own process.
///
/// Without `--`, an argument with the `lithe:` scheme is a link and one with the
/// `file:` scheme names a local path: Windows and Linux start the program with
/// the link as its argument, and a Linux desktop entry that opens both links and
/// documents passes the documents as `file://` URLs.
pub fn plan_launch_json(payload: Value) -> Result<Value, RuleError> {
    let request: LaunchRequest =
        serde_json::from_value(payload).map_err(|_| invalid("Invalid CLI arguments"))?;
    // A single "theme" still opens a directory. A literal -- always wins.
    // CLI queries keep stdout, and set waits for a receipt from the owning
    // application rather than detaching a new, unobservable GUI child.
    let words = request.args.as_slice();
    let theme_args = if words.first().is_some_and(|arg| arg == "--cli") {
        &words[1..]
    } else {
        words
    };
    if theme_args.len() > 1 && theme_args[0] == "theme" {
        let command = lithe_theme::plan_cli(&theme_args[1..]).map_err(invalid)?;
        return Ok(
            json!({"action":"theme","theme":command,"path":"","detach":false,"newWindow":false,"handOff":false}),
        );
    }
    if request.args.len() > 4
        || request
            .args
            .iter()
            .any(|s| s.len() > 32768 || s.contains('\0'))
    {
        return Err(invalid("CLI arguments exceed their bounds"));
    }
    let mut args = request.args.as_slice();
    let detach = take_marker(&mut args, "--cli");
    let new_window = take_marker(&mut args, "--new-window");
    let literal = take_marker(&mut args, "--");
    let (action, path, link) = match args {
        [] => ("welcome", String::new(), Value::Null),
        [arg] if !literal && (arg == "--help" || arg == "-h") => {
            ("help", String::new(), Value::Null)
        }
        [arg] if !literal && (arg == "--version" || arg == "-v") => {
            ("version", String::new(), Value::Null)
        }
        [arg] if !literal && has_scheme(arg, "lithe") => ("link", String::new(), lithe_link(arg)?),
        [arg] if !literal && has_scheme(arg, "file") => ("open", file_link_path(arg)?, Value::Null),
        [arg] if !arg.is_empty() && (literal || !arg.starts_with('-')) => {
            ("open", arg.clone(), Value::Null)
        }
        _ => return Err(invalid("Expected one file or folder path")),
    };
    let hand_off = !detach && !new_window && matches!(action, "welcome" | "open" | "link");
    let mut plan = json!({
        "action": action,
        "path": path,
        "detach": detach,
        "newWindow": new_window,
        "handOff": hand_off,
    });
    if !link.is_null() {
        plan["link"] = link;
    }
    Ok(plan)
}

/// Whether `arg` begins with `scheme:`, comparing the scheme without regard to ASCII case.
fn has_scheme(arg: &str, scheme: &str) -> bool {
    arg.get(..scheme.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
        && arg.as_bytes().get(scheme.len()) == Some(&b':')
}

/// The page a `lithe:` link opens. The only form is `lithe://plugins/<plugin ID>`,
/// with an optional trailing `/`; `href` is its canonical spelling, which the host
/// hands to the running copy. A link only shows the plugin's marketplace listing:
/// installing it stays an explicit action there.
fn lithe_link(arg: &str) -> Result<Value, RuleError> {
    let unsupported = || invalid("Unsupported Lithe link");
    let rest = arg["lithe:".len()..]
        .strip_prefix("//")
        .ok_or_else(unsupported)?;
    let (host, id) = rest.split_once('/').ok_or_else(unsupported)?;
    let id = id.strip_suffix('/').unwrap_or(id);
    if !host.eq_ignore_ascii_case("plugins") || !lithe_plugin_model::is_plugin_id(id) {
        return Err(unsupported());
    }
    Ok(json!({"kind": "plugin", "pluginID": id, "href": format!("lithe://plugins/{id}")}))
}

/// The native path a `file://` URL names, decoded as document URIs are; the host
/// still observes whether it is a file or a directory.
fn file_link_path(arg: &str) -> Result<String, RuleError> {
    Some(arg)
        .filter(|arg| {
            arg["file:".len()..]
                .strip_prefix("//")
                .is_some_and(|rest| !rest.is_empty())
        })
        .and_then(lithe_document_uri::file_path_for_uri)
        .filter(|path| !path.is_empty() && !path.contains('\0'))
        .ok_or_else(|| invalid("Invalid file link"))
}

/// Drops `marker` from the front of `args` and reports whether it was there.
fn take_marker(args: &mut &[String], marker: &str) -> bool {
    let present = args.first().is_some_and(|arg| arg == marker);
    if present {
        *args = &args[1..];
    }
    present
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TargetRequest {
    /// Native observation; never inferred from the filename or extension.
    kind: String,
}

/// No project services are permitted for a standalone regular file.
pub fn open_target_json(payload: Value) -> Result<Value, RuleError> {
    let request: TargetRequest = serde_json::from_value(payload)
        .map_err(|_| invalid("Invalid native target observation"))?;
    let (mode, plugins) = match request.kind.as_str() {
        "directory" => ("project", true),
        "file" => ("file", false),
        _ => return Err(invalid("Target must be a regular file or directory")),
    };
    // Commands outside this list cannot enter project services from an editor-only session.
    let commands = if plugins {
        Vec::new()
    } else {
        [
            "settings.open",
            "logs.open",
            "theme.system",
            "theme.light",
            "theme.dark",
            "window.fullscreen",
            "language.en",
            "language.zh",
            "editor.vimMode",
            "project.open",
            "document.open",
            "documents.saveAll",
            "tab.close",
            "terminal.new",
            "tool.terminal",
            "editor.find",
            "editor.replace",
            "editor.fold",
            "editor.unfold",
            "editor.foldAll",
            "editor.unfoldAll",
            "editor.addNextOccurrence",
            "editor.unselectOccurrence",
            "editor.selectAllOccurrences",
            "editor.cloneCaretAbove",
            "editor.cloneCaretBelow",
        ]
        .into_iter()
        .collect::<Vec<_>>()
    };
    Ok(json!({"mode": mode, "plugins": plugins, "commands": commands}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegistrationRequest {
    /// zsh, bash, sh, fish or windows; shell discovery belongs to the native adapter.
    shell: String,
    source: String,
    #[serde(default)]
    launcher_source: String,
    directory: String,
    executable: String,
    /// inspect never changes the returned source; install/remove require an explicit click.
    action: String,
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn fish_quote(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Keeps unrelated configuration byte-for-byte, rejecting malformed owned blocks.
pub fn edit_registration_json(payload: Value) -> Result<Value, RuleError> {
    let request: RegistrationRequest =
        serde_json::from_value(payload).map_err(|_| invalid("Invalid CLI registration request"))?;
    let r = &request;
    if r.source.len() > MAX_SOURCE
        || r.launcher_source.len() > MAX_SOURCE
        || r.directory.is_empty()
        || r.executable.is_empty()
        || [&r.directory, &r.executable]
            .iter()
            .any(|s| s.len() > 32768 || s.contains(['\0', '\r', '\n']))
        || !matches!(r.action.as_str(), "inspect" | "install" | "remove")
    {
        return Err(invalid("Invalid CLI registration values"));
    }
    let windows = r.shell == "windows";
    if !windows && !matches!(r.shell.as_str(), "zsh" | "bash" | "sh" | "fish") {
        return Err(invalid("Unsupported login shell"));
    }
    let platform = if windows {
        lithe_platform::Platform::Windows
    } else {
        lithe_platform::Platform::Unix
    };
    let launcher = lithe_platform::cli::launcher(&r.executable, platform)
        .ok_or_else(|| invalid("Invalid launcher path"))?;
    let owned = lithe_platform::cli::is_managed_launcher(&r.launcher_source, platform);
    if windows {
        if r.directory.contains([';', '"']) {
            return Err(invalid("Invalid Windows PATH entry"));
        }
        let same = |s: &str| lithe_platform::cli::same_path_entry(s, &r.directory, platform);
        let installed = r.source.split(';').any(same);
        let source = match r.action.as_str() {
            "install" if !installed => format!(
                "{}{}{}",
                r.source,
                if r.source.is_empty() || r.source.ends_with(';') {
                    ""
                } else {
                    ";"
                },
                r.directory
            ),
            "remove" => r
                .source
                .split(';')
                .filter(|s| !same(s))
                .collect::<Vec<_>>()
                .join(";"),
            _ => r.source.clone(),
        };
        return Ok(
            json!({"installed": installed, "source": source, "launcher": launcher, "owned": owned}),
        );
    }
    let newline = if r.source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let command = if r.shell == "fish" {
        format!(
            "if not contains -- {} $PATH; set -gx PATH {} $PATH; end",
            fish_quote(&r.directory),
            fish_quote(&r.directory)
        )
    } else {
        format!("export PATH={}:\"$PATH\"", quote(&r.directory))
    };
    let block = format!("{BEGIN}{newline}{command}{newline}{END}{newline}");
    let starts: Vec<_> = r.source.match_indices(BEGIN).collect();
    let ends: Vec<_> = r.source.match_indices(END).collect();
    if starts.len() > 1 || ends.len() > 1 || starts.len() != ends.len() {
        return Err(invalid("Conflicting Lithe CLI registration markers"));
    }
    let range = if let (Some(&(start, _)), Some(&(end, _))) = (starts.first(), ends.first()) {
        if end < start || (start > 0 && !r.source[..start].ends_with('\n')) {
            return Err(invalid("Malformed Lithe CLI registration block"));
        }
        let tail = end + END.len();
        let suffix = &r.source[tail..];
        let length = if suffix.starts_with("\r\n") {
            2
        } else if suffix.starts_with('\n') {
            1
        } else if suffix.is_empty() {
            0
        } else {
            return Err(invalid("Malformed Lithe CLI registration block"));
        };
        Some(start..tail + length)
    } else {
        None
    };
    let installed = range.as_ref().is_some_and(|range| {
        r.source[range.clone()].trim_end_matches(['\r', '\n'])
            == block.trim_end_matches(['\r', '\n'])
    });
    let mut source = r.source.clone();
    match r.action.as_str() {
        "install" => {
            if let Some(range) = range {
                source.replace_range(range, &block);
            } else {
                if !source.is_empty() && !source.ends_with('\n') {
                    source.push_str(newline);
                }
                source.push_str(&block);
            }
        }
        "remove" => {
            if let Some(range) = range {
                source.replace_range(range, "");
            }
        }
        _ => {}
    }
    Ok(json!({"installed": installed, "source": source, "launcher": launcher, "owned": owned}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_rejects_ambiguous_inputs_and_preserves_literal_paths() {
        assert!(plan_launch_json(json!({"args": ["a", "b"]})).is_err());
        assert!(plan_launch_json(json!({"args": ["--unknown"]})).is_err());
        let plan = plan_launch_json(json!({"args": ["--cli", "--", "-file.txt"]})).unwrap();
        assert_eq!(plan["path"], "-file.txt");
        assert_eq!(plan["detach"], true);
        let target = open_target_json(json!({"kind": "file"})).unwrap();
        assert_eq!(target["plugins"], false);
        let commands = target["commands"].as_array().unwrap();
        assert!(commands.contains(&json!("editor.find")));
        assert!(commands.contains(&json!("terminal.new")));
        assert!(commands.contains(&json!("tool.terminal")));
        assert!(!commands.contains(&json!("search.files")));
    }

    /// A window launch hands off to the running copy unless it asked for a
    /// window of its own; a second process on the same user data would open a
    /// second workbench and race the first one's saved state.
    #[test]
    fn window_launches_hand_off_unless_a_new_window_is_requested() {
        let plan = |args: &[&str]| plan_launch_json(json!({ "args": args })).unwrap();
        let welcome = plan(&[]);
        assert_eq!(welcome["handOff"], true);
        assert_eq!(welcome["newWindow"], false);
        let opened = plan(&["--", "/work/project"]);
        assert_eq!(opened["action"], "open");
        assert_eq!(opened["handOff"], true);
        // The launcher's own process only starts the GUI child, which hands off.
        let launcher = plan(&["--cli", "/work/project"]);
        assert_eq!(launcher["detach"], true);
        assert_eq!(launcher["handOff"], false);
        let window = plan(&["--new-window", "--", "/work/project"]);
        assert_eq!(window["path"], "/work/project");
        assert_eq!(window["newWindow"], true);
        assert_eq!(window["handOff"], false);
        let typed = plan(&["--cli", "--new-window", "--", "-notes.md"]);
        assert_eq!(typed["path"], "-notes.md");
        assert_eq!(typed["detach"], true);
        assert_eq!(typed["newWindow"], true);
        assert_eq!(plan(&["--help"])["handOff"], false);
        assert_eq!(plan(&["--version"])["handOff"], false);
        // Markers are positional: after `--` the marker is the path itself.
        assert_eq!(plan(&["--", "--new-window"])["path"], "--new-window");
        assert!(plan_launch_json(json!({"args": ["--new-window", "--cli", "x"]})).is_err());
    }

    /// `lithe://plugins/<id>` names one plugin's marketplace listing and hands
    /// off like a window launch; anything else in the `lithe:` scheme is refused
    /// instead of being opened as a relative path.
    #[test]
    fn plugin_links_resolve_to_a_marketplace_listing() {
        let plan = |args: &[&str]| plan_launch_json(json!({ "args": args }));
        for spelling in [
            "lithe://plugins/dev.lithe.test.sample",
            "LITHE://Plugins/dev.lithe.test.sample/",
        ] {
            let link = plan(&[spelling]).unwrap();
            assert_eq!(link["action"], "link");
            assert_eq!(link["path"], "");
            assert_eq!(link["handOff"], true);
            assert_eq!(link["link"]["kind"], "plugin");
            assert_eq!(link["link"]["pluginID"], "dev.lithe.test.sample");
            assert_eq!(
                link["link"]["href"],
                "lithe://plugins/dev.lithe.test.sample"
            );
        }
        // The launcher process starts the GUI child with the same link.
        let launcher = plan(&["--cli", "lithe://plugins/dev.lithe.test.sample"]).unwrap();
        assert_eq!(launcher["detach"], true);
        assert_eq!(launcher["handOff"], false);
        assert_eq!(launcher["link"]["pluginID"], "dev.lithe.test.sample");
        for refused in [
            "lithe:plugins/dev.lithe.test.sample",
            "lithe://plugins/",
            "lithe://plugins/Dev.Lithe.Test",
            "lithe://plugins/dev.lithe.test/extra",
            "lithe://plugins/dev.lithe.test?install=1",
            "lithe://plugins/dev.lithe.test#readme",
            "lithe://settings/dev.lithe.test",
            "lithe://plugins/..",
        ] {
            assert!(plan(&[refused]).is_err(), "{refused}");
        }
        // After `--` a name that looks like a link is a path.
        let literal = plan(&["--", "lithe://plugins/dev.lithe.test.sample"]).unwrap();
        assert_eq!(literal["action"], "open");
        assert_eq!(literal["path"], "lithe://plugins/dev.lithe.test.sample");
        assert!(literal.get("link").is_none());
    }

    /// A Linux desktop entry that also opens links passes documents as `file://`
    /// URLs, so they decode to the native path the host observes.
    #[test]
    fn file_urls_open_the_native_path_they_name() {
        let plan = |args: &[&str]| plan_launch_json(json!({ "args": args }));
        let opened = plan(&["file:///work/A%20B/%E4%B8%AD.md"]).unwrap();
        assert_eq!(opened["action"], "open");
        assert_eq!(opened["path"], "/work/A B/中.md");
        assert_eq!(opened["handOff"], true);
        assert_eq!(
            plan(&["FILE:///C:/work/x.txt"]).unwrap()["path"],
            "C:/work/x.txt"
        );
        for refused in ["file:relative.txt", "file:///work/a%00b", "file://"] {
            assert!(plan(&[refused]).is_err(), "{refused}");
        }
        assert_eq!(
            plan(&["--", "file:///work/a"]).unwrap()["path"],
            "file:///work/a"
        );
    }

    #[test]
    fn shell_registration_is_idempotent_and_preserves_unrelated_content() {
        for shell in ["zsh", "bash", "sh", "fish", "windows"] {
            let original = if shell == "windows" {
                "C:\\Tools;%USERPROFILE%\\bin"
            } else {
                "# personal settings\r\nexport EDITOR=vi\r\n"
            };
            let mut request = json!({"shell": shell, "source": original, "directory": "/User Space/bin", "executable": "/Apps/Lithe's.app/lithe", "action": "install"});
            let first = edit_registration_json(request.clone()).unwrap();
            request["source"] = first["source"].clone();
            let second = edit_registration_json(request.clone()).unwrap();
            assert_eq!(first["source"], second["source"]);
            assert_eq!(second["installed"], true);
            request["action"] = json!("remove");
            assert_eq!(edit_registration_json(request).unwrap()["source"], original);
        }
    }

    #[test]
    fn malformed_markers_never_overwrite_shell_configuration() {
        let request = json!({"shell": "zsh", "source": BEGIN, "directory": "/bin", "executable": "/app", "action": "install"});
        assert!(edit_registration_json(request).is_err());
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn theme_selection_never_detaches_or_steals_a_literal_path() {
        for args in [
            json!(["--cli", "theme", "set", "custom:night", "--dark", "--json"]),
            json!(["theme", "set", "custom:night", "--dark", "--json"]),
        ] {
            let plan = plan_launch_json(json!({"args":args})).unwrap();
            assert_eq!(plan["action"], "theme");
            assert_eq!(plan["theme"]["slot"], "dark");
            assert_eq!(plan["theme"]["id"], "custom:night");
            assert_eq!(plan["detach"], false);
            assert_eq!(plan["handOff"], false);
        }
        for args in [
            json!(["--", "theme"]),
            json!(["theme"]),
            json!(["--cli", "--", "theme"]),
        ] {
            let plan = plan_launch_json(json!({"args":args})).unwrap();
            assert_eq!(plan["path"], "theme");
        }
        for args in [
            json!(["theme", "set"]),
            json!(["theme", "validate", ""]),
            json!(["--", "theme", "delete", "x"]),
        ] {
            assert!(plan_launch_json(json!({"args":args})).is_err());
        }
    }
}
