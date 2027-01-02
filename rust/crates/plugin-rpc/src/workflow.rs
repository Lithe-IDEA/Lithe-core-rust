//! Strict host workflow contracts and bounded projections. Native hosts own UI,
//! sockets and resource lifetimes; this module owns grants, shapes and budgets.

mod workspace;

use crate::{
    codes, host_rpc_code, is_command_id, is_context_reference, is_credential_key,
    HostRequestRefusal,
};
use lithe_protocol::{CoreError, ErrorCode};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// Maximum UTF-8 bytes in an inline document, HTTP body or clipboard transfer.
pub const TEXT_BYTES: usize = 128 * 1024;
/// Longest time one `network/download` may take, in milliseconds.
pub const DOWNLOAD_TIMEOUT_MILLISECONDS: u64 = 60 * 60 * 1000;
/// Time a `network/download` gets when it names none, in milliseconds.
pub const DOWNLOAD_DEFAULT_TIMEOUT_MILLISECONDS: u64 = 10 * 60 * 1000;
/// Largest file one `network/download` may write.
pub const DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Largest file a `network/download` writes when it names no limit.
pub const DOWNLOAD_DEFAULT_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum UTF-8 bytes of the relative path a `network/download` writes.
const DOWNLOAD_PATH_BYTES: usize = 1024;
/// Maximum JSON bytes of the themes one `themes/register` call carries.
const THEMES_BYTES: usize = 1024 * 1024;
/// Maximum response header bytes accepted by the desktop HTTP transport.
pub const HTTP_HEADER_BYTES: usize = 16 * 1024;
/// Maximum retained output lines per channel.
pub const OUTPUT_LINES: usize = 4000;
/// Maximum retained output bytes per channel.
pub const OUTPUT_BYTES: usize = 512 * 1024;
/// Maximum bytes of an unfinished output line.
pub const OUTPUT_LINE_BYTES: usize = 16 * 1024;
/// Maximum channels, progress handles and status items per backend session (shared with other limited host registrations).
pub const RESOURCE_LIMIT: usize = 16;
/// Maximum directory types one `workspace/setDirectoryTypes` call may register.
pub const DIRECTORY_TYPES_LIMIT: usize = 32;
/// Maximum directory marks one `workspace/setDirectoryMarks` call may register.
pub const DIRECTORY_MARKS_LIMIT: usize = 500;
/// Maximum UTF-8 bytes of an absolute folder offered for user confirmation.
const OPEN_FOLDER_PATH_BYTES: usize = 4096;
/// Maximum UTF-8 bytes of one directory mark path.
pub const DIRECTORY_MARK_PATH_BYTES: usize = 1024;
/// Maximum UTF-8 bytes of one `lithe/host/ai/generate` prompt.
pub const AI_GENERATE_PROMPT_BYTES: usize = 32_000;
/// Maximum UTF-8 bytes of one `lithe/host/ai/generate` system instruction.
pub const AI_GENERATE_SYSTEM_BYTES: usize = 16_000;
/// Diff characters one `git/stagedChanges` answer may carry, the bounds of the
/// `git.stagedChanges` Core command that answers it.
pub const STAGED_CHANGES_CHARACTERS: std::ops::RangeInclusive<u64> = 1_000..=120_000;
/// Maximum UTF-8 bytes of the optional tab title of `editor/openView`, the
/// bound every other single-line workflow title uses.
pub const OPEN_VIEW_TITLE_BYTES: usize = 256;
/// Maximum compact UTF-8 JSON bytes in a `lithe/host/views/notify` payload.
pub const VIEW_NOTIFY_PAYLOAD_BYTES: usize = 4 * 1024;
/// Icon names a plugin directory type may use. They match the icons
/// `workspace.resolveDirectoryPresentation` accepts, so a type the host
/// stores never makes the resolver refuse the whole request.
pub const DIRECTORY_TYPE_ICONS: [&str; 11] = [
    "folder",
    "sources",
    "tests",
    "resources",
    "generated",
    "excluded",
    "star",
    "book",
    "archive",
    "database",
    "gear",
];

fn invalid() -> HostRequestRefusal {
    HostRequestRefusal {
        rpc_code: -32602,
        code: codes::HOST_INVALID_PARAMS,
        message: "Invalid workflow parameters.",
        details: None,
    }
}

fn object<'a>(
    value: &'a Value,
    fields: &[&str],
) -> Result<&'a Map<String, Value>, HostRequestRefusal> {
    let map = value.as_object().ok_or_else(invalid)?;
    if let Some(key) = map.keys().find(|key| !fields.contains(&key.as_str())) {
        return Err(HostRequestRefusal {
            rpc_code: host_rpc_code(codes::HOST_UNSUPPORTED_OPTION),
            code: codes::HOST_UNSUPPORTED_OPTION,
            message: "Unsupported workflow option.",
            details: Some(json!({"option":key})),
        });
    }
    Ok(map)
}

fn text(map: &Map<String, Value>, key: &str, max: usize, required: bool, line: bool) -> bool {
    match map.get(key) {
        None => !required,
        Some(value) => value.as_str().is_some_and(|text| {
            text.len() <= max
                && (!required || !text.is_empty())
                && (!line || !text.chars().any(char::is_control))
        }),
    }
}
fn flag(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).is_none_or(Value::is_boolean)
}
fn key(map: &Map<String, Value>, name: &str) -> bool {
    map.get(name)
        .and_then(Value::as_str)
        .is_some_and(is_credential_key)
}
fn resource(value: &Value) -> bool {
    value.as_object().is_some_and(|map| {
        map.len() == 2
            && key(map, "rootID")
            && map.get("path").and_then(Value::as_str).is_some_and(|path| {
                path.len() <= 4096
                    && !path.contains(['\\', '\0', ':'])
                    && !path.starts_with('/')
                    && (path.is_empty()
                        || path
                            .split('/')
                            .all(|p| !p.is_empty() && p != "." && p != ".."))
            })
    })
}

