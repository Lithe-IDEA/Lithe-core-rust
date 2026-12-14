//! Server capabilities, dynamic registration and semantic tokens.

use super::*;

/// `capabilities.experimental`: every Lithe protocol a plugin process may
/// speak next to LSP, each negotiated on its own key.
pub(crate) fn experimental_capabilities(
    plugin_owned: bool,
    toolchain_providers: &std::collections::BTreeSet<String>,
    keymap_import_providers: &std::collections::BTreeSet<String>,
) -> Value {
    let mut experimental = crate::build_provider::client_experimental_capabilities();
    if plugin_owned {
        let (logging_key, logging_offer) =
            crate::plugin_logging::client_experimental_capabilities();
        experimental[logging_key] = logging_offer;
        let (functions_key, functions_offer) = lithe_plugin_rpc::client_experimental_capabilities();
        experimental[functions_key] = functions_offer;
        let (vcs_key, vcs_offer) = crate::vcs_provider::client_experimental_capabilities();
        experimental[vcs_key] = vcs_offer;
        if let Some((toolchain_key, toolchain_offer)) =
            crate::toolchain_provider::client_experimental_capabilities(toolchain_providers)
        {
            experimental[toolchain_key] = toolchain_offer;
        }
        if let Some((key, offer)) =
            crate::keymap_provider::client_experimental_capabilities(keymap_import_providers)
        {
            experimental[key] = offer;
        }
    }
    experimental
}

pub(crate) fn text_document_sync_kind(capabilities: &Value) -> LspTextDocumentSyncKind {
    let sync = capabilities.get("textDocumentSync");
    let change = match sync {
        Some(Value::Number(value)) => value.as_i64().unwrap_or(1),
        Some(Value::Object(value)) => value.get("change").and_then(Value::as_i64).unwrap_or(1),
        _ => 1,
    };
    match change {
        0 => LspTextDocumentSyncKind::None,
        2 => LspTextDocumentSyncKind::Incremental,
        _ => LspTextDocumentSyncKind::Full,
    }
}

