//! Parameter checks of host methods and the context and caller Core attaches.

use super::*;

/// A UI command ID as the manifest schema spells it: `[a-z0-9.-]+`.
pub(crate) fn is_command_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_FUNCTION_ID_BYTES
        && value.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '.' | '-')
        })
}

/// A field that, when present, must be a boolean; absent is allowed.
fn optional_bool(params: &serde_json::Map<String, Value>, key: &str) -> bool {
    params.get(key).is_none_or(Value::is_boolean)
}

pub(crate) fn check_host_params(
    rule: HostParams,
    params: Option<&Value>,
) -> Result<(), HostRequestRefusal> {
    let invalid = |message| HostRequestRefusal {
        rpc_code: -32602,
        code: codes::HOST_INVALID_PARAMS,
        message,
        details: None,
    };
    let empty = serde_json::Map::new();
    let params = match params {
        None | Some(Value::Null) if rule == HostParams::Empty => &empty,
        Some(Value::Object(params)) => params,
        _ => return Err(invalid("Params must be an object.")),
    };
    let allowed: &[&str] = match rule {
        HostParams::Workflow | HostParams::WorkspaceService => {
            return Err(invalid("Validation requires a method."))
        }
        HostParams::Empty => &[],
        HostParams::Credential { with_secret: true } => &["key", "secret"],
        HostParams::Credential { with_secret: false } => &["key"],
        HostParams::Subscription => &["subscriptionID"],
        HostParams::Context => &["context"],
        HostParams::HostPaths => &["context", "rootIDs"],
        HostParams::BuildConfiguration { watch: false } => &["context", "buildSystemID", "root"],
        HostParams::BuildConfiguration { watch: true } => &["context", "files"],
        HostParams::Tests { results: false } => &[
            "context",
            "buildSystemID",
            "root",
            "project",
            "target",
            "suite",
            "case",
            "onFinish",
            "runner",
            "data",
            "filters",
        ],
        HostParams::Tests { results: true } => &["context", "runID", "offset"],
        HostParams::FunctionProviders => &["functionID"],
        HostParams::FunctionInvoke => &[
            "pluginID",
            "functionID",
            "context",
            "params",
            "timeoutMilliseconds",
            "parentOperationID",
        ],
        HostParams::ChannelPeers => &["point"],
        HostParams::ChannelOpen => &["pluginID", "point"],
        HostParams::Channel { with_text: false } => &["channelID"],
        HostParams::Channel { with_text: true } => &["channelID", "text"],
        HostParams::ToolResolve => &["context", "tool"],
        HostParams::KeymapSnapshot { chunk: false } => &["snapshotID", "providerID"],
        HostParams::RecentProjectsEdit => &["operations", "dryRun"],
        HostParams::RecentProjectsSetCapacity => &["capacity", "dryRun"],
        HostParams::KeymapSnapshot { chunk: true } => &[
            "snapshotID",
            "providerID",
            "fileID",
            "offset",
            "maximumBytes",
        ],
        HostParams::LanguageServerRequest => &[
            "context",
            "serverID",
            "method",
            "params",
            "timeoutMilliseconds",
        ],
        HostParams::LanguageServerNotify => &["context", "serverID", "method", "params"],
        HostParams::LanguageServerStatus => {
            &["context", "serverID", "state", "message", "percentage"]
        }
        HostParams::ContentProvider => &["context", "scheme", "function"],
        HostParams::DocumentSnapshot => &["context", "documentID", "offset", "expectedVersion"],
        HostParams::DocumentSave => &["context", "documentID", "expectedVersion"],
        HostParams::DocumentSaveAs => &["context", "documentID", "target"],
        HostParams::DocumentClose | HostParams::DocumentWatch => &["context", "documentID"],
        HostParams::WorkspaceCreate => &["context", "resource", "kind", "text", "linkTarget"],
        HostParams::WorkspaceMove => &["context", "resource", "target"],
        HostParams::WorkspaceTrash | HostParams::WorkspaceStat => &["context", "resource"],
        HostParams::WorkspaceReadDirectory => &["context", "resource", "cursor", "limit"],
        HostParams::WorkspaceReadFile => &["context", "resource", "maximumBytes"],
        HostParams::WorkspaceWatch => &["context", "resource", "recursive"],
        HostParams::WorkspaceFindFiles => &[
            "context", "resource", "query", "fileMask", "cursor", "limit",
        ],
        HostParams::WorkspaceFindText => &[
            "context",
            "resource",
            "pattern",
            "fileMask",
            "caseSensitive",
            "wholeWords",
            "regularExpression",
            "cursor",
            "limit",
        ],
        HostParams::WorkspaceSearchProvider => {
            &["context", "id", "title", "function", "icon", "includeInAll"]
        }
        HostParams::RunEnsureConfiguration => &[
            "context",
            "buildSystemID",
            "type",
            "name",
            "cwd",
            "values",
            "matchFields",
            "select",
            "start",
        ],
        HostParams::Object => {
            return match params.get("context") {
                Some(context) if !is_context_reference(context) => {
                    Err(invalid(CONTEXT_REFERENCE_MESSAGE))
                }
                _ => Ok(()),
            };
        }
    };
    if let Some(option) = params.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(HostRequestRefusal {
            rpc_code: host_rpc_code(codes::HOST_UNSUPPORTED_OPTION),
            code: codes::HOST_UNSUPPORTED_OPTION,
            message: "Params name an option this host does not support.",
            details: Some(json!({ "option": option })),
        });
    }
    match rule {
        HostParams::Credential { with_secret } => {
            if !params
                .get("key")
                .and_then(Value::as_str)
                .is_some_and(is_credential_key)
            {
                return Err(invalid(
                    "A credential key is 1-128 ASCII letters, digits, '.', '_', ':' or '-'.",
                ));
            }
            if with_secret
                && params
                    .get("secret")
                    .and_then(Value::as_str)
                    .is_none_or(|secret| secret.len() > MAX_CREDENTIAL_SECRET_BYTES)
            {
                return Err(invalid("A secret is a string of at most 16 KiB."));
            }
        }
        HostParams::Subscription => {
            if !params
                .get("subscriptionID")
                .and_then(Value::as_str)
                .is_some_and(is_credential_key)
            {
                return Err(invalid(
                    "A subscription ID is 1-128 ASCII letters, digits, '.', '_', ':' or '-'.",
                ));
            }
        }
        HostParams::Context => {
            if !params.get("context").is_some_and(is_context_reference) {
                return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
            }
        }
        HostParams::HostPaths => {
            if !params.get("context").is_some_and(is_context_reference) {
                return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
            }
            if let Some(root_ids) = params.get("rootIDs") {
                let root_ids = root_ids
                    .as_array()
                    .filter(|ids| !ids.is_empty() && ids.len() <= MAX_HOST_PATH_ROOTS);
                let mut seen = BTreeSet::new();
                if !root_ids.is_some_and(|ids| {
                    ids.iter().all(|id| {
                        id.as_str()
                            .is_some_and(|id| is_credential_key(id) && seen.insert(id))
                    })
                }) {
                    return Err(invalid(
                        "`rootIDs` is 1-256 distinct root IDs of 1-128 ASCII letters, digits, '.', '_', ':' or '-'.",
                    ));
                }
            }
        }
        HostParams::Tests { results } => {
            if !params.get("context").is_some_and(is_context_reference) {
                return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
            }
            if results {
                if !params
                    .get("runID")
                    .and_then(Value::as_str)
                    .is_some_and(is_credential_key)
                    || params
                        .get("offset")
                        .is_some_and(|v| v.as_u64().is_none_or(|n| n > 10000))
                {
                    return Err(invalid("Expected a run ID and an optional result offset."));
                }
            } else {
                let text = |key: &str| {
                    params.get(key).and_then(Value::as_str).is_some_and(|s| {
                        !s.is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control)
                    })
                };
                if !params
                    .get("onFinish")
                    .and_then(Value::as_str)
                    .is_some_and(is_function_id)
                    || ["project", "target", "suite", "case"]
                        .iter()
                        .any(|key| params.contains_key(*key) && !text(key))
                    || (params.contains_key("target") && !params.contains_key("project"))
                {
                    return Err(invalid(
                        "Expected a build instance, exact selectors and a completion function.",
                    ));
                }
                if let Some(runner) = params.get("runner") {
                    let valid_filters = params.get("filters").is_none_or(|value| {
                        value.as_array().is_some_and(|filters| {
                            let mut seen = BTreeSet::new();
                            filters.len() <= 2
                                && filters.iter().all(|filter| {
                                    matches!(filter.as_str(), Some("suite" | "case"))
                                        && seen.insert(filter.as_str())
                                })
                        })
                    });
                    if !runner.as_str().is_some_and(is_function_id)
                        || ["root", "buildSystemID", "target"]
                            .iter()
                            .any(|key| params.contains_key(*key))
                        || !valid_filters
                        || params
                            .get("data")
                            .is_some_and(|v| v.to_string().len() > 65536)
                    {
                        return Err(invalid("Invalid test runner, filters or rerun data."));
                    }
                } else if !text("buildSystemID")
                    || !text("root")
                    || params.contains_key("data")
                    || params.contains_key("filters")
                {
                    return Err(invalid(
                        "Expected a declared build instance or a registered runner.",
                    ));
                }
            }
        }
        HostParams::BuildConfiguration { watch } => {
            if !params.get("context").is_some_and(is_context_reference) {
                return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
            }
            if watch {
                if !params
                    .get("files")
                    .and_then(Value::as_array)
                    .is_some_and(|files| {
                        files.len() <= 4
                            && files.iter().all(|file| {
                                file.as_str()
                                    .is_some_and(|file| !file.is_empty() && file.len() <= 4096)
                            })
                    })
                {
                    return Err(invalid(
                        "Files must be an array of at most four paths of up to 4096 bytes.",
                    ));
                }
            } else if !params
                .get("buildSystemID")
                .and_then(Value::as_str)
                .is_some_and(|id| {
                    !id.is_empty()
                        && id.len() <= 64
                        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
                || !params
                    .get("root")
                    .and_then(Value::as_str)
                    .is_some_and(|root| !root.is_empty() && root.chars().count() <= 1024)
            {
                return Err(invalid(
                    "The build system ID and workspace-relative root are required.",
                ));
            }
        }
        HostParams::FunctionProviders => {
            if !params
                .get("functionID")
                .and_then(Value::as_str)
                .is_some_and(is_function_id)
            {
                return Err(invalid(FUNCTION_ID_MESSAGE));
            }
        }
        HostParams::FunctionInvoke => check_function_invoke_params(params)?,
        HostParams::ChannelPeers => {
            if !names_extension_point(params) {
                return Err(invalid(EXTENSION_POINT_MESSAGE));
            }
        }
        HostParams::ChannelOpen => {
            if !names_plugin(params) {
                return Err(invalid(PLUGIN_ID_MESSAGE));
            }
            if !names_extension_point(params) {
                return Err(invalid(EXTENSION_POINT_MESSAGE));
            }
        }
        HostParams::Channel { with_text } => {
            let names_channel = params
                .get("channelID")
                .and_then(Value::as_str)
                .is_some_and(|id| id.len() <= MAX_CHANNEL_ID_BYTES && is_credential_key(id));
            if !names_channel {
                return Err(invalid("A channel is named by the ID it was opened with."));
            }
            if with_text {
                check_channel_text(params.get("text"))?;
            }
        }
        HostParams::ToolResolve => {
            if !params
                .get("tool")
                .and_then(Value::as_str)
                .is_some_and(is_tool_id)
            {
                return Err(invalid("`tool` must be a tool-definition ID."));
            }
            if params
                .get("context")
                .is_some_and(|context| !is_context_reference(context))
            {
                return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
            }
        }
        HostParams::KeymapSnapshot { chunk } => {
            let opaque_id = |key: &str| {
                params.get(key).and_then(Value::as_str).is_some_and(|id| {
                    !id.is_empty()
                        && id.len() <= 128
                        && id
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                })
            };
            let provider = params
                .get("providerID")
                .and_then(Value::as_str)
                .is_some_and(lithe_plugin_keymap_import::valid_provider_id);
            let valid_chunk = !chunk
                || (opaque_id("fileID")
                    && params
                        .get("offset")
                        .and_then(Value::as_u64)
                        .is_some_and(|offset| {
                            offset <= lithe_plugin_keymap_import::MAX_INPUT_FILE_BYTES as u64
                        })
                    && params
                        .get("maximumBytes")
                        .and_then(Value::as_u64)
                        .is_some_and(|size| {
                            size > 0
                                && size <= lithe_plugin_keymap_import::MAX_INPUT_CHUNK_BYTES as u64
                        }));
            if !opaque_id("snapshotID") || !provider || !valid_chunk {
                return Err(invalid(
                    "Snapshot source parameters are malformed or exceed their bounds.",
                ));
            }
        }
        HostParams::RecentProjectsEdit => {
            let operations = params
                .get("operations")
                .and_then(Value::as_array)
                .filter(|operations| !operations.is_empty());
            if operations.is_none() || !optional_bool(params, "dryRun") {
                return Err(invalid(
                    "`operations` is a non-empty array and `dryRun`, when present, is a boolean.",
                ));
            }
            // The shape of each operation and the total path bound are the
            // reducer's to enforce; the host forwards the batch unchanged.
        }
        HostParams::RecentProjectsSetCapacity => {
            let capacity = params
                .get("capacity")
                .and_then(Value::as_u64)
                .filter(|capacity| {
                    *capacity >= 1 && *capacity <= MAX_RECENT_PROJECT_CAPACITY as u64
                });
            if capacity.is_none() || !optional_bool(params, "dryRun") {
                return Err(invalid(
                    "`capacity` is 1-200 and `dryRun`, when present, is a boolean.",
                ));
            }
        }
        HostParams::LanguageServerRequest
        | HostParams::LanguageServerNotify
        | HostParams::LanguageServerStatus => {
            check_language_server_params(rule, params, &invalid)?;
        }
        HostParams::ContentProvider => {
            if !params.get("context").is_some_and(is_context_reference) {
                return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
            }
            let scheme = params.get("scheme").and_then(Value::as_str);
            if !scheme.is_some_and(is_content_scheme) {
                return Err(invalid(
                    "A content scheme is 1-64 lowercase ASCII letters, digits, '+', '-' or '.', starts with a letter, and is not a scheme the host owns.",
                ));
            }
            if !params
                .get("function")
                .and_then(Value::as_str)
                .is_some_and(is_function_id)
            {
                return Err(invalid(
                    "The content function must be a plugin function ID.",
                ));
            }
        }
        HostParams::DocumentSnapshot
        | HostParams::DocumentSave
        | HostParams::DocumentSaveAs
        | HostParams::DocumentClose
        | HostParams::DocumentWatch
        | HostParams::WorkspaceCreate
        | HostParams::WorkspaceMove
        | HostParams::WorkspaceTrash => check_file_change_params(rule, params, &invalid)?,
        HostParams::WorkspaceReadDirectory
        | HostParams::WorkspaceStat
        | HostParams::WorkspaceReadFile
        | HostParams::WorkspaceWatch
        | HostParams::WorkspaceFindFiles
        | HostParams::WorkspaceFindText => check_workspace_read_params(rule, params, &invalid)?,
        HostParams::WorkspaceSearchProvider => {
            if !params.get("context").is_some_and(is_context_reference) {
                return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
            }
            if !params
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(is_credential_key)
            {
                return Err(invalid(
                    "A search provider ID is 1-128 ASCII letters, digits, '.', '_', ':' or '-'.",
                ));
            }
            let title = params.get("title").and_then(Value::as_str);
            if !title.is_some_and(|value| {
                let trimmed = value.trim();
                !trimmed.is_empty()
                    && value.len() <= MAX_SEARCH_PROVIDER_TITLE_BYTES
                    && !value.chars().any(char::is_control)
            }) {
                return Err(invalid(
                    "A search provider title is a non-empty string of at most 64 UTF-8 bytes without control characters.",
                ));
            }
            if !params
                .get("function")
                .and_then(Value::as_str)
                .is_some_and(is_function_id)
            {
                return Err(invalid(
                    "The search provider function must be a plugin function ID.",
                ));
            }
            if let Some(icon) = params.get("icon") {
                if !icon
                    .as_str()
                    .is_some_and(|value| SEARCH_PROVIDER_ICON_IDS.contains(&value))
                {
                    return Err(invalid(
                        "A search provider icon must name a supported host icon.",
                    ));
                }
            }
            if !optional_bool(params, "includeInAll") {
                return Err(invalid("`includeInAll`, when present, must be a boolean."));
            }
        }
        HostParams::RunEnsureConfiguration => {
            check_run_ensure_configuration_params(params, &invalid)?
        }
        HostParams::Empty
        | HostParams::Object
        | HostParams::Workflow
        | HostParams::WorkspaceService => {}
    }
    Ok(())
}