/// Checks one backend request before the session forwards it to native code.
/// Unknown fields retain the protocol's distinct unsupported-option error.
pub fn check_params(method: &str, params: &Value) -> Result<(), HostRequestRefusal> {
    let name = method.strip_prefix("lithe/host/").unwrap_or(method);
    let fields: &[&str] = match name {
        "window/showQuickPick" => &["context", "title", "placeholder", "items", "canPickMany"],
        "window/showInputBox" => &[
            "context",
            "title",
            "prompt",
            "placeholder",
            "value",
            "password",
        ],
        "window/showView" => &["context", "viewID"],
        "window/openSettings" => &["context", "target", "pluginID"],
        "window/setViewBadge" => &["context", "viewID", "target", "key", "visible"],
        "workspace/openFolder" => &["context", "path"],
        "workspace/requestTrust" | "editor/showWorkspaceChanges" | "settings/watch" => &["context"],
        "preview/openMarkdown" | "preview/openHTML" => &[
            "context",
            "resource",
            "text",
            "title",
            "id",
            "presentation",
            "range",
        ],
        "editor/showDiff" => &[
            "context",
            "title",
            "original",
            "modified",
            "originalTitle",
            "modifiedTitle",
        ],
        "editor/openView" => &["context", "viewID", "title", "key"],
        "ai/generate" => &["context", "prompt", "system"],
        "git/stagedChanges" => &["context", "maximumCharacters"],
        "git/repositories" => &["context"],
        "views/refresh" => &["context", "instance"],
        "views/notify" => &["context", "topic", "payload"],
        "output/create" => &["context", "name"],
        "output/append" => &["context", "channelID", "text"],
        "output/clear" | "output/show" | "output/dispose" => &["context", "channelID"],
        "progress/create" => &["context", "title", "cancellable"],
        "progress/report" => &["context", "progressID", "message", "percentage"],
        "progress/end" => &["context", "progressID"],
        "statusBar/setItem" => &["context", "id", "text", "tooltip", "commandID", "priority"],
        "statusBar/removeItem" => &["context", "id"],
        "clipboard/readText" => &["context"],
        "clipboard/writeText" => &["context", "text"],
        "workspace/reveal" => &["context", "resource"],
        "workspace/setDirectoryTypes" => &["context", "types"],
        "workspace/setDirectoryMarks" => &["context", "marks"],
        "browser/openExternal" => &["context", "url", "resource", "unsaved"],
        "network/request" => &[
            "context",
            "url",
            "method",
            "headers",
            "body",
            "timeoutMilliseconds",
            "maximumResponseBytes",
        ],
        "network/download" => &[
            "context",
            "url",
            "path",
            "headers",
            "timeoutMilliseconds",
            "maximumBytes",
            "sha256",
        ],
        "themes/register" => &["context", "themes"],
        _ => return Err(invalid()),
    };
    let p = object(params, fields)?;
    let context_valid = match p.get("context") {
        Some(context) => is_context_reference(context),
        // An application window belongs to no workspace, and a view notification
        // without a context targets every open native view of this plugin.
        None => matches!(name, "window/showView" | "views/notify"),
    };
    if !context_valid {
        return Err(invalid());
    }
    let valid = match name {
        "window/showQuickPick" => {
            let mut ids = BTreeSet::new();
            text(p, "title", 512, false, true)
                && text(p, "placeholder", 512, false, true)
                && flag(p, "canPickMany")
                && p.get("items")
                    .and_then(Value::as_array)
                    .is_some_and(|items| {
                        items.len() <= 1000
                            && items.iter().all(|item| {
                                let Ok(item) = object(
                                    item,
                                    &["id", "label", "description", "detail", "picked"],
                                ) else {
                                    return false;
                                };
                                key(item, "id")
                                    && ids.insert(item["id"].as_str().unwrap_or_default())
                                    && text(item, "label", 512, true, true)
                                    && text(item, "description", 512, false, true)
                                    && text(item, "detail", 1024, false, true)
                                    && flag(item, "picked")
                            })
                    })
        }
        "window/showInputBox" => {
            text(p, "title", 512, false, true)
                && text(p, "prompt", 2048, false, true)
                && text(p, "placeholder", 512, false, true)
                && text(p, "value", 16 * 1024, false, true)
                && flag(p, "password")
                && !(p.get("password") == Some(&Value::Bool(true))
                    && p.get("value")
                        .and_then(Value::as_str)
                        .is_some_and(|v| !v.is_empty()))
        }
        "preview/openMarkdown" | "preview/openHTML" => {
            let source = match (p.get("resource"), p.get("text")) {
                (Some(value), None) => resource(value),
                (None, Some(_)) => {
                    text(p, "text", TEXT_BYTES, false, false)
                        && key(p, "id")
                        && text(p, "title", 256, true, true)
                }
                _ => false,
            };
            source
                && p.get("presentation")
                    .is_none_or(|v| matches!(v.as_str(), Some("editorAndPreview" | "previewOnly")))
                && p.get("range").is_none_or(|v| {
                    let position = |v: &Value| {
                        v.as_object().is_some_and(|o| {
                            o.len() == 2
                                && ["line", "column"].iter().all(|key| {
                                    o.get(*key)
                                        .and_then(Value::as_u64)
                                        .is_some_and(|n| n > 0 && n <= u32::MAX as u64)
                                })
                        })
                    };
                    v.as_object().is_some_and(|o| {
                        o.len() == 2
                            && o.get("start").is_some_and(position)
                            && o.get("end").is_some_and(position)
                            && (o["start"]["line"].as_u64(), o["start"]["column"].as_u64())
                                <= (o["end"]["line"].as_u64(), o["end"]["column"].as_u64())
                    })
                })
        }
        "editor/showDiff" => {
            ["original", "modified"].iter().all(|k| {
                p.get(*k)
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.len() <= TEXT_BYTES)
            }) && ["title", "originalTitle", "modifiedTitle"]
                .iter()
                .all(|k| text(p, k, 256, false, true))
        }
        // Whether `viewID` names a tool window of this plugin is a manifest
        // question, checked in `command`'s `prepare` before the host sees it.
        "editor/openView" => {
            key(p, "viewID")
                && text(p, "title", OPEN_VIEW_TITLE_BYTES, false, true)
                && (!p.contains_key("key") || key(p, "key"))
        }
        // A prompt is free text and may span lines; a blank one is refused
        // here so the host never asks the provider for nothing.
        "ai/generate" => {
            text(p, "prompt", AI_GENERATE_PROMPT_BYTES, true, false)
                && text(p, "system", AI_GENERATE_SYSTEM_BYTES, false, false)
        }
        "window/showView" => key(p, "viewID"),
        "window/openSettings" => match p.get("target").and_then(Value::as_str) {
            Some("settings" | "marketplace") => !p.contains_key("pluginID"),
            Some("plugin") => p.get("pluginID").is_none_or(|id| {
                id.as_str().is_some_and(|id| {
                    id.len() <= crate::MAX_PLUGIN_ID_BYTES && lithe_plugin_model::is_plugin_id(id)
                })
            }),
            _ => false,
        },
        "window/setViewBadge" => {
            key(p, "viewID")
                && p.get("visible").is_some_and(Value::is_boolean)
                && match p.get("target").and_then(Value::as_str) {
                    Some("toolWindow") => !p.contains_key("key"),
                    Some("editorTab") => !p.contains_key("key") || key(p, "key"),
                    _ => false,
                }
        }
        "workspace/openFolder" => p.get("path").is_none_or(|path| {
            path.as_str().is_some_and(|path| {
                path.len() <= OPEN_FOLDER_PATH_BYTES
                    && !path.chars().any(char::is_control)
                    && lithe_platform::paths::is_absolute_path(path, lithe_platform::Platform::HOST)
            })
        }),
        "workspace/requestTrust"
        | "editor/showWorkspaceChanges"
        | "settings/watch"
        | "git/repositories" => true,
        "git/stagedChanges" => p.get("maximumCharacters").is_none_or(|value| {
            value
                .as_u64()
                .is_some_and(|count| STAGED_CHANGES_CHARACTERS.contains(&count))
        }),
        "views/refresh" => key(p, "instance"),
        "views/notify" => {
            key(p, "topic")
                && p.get("payload").is_none_or(|value| {
                    !value.is_null()
                        && serde_json::to_vec(value)
                            .is_ok_and(|bytes| bytes.len() <= VIEW_NOTIFY_PAYLOAD_BYTES)
                })
        }
        "output/create" => text(p, "name", 256, true, true),
        "output/append" => {
            key(p, "channelID")
                && text(p, "text", TEXT_BYTES, false, false)
                && p.contains_key("text")
        }
        "output/clear" | "output/show" | "output/dispose" => key(p, "channelID"),
        "progress/create" => text(p, "title", 256, true, true) && flag(p, "cancellable"),
        "progress/report" => {
            key(p, "progressID")
                && text(p, "message", 1024, false, true)
                && p.get("percentage").is_none_or(|v| {
                    v.as_f64()
                        .is_some_and(|n| n.is_finite() && (0.0..=100.0).contains(&n))
                })
        }
        "progress/end" => key(p, "progressID"),
        "statusBar/setItem" => {
            key(p, "id")
                && text(p, "text", 256, true, true)
                && text(p, "tooltip", 1024, false, true)
                && p.get("commandID")
                    .is_none_or(|v| v.as_str().is_some_and(is_command_id))
                && p.get("priority")
                    .is_none_or(|v| v.as_i64().is_some_and(|n| (-1000..=1000).contains(&n)))
        }
        "statusBar/removeItem" => key(p, "id"),
        "clipboard/readText" => true,
        "clipboard/writeText" => {
            p.contains_key("text") && text(p, "text", TEXT_BYTES, false, false)
        }
        "workspace/reveal" => p.get("resource").is_some_and(resource),
        "workspace/setDirectoryTypes" => directory_types_valid(p),
        "workspace/setDirectoryMarks" => directory_marks_valid(p),
        "browser/openExternal" => match (p.get("url"), p.get("resource")) {
            (Some(Value::String(url)), None) => !p.contains_key("unsaved") && http_address(url),
            (None, Some(value)) => {
                resource(value)
                    && p.get("unsaved").is_none_or(|v| {
                        matches!(v.as_str(), Some("openSavedFile" | "requireSaved"))
                    })
            }
            _ => false,
        },
        "network/request" => network_valid(p),
        "network/download" => download_valid(p),
        "themes/register" => p.get("themes").is_some_and(themes_valid),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(invalid())
    }
}