pub(crate) fn feature_names_from_capabilities(capabilities: &Value) -> Vec<String> {
    let mut values = Vec::new();
    add_capability(
        &mut values,
        capabilities,
        "definitionProvider",
        "definition",
    );
    add_capability(
        &mut values,
        capabilities,
        "declarationProvider",
        "declaration",
    );
    add_capability(
        &mut values,
        capabilities,
        "typeDefinitionProvider",
        "typeDefinition",
    );
    add_capability(
        &mut values,
        capabilities,
        "implementationProvider",
        "implementation",
    );
    add_capability(
        &mut values,
        capabilities,
        "referencesProvider",
        "references",
    );
    add_capability(
        &mut values,
        capabilities,
        "documentHighlightProvider",
        "documentHighlight",
    );
    add_capability(&mut values, capabilities, "hoverProvider", "hover");
    add_capability(
        &mut values,
        capabilities,
        "signatureHelpProvider",
        "signatureHelp",
    );
    add_capability(
        &mut values,
        capabilities,
        "completionProvider",
        "completion",
    );
    add_capability(&mut values, capabilities, "renameProvider", "rename");
    add_capability(
        &mut values,
        capabilities,
        "documentFormattingProvider",
        "formatting",
    );
    add_capability(
        &mut values,
        capabilities,
        "documentRangeFormattingProvider",
        "rangeFormatting",
    );
    add_capability(
        &mut values,
        capabilities,
        "documentSymbolProvider",
        "documentSymbols",
    );
    add_capability(&mut values, capabilities, "inlayHintProvider", "inlayHints");
    add_capability(
        &mut values,
        capabilities,
        "foldingRangeProvider",
        "foldingRanges",
    );
    add_capability(
        &mut values,
        capabilities,
        "documentLinkProvider",
        "documentLinks",
    );
    add_capability(&mut values, capabilities, "codeLensProvider", "codeLens");
    if capabilities
        .get("semanticTokensProvider")
        .and_then(semantic_token_legend)
        .is_some()
    {
        insert_unique(&mut values, "semanticTokens");
    }
    add_capability(
        &mut values,
        capabilities,
        "workspaceSymbolProvider",
        "workspaceSymbols",
    );
    if capabilities
        .get("completionProvider")
        .and_then(|value| value.get("resolveProvider"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        insert_unique(&mut values, "completionResolve");
    }
    if inlay_hint_registration_resolves(capabilities.get("inlayHintProvider")) {
        insert_unique(&mut values, "inlayHintResolve");
    }
    if crate::build_provider::negotiated(capabilities) {
        insert_unique(&mut values, crate::build_provider::BUILD_PROVIDER_FEATURE);
    }
    if lithe_plugin_rpc::negotiate(capabilities).is_some() {
        insert_unique(&mut values, lithe_plugin_rpc::FUNCTIONS_FEATURE);
    }
    if crate::vcs_provider::negotiate(capabilities).is_some() {
        insert_unique(&mut values, crate::vcs_provider::VCS_PROVIDER_FEATURE);
    }
    values
}

fn add_capability(values: &mut Vec<String>, capabilities: &Value, key: &str, feature: &str) {
    match capabilities.get(key) {
        Some(Value::Bool(true)) => insert_unique(values, feature),
        Some(Value::Object(_)) => insert_unique(values, feature),
        _ => {}
    }
}

/// Retain only actionable server commands. Unknown kinds still participate in
/// the unfiltered chooser, never in a menu that promises a specific operation.
pub(crate) fn register_action_provider(
    state: &mut LspClientState,
    method: &str,
    id: &str,
    options: &Value,
) {
    if method == "workspace/executeCommand" {
        let commands = options
            .get("commands")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .collect();
        state.command_providers.insert(id.into(), commands);
    } else {
        state
            .code_action_providers
            .insert(id.into(), options.clone());
    }
    update_action_features(state);
}

fn update_action_features(state: &mut LspClientState) {
    let providers = &state.code_action_providers;
    let features = &mut state.server_capabilities;
    features.retain(|f| {
        !matches!(
            f.as_str(),
            "codeActions" | "codeActionResolve" | "executeCommand"
        ) && !f.starts_with("codeAction.")
    });
    if state
        .command_providers
        .values()
        .any(|commands| !commands.is_empty())
    {
        features.push("executeCommand".into());
    }
    if providers.is_empty() {
        return;
    }
    features.push("codeActions".into());
    if providers
        .values()
        .any(|options| options.get("resolveProvider") == Some(&Value::Bool(true)))
    {
        features.push("codeActionResolve".into());
    }
    for kind in ["quickfix", "refactor", "source", "source.organizeImports"] {
        if providers
            .values()
            .filter_map(|options| options.get("codeActionKinds")?.as_array())
            .flatten()
            .filter_map(Value::as_str)
            .any(|s| {
                s == kind
                    || s.strip_prefix(kind)
                        .is_some_and(|tail| tail.starts_with('.'))
            })
        {
            features.push(format!("codeAction.{kind}"));
        }
    }
}

pub(crate) fn apply_dynamic_registration(state: &mut LspClientState, message: &Value) {
    let Some(registrations) = message
        .get("params")
        .and_then(|params| params.get("registrations"))
        .and_then(Value::as_array)
    else {
        return;
    };
    for registration in registrations {
        if let Some(method @ ("textDocument/codeAction" | "workspace/executeCommand")) =
            registration.get("method").and_then(Value::as_str)
        {
            if let Some(id) = registration
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                register_action_provider(state, method, id, &registration["registerOptions"]);
            }
            continue;
        }
        if registration.get("method").and_then(Value::as_str) == Some("textDocument/inlayHint") {
            if let Some(id) = registration.get("id").and_then(Value::as_str) {
                let resolve = inlay_hint_registration_resolves(registration.get("registerOptions"));
                state.inlay_hint_providers.insert(id.to_string(), resolve);
                update_inlay_hint_features(state);
            }
            continue;
        }
        if registration.get("method").and_then(Value::as_str) == Some("textDocument/semanticTokens")
        {
            if let (Some(id), Some(options)) = (
                registration.get("id").and_then(Value::as_str),
                registration.get("registerOptions"),
            ) {
                if semantic_token_legend(options).is_some() {
                    state
                        .semantic_token_providers
                        .insert(id.to_string(), options.clone());
                    insert_unique(&mut state.server_capabilities, "semanticTokens");
                }
            }
            continue;
        }
        if registration.get("method").and_then(Value::as_str) == Some("textDocument/completion") {
            if let Some(id) = registration
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                state
                    .completion_providers
                    .insert(id.to_string(), registration["registerOptions"].clone());
                update_completion_features(state);
            }
            continue;
        }
        if registration.get("method").and_then(Value::as_str) == Some("textDocument/signatureHelp")
        {
            if let Some(id) = registration.get("id").and_then(Value::as_str) {
                let options = registration
                    .get("registerOptions")
                    .filter(|options| options.is_object())
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                state
                    .signature_help_providers
                    .insert(id.to_string(), options);
            }
        }
        if let Some(feature) = registration
            .get("method")
            .and_then(Value::as_str)
            .and_then(feature_name_for_method)
        {
            insert_unique(&mut state.server_capabilities, feature);
        }
    }
}