/// Most UTF-8 bytes of `text` that `workspace/create` writes, the same
/// bound as a document snapshot, so the request stays well under the 1 MiB
/// limit after JSON escaping.
pub const MAX_CREATED_FILE_TEXT_BYTES: usize = 128 * 1024;

/// Most bytes of a resource path or a symbolic link's target.
pub const MAX_FILE_CHANGE_PATH_BYTES: usize = 4096;

const RESOURCE_MESSAGE: &str = "A resource is exactly {rootID, path}: a root ID of 1-128 ASCII letters, digits, '.', '_', ':' or '-', and a '/'-separated path of up to 4096 bytes below the root with no empty, '.' or '..' component.";

/// The `{rootID, path}` at `key`, or `None` when it is malformed. The root
/// itself (`path: ""`) is malformed: no file change creates, moves or
/// trashes a root.
fn entry_resource<'a>(
    params: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Option<(&'a str, &'a str)> {
    let resource = params.get(key)?.as_object()?;
    if resource.len() != 2 {
        return None;
    }
    let root_id = resource.get("rootID")?.as_str()?;
    let path = resource.get("path")?.as_str()?;
    (is_credential_key(root_id)
        && path.len() <= MAX_FILE_CHANGE_PATH_BYTES
        && !lithe_platform::paths::invalid_entry_path(path, lithe_platform::Platform::HOST))
    .then_some((root_id, path))
}