/// Themes registered at run time follow the rules of the ones a manifest
/// contributes.
fn themes_valid(themes: &Value) -> bool {
    themes.to_string().len() <= THEMES_BYTES
        && serde_json::from_value::<lithe_theme::Contributions>(json!({ "themes": themes }))
            .is_ok_and(|contributions| contributions.validate().is_ok())
}

fn directory_types_valid(p: &Map<String, Value>) -> bool {
    let Some(items) = p.get("types").and_then(Value::as_array) else {
        return false;
    };
    if items.len() > DIRECTORY_TYPES_LIMIT {
        return false;
    }
    let mut ids = BTreeSet::new();
    items.iter().all(|item| {
        let Ok(obj) = object(
            item,
            &[
                "id",
                "name",
                "tag",
                "icon",
                "color",
                "tintBg",
                "tintText",
                "inheritBg",
                "excludeIndexing",
                "readOnlyHint",
                "matchGlob",
            ],
        ) else {
            return false;
        };
        let valid_id = obj
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| is_plugin_directory_type_id(id) && ids.insert(id.to_owned()));
        let valid_icon = obj
            .get("icon")
            .and_then(Value::as_str)
            .is_some_and(|icon| DIRECTORY_TYPE_ICONS.contains(&icon));
        let valid_name = obj
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| !name.trim().is_empty());
        let valid_color = obj
            .get("color")
            .and_then(Value::as_str)
            .is_some_and(is_hex_color);
        valid_id
            && valid_name
            && text(obj, "name", 64, true, true)
            && text(obj, "tag", 24, false, true)
            && valid_icon
            && valid_color
            && flag(obj, "tintBg")
            && flag(obj, "tintText")
            && flag(obj, "inheritBg")
            && flag(obj, "excludeIndexing")
            && flag(obj, "readOnlyHint")
            && text(obj, "matchGlob", 256, false, true)
    })
}

fn directory_marks_valid(p: &Map<String, Value>) -> bool {
    let Some(items) = p.get("marks").and_then(Value::as_array) else {
        return false;
    };
    if items.len() > DIRECTORY_MARKS_LIMIT {
        return false;
    }
    let mut paths = BTreeSet::new();
    items.iter().all(|item| {
        let Ok(obj) = object(item, &["path", "role", "color"]) else {
            return false;
        };
        let valid_path = obj.get("path").and_then(Value::as_str).is_some_and(|raw| {
            !raw.is_empty()
                && raw.len() <= DIRECTORY_MARK_PATH_BYTES
                && !raw.starts_with('/')
                && !raw.ends_with('/')
                && !raw.contains(['\\', ':'])
                && !raw.chars().any(char::is_control)
                && raw
                    .split('/')
                    .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
                && paths.insert(raw.to_owned())
        });
        let valid_role = obj.get("role").and_then(Value::as_str).is_some_and(|role| {
            matches!(
                role,
                "plain"
                    | "sources"
                    | "tests"
                    | "resources"
                    | "testResources"
                    | "generated"
                    | "excluded"
                    | "package"
            ) || is_plugin_directory_type_id(role)
        });
        let valid_color = obj
            .get("color")
            .is_none_or(|v| v.as_str().is_some_and(is_hex_color));
        valid_path && valid_role && valid_color
    })
}

fn is_plugin_directory_type_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("plugin.") else {
        return false;
    };
    !rest.is_empty()
        && id.len() <= 64
        && rest.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