fn update_completion_features(state: &mut LspClientState) {
    state
        .server_capabilities
        .retain(|f| f != "completion" && f != "completionResolve");
    if !state.completion_providers.is_empty() {
        state.server_capabilities.push("completion".into());
    }
    if state
        .completion_providers
        .values()
        .any(|options| options.get("resolveProvider") == Some(&Value::Bool(true)))
    {
        state.server_capabilities.push("completionResolve".into());
    }
}

pub(crate) fn apply_dynamic_unregistration(state: &mut LspClientState, message: &Value) {
    let Some(unregistrations) = message
        .get("params")
        .and_then(|params| {
            params
                .get("unregistrations")
                .or_else(|| params.get("unregisterations"))
        })
        .and_then(Value::as_array)
    else {
        return;
    };
    for unregistration in unregistrations {
        if let Some(method @ ("textDocument/codeAction" | "workspace/executeCommand")) =
            unregistration.get("method").and_then(Value::as_str)
        {
            if let Some(id) = unregistration
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                if method == "textDocument/codeAction" {
                    state.code_action_providers.remove(id);
                } else {
                    state.command_providers.remove(id);
                }
                update_action_features(state);
            }
            continue;
        }
        if unregistration.get("method").and_then(Value::as_str)
            == Some("textDocument/semanticTokens")
        {
            if let Some(id) = unregistration.get("id").and_then(Value::as_str) {
                state.semantic_token_providers.remove(id);
            }
            if state.semantic_token_providers.is_empty() {
                state
                    .server_capabilities
                    .retain(|feature| feature != "semanticTokens");
            }
            continue;
        }
        if unregistration.get("method").and_then(Value::as_str) == Some("textDocument/completion") {
            if let Some(id) = unregistration.get("id").and_then(Value::as_str) {
                if !id.is_empty() && state.completion_providers.remove(id).is_some() {
                    update_completion_features(state);
                }
            }
            continue;
        }
        if unregistration.get("method").and_then(Value::as_str)
            == Some("textDocument/signatureHelp")
        {
            if let Some(id) = unregistration.get("id").and_then(Value::as_str) {
                state.signature_help_providers.remove(id);
            }
            if state.signature_help_providers.is_empty() {
                state
                    .server_capabilities
                    .retain(|existing| existing != "signatureHelp");
            }
            continue;
        }
        if unregistration.get("method").and_then(Value::as_str) == Some("textDocument/inlayHint") {
            if let Some(id) = unregistration.get("id").and_then(Value::as_str) {
                if state.inlay_hint_providers.remove(id).is_some() {
                    update_inlay_hint_features(state);
                }
            }
            continue;
        }
        if let Some(feature) = unregistration
            .get("method")
            .and_then(Value::as_str)
            .and_then(feature_name_for_method)
        {
            state
                .server_capabilities
                .retain(|existing| existing != feature);
        }
    }
}

/// Reads resolve support from either static or dynamic inlay hint options.
pub(crate) fn inlay_hint_registration_resolves(options: Option<&Value>) -> bool {
    options.and_then(|options| options.get("resolveProvider")) == Some(&Value::Bool(true))
}

fn update_inlay_hint_features(state: &mut LspClientState) {
    for (feature, enabled) in [
        ("inlayHints", !state.inlay_hint_providers.is_empty()),
        (
            "inlayHintResolve",
            state.inlay_hint_providers.values().any(|resolve| *resolve),
        ),
    ] {
        if enabled {
            insert_unique(&mut state.server_capabilities, feature);
        } else {
            state
                .server_capabilities
                .retain(|existing| existing != feature);
        }
    }
}

/// Signature-help trigger and retrigger characters the session's providers declared.
///
/// Returns `{ "triggerCharacters": [...], "retriggerCharacters": [...] }`, each
/// list the de-duplicated union over the static capability and dynamic
/// registrations in registration order, or `None` while the session offers no
/// `signatureHelp`. Entries that are not non-empty strings are dropped.
pub fn signature_help_options(state: &LspClientState) -> Option<Value> {
    if !state
        .server_capabilities
        .iter()
        .any(|feature| feature == "signatureHelp")
    {
        return None;
    }
    let collect = |key: &str| {
        let mut values: Vec<String> = Vec::new();
        for options in state.signature_help_providers.values() {
            for value in options
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                insert_unique(&mut values, value);
            }
        }
        values
    };
    Some(json!({
        "triggerCharacters": collect("triggerCharacters"),
        "retriggerCharacters": collect("retriggerCharacters"),
    }))
}