/// Checks the params of the API-11 saves and file changes, so a host acts
/// only on a document ID, one root's paths it can name in one spelling, and
/// a `kind` with the fields that kind takes. Whether the document, root and
/// paths exist is the host's answer.
fn check_file_change_params(
    rule: HostParams,
    params: &serde_json::Map<String, Value>,
    invalid: &dyn Fn(&'static str) -> HostRequestRefusal,
) -> Result<(), HostRequestRefusal> {
    if !params.get("context").is_some_and(is_context_reference) {
        return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
    }
    if matches!(
        rule,
        HostParams::DocumentSnapshot
            | HostParams::DocumentSave
            | HostParams::DocumentSaveAs
            | HostParams::DocumentClose
            | HostParams::DocumentWatch
    ) {
        if !params
            .get("documentID")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
        {
            return Err(invalid("documentID must name an open document."));
        }
        if params
            .get("expectedVersion")
            .is_some_and(|version| version.as_u64().is_none())
        {
            return Err(invalid("expectedVersion is a whole number."));
        }
        if let Some(offset) = params.get("offset") {
            let Some(offset) = offset.as_u64() else {
                return Err(invalid("offset is a whole number of UTF-8 bytes."));
            };
            // Parts of two versions would join into a text that never was.
            if offset > 0 && !params.contains_key("expectedVersion") {
                return Err(invalid(
                    "A part after the first needs the expectedVersion of the first.",
                ));
            }
        }
        if rule == HostParams::DocumentSaveAs && entry_resource(params, "target").is_none() {
            return Err(invalid(RESOURCE_MESSAGE));
        }
        return Ok(());
    }
    let Some((root_id, path)) = entry_resource(params, "resource") else {
        return Err(invalid(RESOURCE_MESSAGE));
    };
    match rule {
        HostParams::WorkspaceMove => {
            let Some((target_root_id, target)) = entry_resource(params, "target") else {
                return Err(invalid(RESOURCE_MESSAGE));
            };
            if target_root_id != root_id {
                return Err(invalid("The target must be in the resource's root."));
            }
            if target
                .strip_prefix(path)
                .is_some_and(|rest| rest.starts_with('/'))
            {
                return Err(invalid("The target cannot be inside the resource."));
            }
        }
        HostParams::WorkspaceCreate => {
            let kind = params.get("kind").and_then(Value::as_str);
            let text = params.get("text");
            let link_target = params.get("linkTarget");
            match kind {
                Some("file") => {
                    if link_target.is_some() {
                        return Err(invalid("Only a symlink takes linkTarget."));
                    }
                    match text {
                        None => {}
                        Some(Value::String(text)) if text.len() <= MAX_CREATED_FILE_TEXT_BYTES => {}
                        Some(Value::String(_)) => {
                            return Err(HostRequestRefusal {
                                rpc_code: host_rpc_code(codes::HOST_LIMIT_EXCEEDED),
                                code: codes::HOST_LIMIT_EXCEEDED,
                                message: "text is over 128 KiB of UTF-8.",
                                details: Some(
                                    json!({ "maximumBytes": MAX_CREATED_FILE_TEXT_BYTES }),
                                ),
                            });
                        }
                        Some(_) => return Err(invalid("text must be a string.")),
                    }
                }
                Some("directory") => {
                    if text.is_some() || link_target.is_some() {
                        return Err(invalid("A directory takes neither text nor linkTarget."));
                    }
                }
                Some("symlink") => {
                    if text.is_some() {
                        return Err(invalid("Only a file takes text."));
                    }
                    if !link_target.and_then(Value::as_str).is_some_and(|target| {
                        !target.is_empty()
                            && target.len() <= MAX_FILE_CHANGE_PATH_BYTES
                            && !target.contains('\0')
                    }) {
                        return Err(invalid(
                            "A symlink takes linkTarget: 1-4096 bytes without NUL.",
                        ));
                    }
                }
                _ => return Err(invalid("kind is file, directory or symlink.")),
            }
        }
        _ => {}
    }
    Ok(())
}

/// Checks the params the `languageServer` host methods share: the context,
/// the server, the method, and each method's own fields. Whether the server
/// belongs to the plugin and the method is declared is the engine's answer,
/// since only it holds the session policy.
fn check_language_server_params(
    rule: HostParams,
    params: &serde_json::Map<String, Value>,
    invalid: &dyn Fn(&'static str) -> HostRequestRefusal,
) -> Result<(), HostRequestRefusal> {
    if !params.get("context").is_some_and(is_context_reference) {
        return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
    }
    if !params
        .get("serverID")
        .and_then(Value::as_str)
        .is_some_and(is_protocol_name)
    {
        return Err(invalid(
            "serverID must name one of the plugin's language servers.",
        ));
    }
    if rule == HostParams::LanguageServerStatus {
        if !params
            .get("state")
            .and_then(Value::as_str)
            .is_some_and(is_status_state)
        {
            return Err(invalid(
                "state is one of preparing, ready, degraded, or failed.",
            ));
        }
        if params
            .get("message")
            .is_some_and(|message| !message.is_string())
        {
            return Err(invalid("message must be a string."));
        }
        if params
            .get("percentage")
            .is_some_and(|value| value.as_u64().is_none_or(|percentage| percentage > 100))
        {
            return Err(invalid("percentage is a whole number from 0 to 100."));
        }
        return Ok(());
    }
    if !params
        .get("method")
        .and_then(Value::as_str)
        .is_some_and(is_protocol_name)
    {
        return Err(invalid("method must be a non-empty LSP method name."));
    }
    if rule == HostParams::LanguageServerRequest
        && params.get("timeoutMilliseconds").is_some_and(|value| {
            !value.as_u64().is_some_and(|milliseconds| {
                (1..=lithe_plugin_language_servers::MAX_REQUEST_TIMEOUT_MILLISECONDS)
                    .contains(&milliseconds)
            })
        })
    {
        return Err(invalid(
            "timeoutMilliseconds is a whole number from 1 to 300000.",
        ));
    }
    Ok(())
}

/// Checks the request shape of `lithe/host/run/ensureConfiguration` (API-29).
/// Manifest ownership and declared field schemas are checked by Core's
/// `runConfig.ensurePluginConfiguration` command.
fn check_run_ensure_configuration_params(
    params: &serde_json::Map<String, Value>,
    invalid: &dyn Fn(&'static str) -> HostRequestRefusal,
) -> Result<(), HostRequestRefusal> {
    const MAX_IDENTIFIER_BYTES: usize = 200;
    const MAX_VALUES: usize = 16;
    const MAX_NAME_CHARS: usize = 256;
    const MAX_CWD_BYTES: usize = 4096;

    let is_identifier = |value: &str| {
        !value.is_empty()
            && value.len() <= MAX_IDENTIFIER_BYTES
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    };

    if !params.get("context").is_some_and(is_context_reference) {
        return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
    }
    if !params
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(is_identifier)
    {
        return Err(invalid(
            "`type` must be a declared run configuration type ID (1-200 ASCII letters, digits, '.', '_' or '-').",
        ));
    }
    if let Some(build_system) = params.get("buildSystemID") {
        if !build_system
            .as_str()
            .is_some_and(|value| value == "@plugin" || is_identifier(value))
        {
            return Err(invalid(
                "`buildSystemID` must be `@plugin` or a declared build system ID.",
            ));
        }
    }
    if let Some(name) = params.get("name") {
        if !name.as_str().is_some_and(|value| {
            value.chars().count() <= MAX_NAME_CHARS && !value.chars().any(char::is_control)
        }) {
            return Err(invalid(
                "`name` must be at most 256 characters without control characters.",
            ));
        }
    }
    if let Some(cwd) = params.get("cwd") {
        if !cwd
            .as_str()
            .is_some_and(|value| value.len() <= MAX_CWD_BYTES && !value.contains('\0'))
        {
            return Err(invalid(
                "`cwd` must be a string of at most 4096 bytes without NUL.",
            ));
        }
    }
    if let Some(values) = params.get("values") {
        let Some(object) = values.as_object() else {
            return Err(invalid("`values` must be a JSON object."));
        };
        if object.len() > MAX_VALUES || !object.keys().all(|key| is_identifier(key)) {
            return Err(invalid(
                "`values` holds at most 16 entries keyed by declared field IDs.",
            ));
        }
    }
    if let Some(match_fields) = params.get("matchFields") {
        let Some(items) = match_fields.as_array() else {
            return Err(invalid(
                "`matchFields` must be a non-empty array of field IDs.",
            ));
        };
        let mut seen = BTreeSet::new();
        if items.is_empty()
            || items.len() > MAX_VALUES
            || !items.iter().all(|item| {
                item.as_str()
                    .is_some_and(|id| is_identifier(id) && seen.insert(id))
            })
        {
            return Err(invalid(
                "`matchFields` must be 1-16 distinct declared field IDs.",
            ));
        }
    }
    if !optional_bool(params, "select") {
        return Err(invalid("`select`, when present, must be a boolean."));
    }
    if let Some(start) = params.get("start") {
        if !matches!(start.as_str(), Some("none" | "run" | "debug")) {
            return Err(invalid(
                "`start`, when present, must be `none`, `run` or `debug`.",
            ));
        }
    }
    Ok(())
}

const FUNCTION_ID_MESSAGE: &str =
    "A function ID is dot-separated lowerCamelCase segments of at most 128 bytes.";

/// The shape of a `lithe/host/functions/invoke` request. Whether the caller
/// declared the call and the provider exports it is the relay's check, which
/// needs the plugin snapshot.
const PLUGIN_ID_MESSAGE: &str = "A plugin ID is lowercase letters, digits, '.' and '-'.";

const EXTENSION_POINT_MESSAGE: &str =
    "An extension point ID is dot-separated lowerCamelCase segments.";

fn names_plugin(params: &serde_json::Map<String, Value>) -> bool {
    let id = params.get("pluginID").and_then(Value::as_str);
    id.is_some_and(is_plugin_id)
}

/// Whether `point` is an extension point ID, which is formed like a function
/// ID.
fn names_extension_point(params: &serde_json::Map<String, Value>) -> bool {
    let id = params.get("point").and_then(Value::as_str);
    id.is_some_and(is_function_id)
}

fn check_channel_text(text: Option<&Value>) -> Result<(), HostRequestRefusal> {
    match text.and_then(Value::as_str) {
        None => Err(HostRequestRefusal {
            rpc_code: -32602,
            code: codes::HOST_INVALID_PARAMS,
            message: "A channel message is text.",
            details: None,
        }),
        Some(text) if text.len() > MAX_CHANNEL_MESSAGE_BYTES => Err(HostRequestRefusal {
            rpc_code: host_rpc_code(codes::HOST_LIMIT_EXCEEDED),
            code: codes::HOST_LIMIT_EXCEEDED,
            message: "A channel message is at most 16 MiB of text.",
            details: None,
        }),
        Some(_) => Ok(()),
    }
}

fn check_function_invoke_params(
    params: &serde_json::Map<String, Value>,
) -> Result<(), HostRequestRefusal> {
    let invalid = |message| HostRequestRefusal {
        rpc_code: -32602,
        code: codes::HOST_INVALID_PARAMS,
        message,
        details: None,
    };
    if !names_plugin(params) {
        return Err(invalid(PLUGIN_ID_MESSAGE));
    }
    if !params
        .get("functionID")
        .and_then(Value::as_str)
        .is_some_and(is_function_id)
    {
        return Err(invalid(FUNCTION_ID_MESSAGE));
    }
    if !params.get("context").is_some_and(is_context_reference) {
        return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
    }
    if params.get("params").is_some_and(|value| !value.is_object()) {
        return Err(invalid("Function params must be a JSON object."));
    }
    if params
        .get("timeoutMilliseconds")
        .is_some_and(|value| value.as_u64().is_none_or(|milliseconds| milliseconds < 1))
    {
        return Err(invalid("A timeout is a positive number of milliseconds."));
    }
    // Only the shape is checked here. Whether the ID names a call this backend
    // is serving needs the session's pending requests, so the relay decides.
    if params.get("parentOperationID").is_some_and(|value| {
        !value
            .as_str()
            .is_some_and(|id| (1..=128).contains(&id.len()))
    }) {
        return Err(invalid(
            "A parent operation ID is the operationID of a call this backend is serving, 1-128 bytes.",
        ));
    }
    Ok(())
}

/// A preparation state a plugin may report for its language server.
fn is_status_state(value: &str) -> bool {
    matches!(value, "preparing" | "ready" | "degraded" | "failed")
}

const CONTEXT_REFERENCE_MESSAGE: &str =
    "A context is { contextID, generation }: an ID of 1-128 ASCII letters, digits, '.', '_', ':' or '-', and a positive generation.";

/// `{ contextID, generation }` naming one generation of one workspace
/// context. Only the shape is checked here; whether it is still current is
/// the host's answer (`plugin.host.contextExpired`).
pub(crate) fn is_context_reference(value: &Value) -> bool {
    let Some(reference) = value.as_object() else {
        return false;
    };
    reference.len() == 2
        && reference
            .get("contextID")
            .and_then(Value::as_str)
            .is_some_and(is_credential_key)
        && reference
            .get("generation")
            .and_then(Value::as_u64)
            .is_some_and(|generation| generation >= 1)
}

/// Adds the workspace context the host named to the params of one
/// `lithe/function/invoke`. A malformed reference is refused, and a call
/// without a context is written unchanged.
pub fn attach_context(invoke_params: &mut Value, context: Option<&Value>) -> Result<(), CoreError> {
    let Some(context) = context else {
        return Ok(());
    };
    if !is_context_reference(context) {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "The workspace context reference is malformed.",
            codes::INVALID_PARAMS,
        ));
    }
    if let Some(params) = invoke_params.as_object_mut() {
        params.insert("context".to_string(), context.clone());
    }
    Ok(())
}

/// Writes the calling plugin into the params of a relayed
/// `lithe/function/invoke` as `caller: { "pluginID": ... }`, a sibling of
/// `functionID`, `operationID`, `params` and `context`. Only Core writes it,
/// from the identity of the session that made the request, so a callee can
/// key state by caller without trusting anything in the params. A call the
/// host itself starts (`caller` is `None`) never carries one: its absence
/// means the host.
pub fn attach_caller(invoke_params: &mut Value, caller: Option<&str>) {
    let Some(caller) = caller else {
        return;
    };
    if let Some(params) = invoke_params.as_object_mut() {
        params.insert("caller".to_string(), json!({ "pluginID": caller }));
    }
}

/// Checks the read surface before forwarding it to a context-owning host.
fn check_workspace_read_params(
    rule: HostParams,
    params: &serde_json::Map<String, Value>,
    invalid: &dyn Fn(&'static str) -> HostRequestRefusal,
) -> Result<(), HostRequestRefusal> {
    if !params.get("context").is_some_and(is_context_reference) {
        return Err(invalid(CONTEXT_REFERENCE_MESSAGE));
    }
    let resource = params
        .get("resource")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid(RESOURCE_MESSAGE))?;
    if let Some(option) = resource
        .keys()
        .find(|key| !["rootID", "path"].contains(&key.as_str()))
    {
        return Err(HostRequestRefusal {
            rpc_code: host_rpc_code(codes::HOST_UNSUPPORTED_OPTION),
            code: codes::HOST_UNSUPPORTED_OPTION,
            message: "Resource names an option this host does not support.",
            details: Some(json!({"option": format!("resource.{option}")})),
        });
    }
    let valid = resource
        .get("rootID")
        .and_then(Value::as_str)
        .is_some_and(is_credential_key)
        && resource
            .get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| {
                path.len() <= MAX_FILE_CHANGE_PATH_BYTES
                    && !path.contains('\\')
                    && (path.is_empty() && rule != HostParams::WorkspaceReadFile
                        || !lithe_platform::paths::invalid_entry_path(
                            path,
                            lithe_platform::Platform::HOST,
                        ))
            });
    if !valid {
        return Err(invalid(RESOURCE_MESSAGE));
    }
    if params.get("cursor").is_some_and(|value| {
        !value
            .as_str()
            .is_some_and(|text| !text.is_empty() && text.len() <= 8192)
    }) {
        return Err(invalid(
            "cursor must be a nonempty string of at most 8192 bytes.",
        ));
    }
    let search = matches!(
        rule,
        HostParams::WorkspaceFindFiles | HostParams::WorkspaceFindText
    );
    if search {
        if resource.get("path").and_then(Value::as_str) != Some("") {
            return Err(invalid("A search resource must name the workspace root."));
        }
        let key = if rule == HostParams::WorkspaceFindFiles {
            "query"
        } else {
            "pattern"
        };
        if !params
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.is_empty() && value.len() <= 4096)
        {
            return Err(invalid("The search query must contain 1-4096 UTF-8 bytes."));
        }
        if params
            .get("fileMask")
            .is_some_and(|value| !value.as_str().is_some_and(|value| value.len() <= 4096))
        {
            return Err(invalid(
                "fileMask must be a string of at most 4096 UTF-8 bytes.",
            ));
        }
    }
    for key in [
        "recursive",
        "caseSensitive",
        "wholeWords",
        "regularExpression",
    ] {
        if params.get(key).is_some_and(|value| !value.is_boolean()) {
            return Err(invalid("Search and watch flags must be booleans."));
        }
    }
    for (key, maximum) in [
        ("limit", if search { 200 } else { 1000 }),
        ("maximumBytes", 128 * 1024),
    ] {
        if params
            .get(key)
            .is_some_and(|value| !value.as_u64().is_some_and(|n| (1..=maximum).contains(&n)))
        {
            return Err(invalid(
                "limit is outside the supported page size or maximumBytes is outside 1-131072.",
            ));
        }
    }
    Ok(())
}