fn is_hex_color(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

fn http_address(address: &str) -> bool {
    address.len() <= 8192
        && !address.chars().any(char::is_control)
        && url::Url::parse(address).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

/// An HTTP(S) address a backend may contact, without credentials or fragment.
fn request_address_valid(p: &Map<String, Value>) -> bool {
    p.get("url")
        .and_then(Value::as_str)
        .filter(|address| http_address(address))
        .and_then(|address| url::Url::parse(address).ok())
        .is_some_and(|url| url.fragment().is_none())
}

/// Bounded request headers, none of which the HTTP transport owns.
fn request_headers_valid(p: &Map<String, Value>) -> bool {
    p.get("headers").is_none_or(|headers| {
        headers.as_object().is_some_and(|headers| {
            headers.len() <= 64
                && headers.iter().all(|(name, value)| {
                    !name.is_empty()
                        && name.len() <= 128
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
                        && !matches!(
                            name.to_ascii_lowercase().as_str(),
                            "host"
                                | "connection"
                                | "content-length"
                                | "transfer-encoding"
                                | "proxy-authorization"
                                | "proxy-connection"
                                | "upgrade"
                                | "trailer"
                                | "te"
                        )
                        && value.as_str().is_some_and(|v| {
                            v.len() <= 8192
                                && !v.chars().any(|c| c == '\r' || c == '\n' || c == '\0')
                        })
                })
        })
    })
}

fn network_valid(p: &Map<String, Value>) -> bool {
    let method = p.get("method").is_none_or(|v| {
        v.as_str().is_some_and(|s| {
            matches!(
                s,
                "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS"
            )
        })
    });
    request_address_valid(p)
        && method
        && request_headers_valid(p)
        && text(p, "body", TEXT_BYTES, false, false)
        && p.get("timeoutMilliseconds")
            .is_none_or(|v| v.as_u64().is_some_and(|n| (1..=30_000).contains(&n)))
        && p.get("maximumResponseBytes").is_none_or(|v| {
            v.as_u64()
                .is_some_and(|n| (1..=TEXT_BYTES as u64).contains(&n))
        })
}

/// A download writes one file below the plugin's own state directory, so its
/// path holds on every platform and never leaves that directory.
fn download_valid(p: &Map<String, Value>) -> bool {
    let bounded = |key: &str, limit: u64| {
        p.get(key)
            .is_none_or(|value| value.as_u64().is_some_and(|n| (1..=limit).contains(&n)))
    };
    request_address_valid(p)
        && request_headers_valid(p)
        && p.get("path").and_then(Value::as_str).is_some_and(|path| {
            path.len() <= DOWNLOAD_PATH_BYTES
                && !lithe_platform::paths::invalid_portable_relative_path(path)
                && path
                    .split('/')
                    .all(lithe_platform::names::is_portable_windows_component)
        })
        && bounded("timeoutMilliseconds", DOWNLOAD_TIMEOUT_MILLISECONDS)
        && bounded("maximumBytes", DOWNLOAD_BYTES)
        && p.get("sha256").is_none_or(|digest| {
            digest.as_str().is_some_and(|digest| {
                digest.len() == 64
                    && digest
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            })
        })
}

fn core_invalid() -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        "Invalid plugin workflow projection.",
    )
}
fn cut_tail(text: &str, limit: usize) -> &str {
    let mut start = text.len().saturating_sub(limit);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// Whether `params.viewID` names an entry of the manifest's `ui.<section>`.
fn declared_view<'a>(
    manifest: Option<&'a Value>,
    section: &str,
    params: &Value,
) -> Option<&'a Value> {
    let id = params.get("viewID")?.as_str()?;
    manifest?
        .pointer(&format!("/ui/{section}"))?
        .as_array()?
        .iter()
        .find(|entry| entry["id"].as_str() == Some(id))
}