/// Completion trigger and all-commit characters the session's providers declared.
///
/// Returns `{ "triggerCharacters": [...], "allCommitCharacters": [...] }`, each
/// list the de-duplicated union over the static capability and dynamic
/// registrations in registration order, or `None` while the session offers no
/// completion. Entries that are not non-empty strings are dropped.
pub fn completion_options(state: &LspClientState) -> Option<Value> {
    if !state
        .server_capabilities
        .iter()
        .any(|feature| feature == "completion")
    {
        return None;
    }
    let collect = |key: &str| {
        let mut values: Vec<String> = Vec::new();
        for options in state.completion_providers.values() {
            for value in options
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                insert_unique(&mut values, value);
            }
        }
        values
    };
    Some(json!({
        "triggerCharacters": collect("triggerCharacters"),
        "allCommitCharacters": collect("allCommitCharacters"),
    }))
}

pub(crate) fn feature_name_for_method(method: &str) -> Option<&'static str> {
    match method {
        "textDocument/definition" => Some("definition"),
        "textDocument/declaration" => Some("declaration"),
        "textDocument/typeDefinition" => Some("typeDefinition"),
        "textDocument/implementation" => Some("implementation"),
        "textDocument/references" => Some("references"),
        "textDocument/documentHighlight" => Some("documentHighlight"),
        "textDocument/hover" => Some("hover"),
        "textDocument/signatureHelp" => Some("signatureHelp"),
        "textDocument/completion" => Some("completion"),
        "textDocument/rename" => Some("rename"),
        "textDocument/formatting" => Some("formatting"),
        "textDocument/rangeFormatting" => Some("rangeFormatting"),
        "textDocument/documentSymbol" => Some("documentSymbols"),
        "textDocument/inlayHint" => Some("inlayHints"),
        "textDocument/foldingRange" => Some("foldingRanges"),
        "textDocument/documentLink" => Some("documentLinks"),
        "textDocument/codeLens" => Some("codeLens"),
        "textDocument/codeAction" => Some("codeActions"),
        "workspace/symbol" => Some("workspaceSymbols"),
        "workspace/executeCommand" => Some("executeCommand"),
        _ => None,
    }
}

fn insert_unique(values: &mut Vec<String>, value: &str) {
    if !values.iter().any(|existing| existing == value) {
        values.push(value.to_string());
    }
}

/// A range-only provider cannot serve the full-document operation offered here.
pub(crate) fn semantic_token_legend(options: &Value) -> Option<&Value> {
    let full = options.get("full")?;
    if full != &Value::Bool(true) && !full.is_object() {
        return None;
    }
    let legend = options.get("legend")?;
    if !legend
        .get("tokenTypes")?
        .as_array()?
        .iter()
        .all(Value::is_string)
        || !legend
            .get("tokenModifiers")?
            .as_array()?
            .iter()
            .all(Value::is_string)
    {
        return None;
    }
    Some(legend)
}

/// Decode relative UTF-16 positions once in Core. Both editors consume the
/// same normalized tokens and the exact legend used by this server session.
pub(crate) fn semantic_token_result(
    legend: Option<&Value>,
    result: Option<&Value>,
) -> Option<Value> {
    let legend = legend?;
    let empty = Vec::new();
    let data = match result {
        None | Some(Value::Null) => &empty,
        Some(value) => value.get("data")?.as_array()?,
    };
    if data.len() % 5 != 0 {
        return None;
    }
    let mut tokens = Vec::with_capacity(data.len() / 5);
    let (mut line, mut column) = (0_u64, 0_u64);
    for chunk in data.as_chunks::<5>().0 {
        let numbers: Vec<u64> = chunk.iter().map(Value::as_u64).collect::<Option<_>>()?;
        if numbers.iter().any(|value| *value > u32::MAX as u64) {
            return None;
        }
        line = line.checked_add(numbers[0])?;
        column = if numbers[0] == 0 {
            column.checked_add(numbers[1])?
        } else {
            numbers[1]
        };
        if line > u32::MAX as u64
            || column > u32::MAX as u64
            || numbers[2] == 0
            || numbers[3] >= legend["tokenTypes"].as_array()?.len() as u64
        {
            return None;
        }
        tokens.push(json!({"line": line, "startChar": column, "length": numbers[2], "tokenType": numbers[3], "tokenModifiers": numbers[4]}));
    }
    Some(
        json!({"tokenTypes": legend["tokenTypes"], "tokenModifiers": legend["tokenModifiers"], "tokens": tokens}),
    )
}