/// Plans native requests, filters bounded quick-pick candidates, and splits one
/// output increment. No full output history crosses the application boundary.
pub fn command(payload: Value) -> Result<Value, CoreError> {
    let p = payload.as_object().ok_or_else(core_invalid)?;
    match p.get("operation").and_then(Value::as_str) {
        Some(
            "workspaceExecutionWait"
            | "workspaceOutputWindow"
            | "workspaceOutputPage"
            | "workspaceOutputFilter"
            | "workspaceBuildPage"
            | "workspaceQueryProject"
            | "workspaceDocumentCheck",
        ) => workspace::project(payload),
        Some("prepare") => {
            object(&payload, &["operation", "method", "params", "manifest"])
                .map_err(|_| core_invalid())?;
            let method = p
                .get("method")
                .and_then(Value::as_str)
                .ok_or_else(core_invalid)?;
            let mut params = p.get("params").cloned().ok_or_else(core_invalid)?;
            check_params(method, &params).map_err(|failure| {
                CoreError::new(ErrorCode::InvalidRequest, failure.message)
                    .with_details(failure.code)
            })?;
            let name = method.strip_prefix("lithe/host/").unwrap_or(method);
            if name == "statusBar/setItem" {
                if let Some(id) = params.get("commandID").and_then(Value::as_str) {
                    let declared = p
                        .get("manifest")
                        .and_then(|m| m.pointer("/ui/commands"))
                        .and_then(Value::as_array)
                        .is_some_and(|commands| {
                            commands.iter().any(|c| c["id"].as_str() == Some(id))
                        });
                    if !declared {
                        return Err(CoreError::new(
                            ErrorCode::InvalidRequest,
                            "The status command is not declared by this plugin.",
                        )
                        .with_details(codes::HOST_INVALID_PARAMS));
                    }
                }
            }
            // A view the plugin did not declare in its own manifest is refused
            // before the host sees the request, so no backend can open another
            // plugin's view or a window that is not a view at all.
            if matches!(name, "editor/openView" | "window/setViewBadge") {
                let Some(view) = declared_view(p.get("manifest"), "toolWindows", &params) else {
                    return Err(CoreError::new(
                        ErrorCode::InvalidRequest,
                        "The view is not a tool window declared by this plugin.",
                    )
                    .with_details(codes::HOST_INVALID_PARAMS));
                };
                // Only a process view learns the key, so tabs of any other
                // view would all show the same.
                if params.get("key").is_some() && view.get("processView").is_none() {
                    return Err(CoreError::new(
                        ErrorCode::InvalidRequest,
                        "Only a process view has a tab for each key.",
                    )
                    .with_details(codes::HOST_UNSUPPORTED_OPTION));
                }
            }
            // A tool window is shown in the window of a workspace, so it takes
            // that workspace's context; an application window takes none.
            if name == "window/showView" {
                let section = if params.get("context").is_some() {
                    "toolWindows"
                } else {
                    "windows"
                };
                if declared_view(p.get("manifest"), section, &params).is_none() {
                    return Err(CoreError::new(
                        ErrorCode::InvalidRequest,
                        "The view is neither a tool window this plugin declares, given with a context, nor a window it declares, given without one.",
                    )
                    .with_details(codes::HOST_INVALID_PARAMS));
                }
            }
            if matches!(
                name,
                "preview/openMarkdown" | "preview/openHTML" | "browser/openExternal"
            ) {
                if let Some(path) = params.pointer("/resource/path").and_then(Value::as_str) {
                    let extension = path
                        .rsplit('.')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let supported = if name == "preview/openMarkdown" {
                        matches!(extension.as_str(), "md" | "markdown" | "mdown")
                    } else {
                        matches!(extension.as_str(), "html" | "htm" | "xhtml")
                    };
                    if !supported {
                        return Err(CoreError::new(
                            ErrorCode::InvalidRequest,
                            "The resource does not support this preview kind.",
                        )
                        .with_details(codes::HOST_UNSUPPORTED_OPTION));
                    }
                }
                if name.starts_with("preview/") {
                    params
                        .as_object_mut()
                        .ok_or_else(core_invalid)?
                        .entry("presentation")
                        .or_insert(json!("editorAndPreview"));
                } else if params.get("resource").is_some() {
                    params
                        .as_object_mut()
                        .ok_or_else(core_invalid)?
                        .entry("unsaved")
                        .or_insert(json!("requireSaved"));
                }
            }
            if method.ends_with("network/request") {
                let map = params.as_object_mut().ok_or_else(core_invalid)?;
                map.entry("method").or_insert(json!("GET"));
                map.entry("headers").or_insert(json!({}));
                map.entry("timeoutMilliseconds").or_insert(json!(30_000));
                map.entry("maximumResponseBytes")
                    .or_insert(json!(TEXT_BYTES));
            }
            if name == "network/download" {
                let map = params.as_object_mut().ok_or_else(core_invalid)?;
                map.entry("headers").or_insert(json!({}));
                map.entry("timeoutMilliseconds")
                    .or_insert(json!(DOWNLOAD_DEFAULT_TIMEOUT_MILLISECONDS));
                map.entry("maximumBytes")
                    .or_insert(json!(DOWNLOAD_DEFAULT_BYTES));
            }
            Ok(
                json!({"params":params,"limits":{"textBytes":TEXT_BYTES,"httpHeaderBytes":HTTP_HEADER_BYTES,"outputLines":OUTPUT_LINES,"outputBytes":OUTPUT_BYTES,"resources":RESOURCE_LIMIT}}),
            )
        }
        Some("quickPick") => {
            object(&payload, &["operation", "items", "query"]).map_err(|_| core_invalid())?;
            let items = p
                .get("items")
                .and_then(Value::as_array)
                .filter(|v| v.len() <= 1000)
                .ok_or_else(core_invalid)?;
            let query = p
                .get("query")
                .and_then(Value::as_str)
                .filter(|q| q.len() <= 1024)
                .ok_or_else(core_invalid)?
                .to_lowercase();
            let words: Vec<_> = query.split_whitespace().collect();
            let indices: Vec<_> = items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    let search = ["label", "description", "detail"]
                        .iter()
                        .filter_map(|k| item.get(*k).and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_lowercase();
                    words
                        .iter()
                        .all(|word| search.contains(word))
                        .then_some(index)
                })
                .collect();
            Ok(json!({"indices":indices}))
        }
        Some("status") => {
            object(&payload, &["operation", "items"]).map_err(|_| core_invalid())?;
            let items = p
                .get("items")
                .and_then(Value::as_array)
                .filter(|items| items.len() <= RESOURCE_LIMIT * 16)
                .ok_or_else(core_invalid)?;
            let mut order = Vec::new();
            for (index, item) in items.iter().enumerate() {
                let item = object(item, &["id", "priority"]).map_err(|_| core_invalid())?;
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| id.len() <= 512)
                    .ok_or_else(core_invalid)?;
                let priority = item
                    .get("priority")
                    .and_then(Value::as_i64)
                    .filter(|n| (-1000..=1000).contains(n))
                    .ok_or_else(core_invalid)?;
                order.push((index, priority, id));
            }
            order.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(b.2)));
            Ok(json!({"ids":order.into_iter().map(|(_,_,id)|id).collect::<Vec<_>>()}))
        }
        Some("input") => {
            object(&payload, &["operation", "pick", "value"]).map_err(|_| core_invalid())?;
            let pick = p
                .get("pick")
                .and_then(Value::as_bool)
                .ok_or_else(core_invalid)?;
            let value = p
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(core_invalid)?;
            let valid = value.len() <= if pick { 1024 } else { 16 * 1024 }
                && !value.chars().any(char::is_control);
            Ok(json!({"valid":valid}))
        }
        Some("treePage") => {
            object(
                &payload,
                &[
                    "operation",
                    "cursor",
                    "lastCursor",
                    "count",
                    "lastCount",
                    "rows",
                    "lastVisible",
                ],
            )
            .map_err(|_| core_invalid())?;
            let cursor = p
                .get("cursor")
                .and_then(Value::as_str)
                .filter(|s| s.len() <= 256)
                .ok_or_else(core_invalid)?;
            let last = p
                .get("lastCursor")
                .and_then(Value::as_str)
                .filter(|s| s.len() <= 256)
                .ok_or_else(core_invalid)?;
            let number = |key| {
                p.get(key)
                    .and_then(Value::as_u64)
                    .filter(|n| *n <= 2000)
                    .ok_or_else(core_invalid)
            };
            let count = number("count")?;
            let previous = number("lastCount")?;
            let visible = number("lastVisible")?;
            let rows = number("rows")?;
            // A page advances the cursor and grows the retained range. A plugin
            // replaces its full loaded range or patches it; the host never merges pages.
            Ok(
                json!({"load":!cursor.is_empty() && cursor!=last && (last.is_empty() || count>previous) && rows>0 && visible>=rows.saturating_sub(8)}),
            )
        }
        Some("output") => {
            object(&payload, &["operation", "open", "text"]).map_err(|_| core_invalid())?;
            let open = p
                .get("open")
                .and_then(Value::as_str)
                .filter(|s| s.len() <= OUTPUT_LINE_BYTES)
                .ok_or_else(core_invalid)?;
            let text = p
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| s.len() <= TEXT_BYTES)
                .ok_or_else(core_invalid)?;
            let joined = format!("{open}{text}");
            let mut lines: Vec<&str> = joined.split('\n').collect();
            let last = lines.pop().unwrap_or_default();
            let lines: Vec<_> = lines
                .into_iter()
                .map(|line| cut_tail(line.trim_end_matches('\r'), OUTPUT_LINE_BYTES))
                .collect();
            Ok(
                json!({"lines":lines,"open":cut_tail(last,OUTPUT_LINE_BYTES),"maxLines":OUTPUT_LINES,"maxBytes":OUTPUT_BYTES}),
            )
        }
        _ => Err(core_invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{host_request, HostRoute, AI_GENERATE, VIEWS_NOTIFY};

    #[test]
    fn workspace_actions_keep_host_decisions_and_targets_separate() {
        let context = json!({"contextID":"w1","generation":1});
        let prefix = "//server/share/";
        let path = format!(
            "{prefix}{}",
            "x".repeat(OPEN_FOLDER_PATH_BYTES - prefix.len())
        );
        assert!(check_params(
            "workspace/openFolder",
            &json!({"context":context,"path":path})
        )
        .is_ok());
        for target in ["settings", "plugin", "marketplace"] {
            assert!(check_params(
                "window/openSettings",
                &json!({"context":context,"target":target})
            )
            .is_ok());
        }
        for (method, params) in [
            (
                "workspace/requestTrust",
                json!({"context":context,"confirmed":true}),
            ),
            (
                "workspace/requestTrust",
                json!({"context":{"contextID":"w1","generation":0}}),
            ),
            (
                "workspace/openFolder",
                json!({"context":context,"path":"//example/\n"}),
            ),
            (
                "workspace/openFolder",
                json!({"context":context,"path":format!("//{}", "x".repeat(OPEN_FOLDER_PATH_BYTES))}),
            ),
            (
                "editor/showWorkspaceChanges",
                json!({"context":context,"path":"notes"}),
            ),
            (
                "window/openSettings",
                json!({"context":context,"target":"plugin","pluginID":"bad/id"}),
            ),
            (
                "window/openSettings",
                json!({"context":context,"target":"settings","pluginID":"dev.lithe.test.notes"}),
            ),
            (
                "window/setViewBadge",
                json!({"context":context,"viewID":"panel","target":"toolWindow","key":"tab","visible":true}),
            ),
        ] {
            assert!(check_params(method, &params).is_err(), "{method}: {params}");
        }
        let badge = json!({"context":context,"viewID":"panel","target":"editorTab","key":"tab","visible":true});
        for view in [json!({"id":"other"}), json!({"id":"panel","text":"Notes"})] {
            assert!(command(json!({"operation":"prepare","method":"window/setViewBadge","params":badge,"manifest":{"ui":{"toolWindows":[view]}}})).is_err());
        }
    }

    #[test]
    fn grants_are_individual_and_workflow_params_are_strict() {
        let method = "lithe/host/window/showInputBox";
        let context = json!({"contextID":"context-1","generation":1});
        let params = json!({"context":context,"password":true});
        assert_eq!(
            host_request(
                method,
                Some(&params),
                Some(0),
                &["window".to_string()].into_iter().collect()
            )
            .unwrap_err()
            .code,
            codes::HOST_PERMISSION_DENIED
        );
        let grants = [method.to_string()].into_iter().collect();
        assert_eq!(
            host_request(method, Some(&params), Some(0), &grants).unwrap(),
            HostRoute::Forward("window")
        );
        let mut unknown = params.clone();
        unknown["secret"] = json!("hidden");
        assert_eq!(
            check_params(method, &unknown).unwrap_err().code,
            codes::HOST_UNSUPPORTED_OPTION
        );
        let mut seeded = params;
        seeded["value"] = json!("do not reveal stored secrets");
        assert!(check_params(method, &seeded).is_err());
    }

    #[test]
    fn managed_http_rejects_unsafe_headers_urls_and_budgets() {
        let base = json!({"context":{"contextID":"c","generation":1},"url":"https://example.test/query","method":"POST","headers":{"Authorization":"credential","Content-Type":"application/json"},"body":"{}"});
        assert!(check_params("network/request", &base).is_ok());
        for patch in [
            json!({"url":"file:///etc/hosts"}),
            json!({"url":"https://user:secret@example.test"}),
            json!({"headers":{"Host":"other.test"}}),
            json!({"headers":{"X-Test":"bad\r\nheader"}}),
            json!({"maximumResponseBytes":TEXT_BYTES+1}),
            json!({"timeoutMilliseconds":30001}),
        ] {
            let mut value = base.clone();
            value
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            assert!(check_params("network/request", &value).is_err());
        }
        let planned =
            command(json!({"operation":"prepare","method":"network/request","params":base}))
                .unwrap();
        assert_eq!(planned["params"]["maximumResponseBytes"], TEXT_BYTES);
    }

    #[test]
    fn registered_themes_follow_the_manifest_rules() {
        let context = json!({"contextID":"c","generation":1});
        let theme = json!({"version":1,"id":"dusk","name":"Dusk","type":"dark","colors":{"ui.primary":"#AADDEE"}});
        let check = |themes: Value| {
            check_params(
                "themes/register",
                &json!({"context": context, "themes": themes}),
            )
            .is_ok()
        };
        assert!(check(json!([theme])));
        for themes in [
            json!([]),
            json!(theme),
            json!([theme, theme]),
            json!([{"version":1,"id":"dusk","name":"Dusk","type":"sepia"}]),
            json!([{"version":1,"id":"dusk","name":"Dusk","type":"dark","extends":"custom:mine"}]),
            json!(vec![theme.clone(); 17]),
        ] {
            assert!(!check(themes.clone()), "{themes}");
        }
        assert!(check_params("themes/register", &json!({"themes": [theme]})).is_err());
    }

    #[test]
    fn downloads_stay_below_the_state_directory_and_within_their_bounds() {
        let base = json!({"context":{"contextID":"c","generation":1},"url":"https://example.test/tool.zip","path":"downloads/tool.zip"});
        assert!(check_params("network/download", &base).is_ok());
        for patch in [
            json!({"url":"ftp://example.test/tool.zip"}),
            json!({"path":""}),
            json!({"path":"../tool.zip"}),
            json!({"path":"/tmp/tool.zip"}),
            json!({"path":"C:/tool.zip"}),
            json!({"path":"downloads/nul"}),
            json!({"headers":{"Host":"other.test"}}),
            json!({"timeoutMilliseconds":DOWNLOAD_TIMEOUT_MILLISECONDS+1}),
            json!({"maximumBytes":0}),
            json!({"maximumBytes":DOWNLOAD_BYTES+1}),
            json!({"sha256":"ABC"}),
        ] {
            let mut value = base.clone();
            value
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            assert!(check_params("network/download", &value).is_err(), "{patch}");
        }
        let planned =
            command(json!({"operation":"prepare","method":"network/download","params":base}))
                .unwrap();
        assert_eq!(planned["params"]["maximumBytes"], DOWNLOAD_DEFAULT_BYTES);
        assert_eq!(
            planned["params"]["timeoutMilliseconds"],
            DOWNLOAD_DEFAULT_TIMEOUT_MILLISECONDS
        );
    }

    #[test]
    fn projections_keep_search_order_and_bound_unfinished_output() {
        let filtered = command(json!({"operation":"quickPick","items":[{"label":"Alpha","detail":"Rust"},{"label":"Beta","description":"Rust"},{"label":"Gamma"}],"query":"rust beta"})).unwrap();
        assert_eq!(filtered["indices"], json!([1]));
        assert_eq!(command(json!({"operation":"status","items":[{"id":"b","priority":2},{"id":"a","priority":2},{"id":"c","priority":3}]})).unwrap()["ids"],json!(["c","a","b"]));
        assert_eq!(command(json!({"operation":"treePage","cursor":"next","lastCursor":"previous","count":20,"lastCount":20,"rows":20,"lastVisible":19})).unwrap()["load"],false);
        assert_eq!(
            command(json!({"operation":"input","pick":false,"value":"a\nb"})).unwrap()["valid"],
            false
        );
        let result = command(json!({"operation":"output","open":"first","text":format!(" second\n{}", "字".repeat(20_000))})).unwrap();
        assert_eq!(result["lines"], json!(["first second"]));
        assert!(result["open"].as_str().unwrap().len() <= OUTPUT_LINE_BYTES);
    }

    #[test]
    fn native_plans_check_preview_type_and_own_command_before_side_effects() {
        let context = json!({"contextID":"workspace","generation":1});
        let preview = json!({"operation":"prepare","method":"preview/openHTML","params":{
            "context":context,"resource":{"rootID":"root","path":"notes.txt"}}});
        assert!(command(preview.clone()).is_err());
        let mut valid = preview;
        valid["params"]["resource"]["path"] = json!("page.HTML");
        assert_eq!(
            command(valid).unwrap()["params"]["presentation"],
            "editorAndPreview"
        );
        let mut browser = json!({"operation":"prepare","method":"browser/openExternal","params":{
            "context":context,"resource":{"rootID":"root","path":"page.html"}}});
        assert_eq!(
            command(browser.clone()).unwrap()["params"]["unsaved"],
            "requireSaved"
        );
        browser["params"]["unsaved"] = json!("openSavedFile");
        assert_eq!(
            command(browser).unwrap()["params"]["unsaved"],
            "openSavedFile"
        );
        let mut status = json!({"operation":"prepare","method":"statusBar/setItem","params":{
            "context":context,"id":"state","text":"Ready","commandID":"run"},
            "manifest":{"ui":{"commands":[{"id":"other"}]}}});
        assert!(command(status.clone()).is_err());
        status["manifest"]["ui"]["commands"][0]["id"] = json!("run");
        assert!(command(status).is_ok());

        let valid_types = json!({
            "operation": "prepare",
            "method": "workspace/setDirectoryTypes",
            "params": {
                "context": context,
                "types": [{
                    "id": "plugin.migrations",
                    "name": "SQL Migrations",
                    "tag": "migrations",
                    "icon": "database",
                    "color": "#0d9488",
                    "tintBg": true
                }]
            }
        });
        assert!(command(valid_types).is_ok());

        let invalid_type_id = json!({
            "operation": "prepare",
            "method": "workspace/setDirectoryTypes",
            "params": {
                "context": context,
                "types": [{
                    "id": "custom.notallowed",
                    "name": "Bad",
                    "icon": "folder",
                    "color": "#0d9488"
                }]
            }
        });
        assert!(command(invalid_type_id).is_err());

        let valid_marks = json!({
            "operation": "prepare",
            "method": "workspace/setDirectoryMarks",
            "params": {
                "context": context,
                "marks": [
                    {"path": "db/migrations", "role": "plugin.migrations"},
                    {"path": "src/main", "role": "sources", "color": "#3b82f6"},
                    {"path": "src/main/java/com/example", "role": "package"}
                ]
            }
        });
        assert!(command(valid_marks).is_ok());

        let invalid_mark_path = json!({
            "operation": "prepare",
            "method": "workspace/setDirectoryMarks",
            "params": {
                "context": context,
                "marks": [{"path": "../escape", "role": "sources"}]
            }
        });
        assert!(command(invalid_mark_path).is_err());

        // The resolver draws `module` as a plain folder and refuses blank names and
        // Windows drive separators, so the host must never store them.
        for (field, value) in [("icon", json!("module")), ("name", json!("   "))] {
            let mut item = json!({"id":"plugin.x","name":"X","icon":"folder","color":"#0d9488"});
            item[field] = value;
            let request = json!({"operation":"prepare","method":"workspace/setDirectoryTypes",
                "params":{"context":context,"types":[item]}});
            assert!(command(request).is_err(), "{field}");
        }
        let drive_path = json!({"operation":"prepare","method":"workspace/setDirectoryMarks",
            "params":{"context":context,"marks":[{"path":"c:/x","role":"sources"}]}});
        assert!(command(drive_path).is_err());
    }

    #[test]
    fn editor_open_view_requires_a_declared_tool_window_of_this_plugin() {
        let context = json!({"contextID":"workspace","generation":1});
        let manifest = json!({"ui":{"toolWindows":[{"id":"com.example.notes.panel"}]}});
        let request = |params: Value, manifest: &Value| {
            command(json!({"operation":"prepare","method":"editor/openView",
                "params":params,"manifest":manifest.clone()}))
        };
        let valid = json!({"context":context,"viewID":"com.example.notes.panel","title":"Notes"});
        assert_eq!(request(valid.clone(), &manifest).unwrap()["params"], valid);
        // Another plugin's view, an undeclared ID and a missing manifest are
        // all refused before the host sees the request.
        for view in ["com.example.other.panel", "com.example.notes"] {
            let mut foreign = valid.clone();
            foreign["viewID"] = json!(view);
            assert_eq!(
                request(foreign, &manifest).unwrap_err().details.as_deref(),
                Some(codes::HOST_INVALID_PARAMS),
                "{view}"
            );
        }
        let empty = json!({});
        assert!(request(valid.clone(), &empty).is_err());
        // The declared window must be a tool window entry, not a command ID.
        let commands_only = json!({"ui":{"commands":[{"id":"com.example.notes.panel"}]}});
        assert!(request(valid.clone(), &commands_only).is_err());
        // A title is optional, single-line and bounded like other titles.
        let mut long_title = valid.clone();
        long_title["title"] = json!("t".repeat(OPEN_VIEW_TITLE_BYTES + 1));
        assert!(request(long_title, &manifest).is_err());
        let mut multiline = valid.clone();
        multiline["title"] = json!("Notes\nsecond line");
        assert!(request(multiline, &manifest).is_err());
        // Unknown fields keep the distinct unsupported-option error.
        let mut unknown = valid;
        unknown["view"] = json!("panel");
        assert_eq!(
            request(unknown, &manifest).unwrap_err().details.as_deref(),
            Some(codes::HOST_UNSUPPORTED_OPTION)
        );
    }

    #[test]
    fn editor_open_view_takes_a_key_only_for_a_process_view() {
        let request = |view: &str, key: Value| {
            command(json!({"operation":"prepare","method":"editor/openView",
                "params":{"context":{"contextID":"workspace","generation":1},"viewID":view,"key":key},
                "manifest":{"ui":{"toolWindows":[
                    {"id":"com.example.db.table","processView":{"function":"table.open","protocol":1}},
                    {"id":"com.example.db.panel","view":{"function":"panel.view"}}]}}}))
        };
        let refusal = |view: &str, key: Value| request(view, key).unwrap_err().details;
        assert_eq!(
            request("com.example.db.table", json!("orders")).unwrap()["params"]["key"],
            "orders"
        );
        assert_eq!(
            refusal("com.example.db.panel", json!("orders")).as_deref(),
            Some(codes::HOST_UNSUPPORTED_OPTION)
        );
        for key in [json!(""), json!("a b"), json!("k".repeat(129)), json!(1)] {
            assert_eq!(
                refusal("com.example.db.table", key.clone()).as_deref(),
                Some(codes::HOST_INVALID_PARAMS),
                "{key}"
            );
        }
    }

    #[test]
    fn show_view_names_a_window_of_this_plugin_and_a_context_only_for_a_tool_window() {
        let context = json!({"contextID":"workspace","generation":1});
        let manifest = json!({"ui":{
            "toolWindows":[{"id":"com.example.notes.panel"}],
            "windows":[{"id":"com.example.notes.manager"}]
        }});
        let request = |params: Value| {
            command(json!({"operation":"prepare","method":"window/showView",
                "params":params,"manifest":manifest.clone()}))
        };
        for valid in [
            json!({"viewID":"com.example.notes.panel","context":context}),
            json!({"viewID":"com.example.notes.manager"}),
        ] {
            assert_eq!(request(valid.clone()).unwrap()["params"], valid);
        }
        for (invalid, code) in [
            // The workspace of a tool window is never guessed, and an
            // application window has none.
            (
                json!({"viewID":"com.example.notes.panel"}),
                codes::HOST_INVALID_PARAMS,
            ),
            (
                json!({"viewID":"com.example.notes.manager","context":context}),
                codes::HOST_INVALID_PARAMS,
            ),
            (
                json!({"viewID":"com.example.other.manager"}),
                codes::HOST_INVALID_PARAMS,
            ),
            (json!({}), codes::HOST_INVALID_PARAMS),
            (
                json!({"viewID":"com.example.notes.panel","context":"workspace"}),
                codes::HOST_INVALID_PARAMS,
            ),
            (
                json!({"viewID":"com.example.notes.manager","title":"Notes"}),
                codes::HOST_UNSUPPORTED_OPTION,
            ),
        ] {
            assert_eq!(
                request(invalid.clone()).unwrap_err().details.as_deref(),
                Some(code),
                "{invalid}"
            );
        }
        // Every other method still needs a context.
        assert!(check_params("views/refresh", &json!({"instance":"1"})).is_err());
    }

    #[test]
    fn ai_generate_requires_a_bounded_prompt_and_an_optional_system_instruction() {
        let context = json!({"contextID":"workspace","generation":1});
        let method = "ai/generate";
        let grants = [AI_GENERATE.to_owned()].into_iter().collect();
        let valid =
            json!({"context":context,"prompt":"Summarize the selection.","system":"Be brief."});
        assert_eq!(
            host_request(AI_GENERATE, Some(&valid), Some(0), &grants).unwrap(),
            HostRoute::Forward("ai")
        );
        // The system instruction is optional; a prompt may span lines.
        let prompt_only = json!({"context":context,"prompt":"one\ntwo"});
        assert!(check_params(method, &prompt_only).is_ok());
        for invalid in [
            json!({"context":context}),
            json!({"context":context,"prompt":""}),
            json!({"context":context,"prompt":"p".repeat(AI_GENERATE_PROMPT_BYTES + 1)}),
            json!({"context":context,"prompt":"p","system":"s".repeat(AI_GENERATE_SYSTEM_BYTES + 1)}),
            json!({"context":context,"prompt":"p","model":"other"}),
            json!({"prompt":"p"}),
        ] {
            assert!(check_params(method, &invalid).is_err(), "{invalid}");
        }
        assert!(check_params(
            method,
            &json!({"context":context,"prompt":"p".repeat(AI_GENERATE_PROMPT_BYTES),"system":"s".repeat(AI_GENERATE_SYSTEM_BYTES)})
        )
        .is_ok());
        // The permission is its own grant, not part of an aggregate service.
        assert_eq!(
            host_request(AI_GENERATE, Some(&valid), Some(0), &BTreeSet::new())
                .unwrap_err()
                .code,
            codes::HOST_PERMISSION_DENIED
        );
    }

    #[test]
    fn views_notify_validates_topic_optional_context_and_bounded_payload() {
        let context = json!({"contextID":"workspace","generation":1});
        let grants = [VIEWS_NOTIFY.to_owned()].into_iter().collect();
        let global = json!({"topic":"account.changed","payload":{"revision":2}});
        let scoped = json!({"context":context,"topic":"preferences"});
        for valid in [&global, &scoped] {
            assert_eq!(
                host_request(VIEWS_NOTIFY, Some(valid), Some(0), &grants).unwrap(),
                HostRoute::Forward("views")
            );
            assert_eq!(
                command(json!({"operation":"prepare","method":"views/notify","params":valid}))
                    .unwrap()["params"],
                *valid
            );
        }
        // Compact payload at the exact 4 KiB budget passes; one byte more fails.
        let exact = json!({"topic":"sync","payload":"a".repeat(VIEW_NOTIFY_PAYLOAD_BYTES - 2)});
        assert!(check_params("views/notify", &exact).is_ok());
        let oversized = json!({"topic":"sync","payload":"a".repeat(VIEW_NOTIFY_PAYLOAD_BYTES - 1)});
        assert_eq!(
            check_params("views/notify", &oversized).unwrap_err().code,
            codes::HOST_INVALID_PARAMS
        );
        for (invalid, code) in [
            (json!({}), codes::HOST_INVALID_PARAMS),
            (json!({"topic":""}), codes::HOST_INVALID_PARAMS),
            (json!({"topic":"has space"}), codes::HOST_INVALID_PARAMS),
            (json!({"topic":"a".repeat(129)}), codes::HOST_INVALID_PARAMS),
            (
                json!({"topic":"account","payload":null}),
                codes::HOST_INVALID_PARAMS,
            ),
            (
                json!({"topic":"account","context":"workspace"}),
                codes::HOST_INVALID_PARAMS,
            ),
            (
                json!({"topic":"account","instance":"v1"}),
                codes::HOST_UNSUPPORTED_OPTION,
            ),
        ] {
            assert_eq!(
                check_params("views/notify", &invalid).unwrap_err().code,
                code,
                "{invalid}"
            );
        }
        // views/refresh grant does not authorize views/notify.
        let refresh_only = ["lithe/host/views/refresh".to_owned()]
            .into_iter()
            .collect();
        assert_eq!(
            host_request(VIEWS_NOTIFY, Some(&global), Some(0), &refresh_only)
                .unwrap_err()
                .code,
            codes::HOST_PERMISSION_DENIED
        );
    }

    #[test]
    fn workflow_fixture_covers_projection_and_paging_boundaries() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/plugins/workflow-v1.json"))
                .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            assert_eq!(
                command(case["request"].clone()).unwrap(),
                case["result"],
                "{}",
                case["name"]
            );
        }
    }
}
