//! Per-language language-server choice and user overrides
//! (`lsp.serverConfiguration.*`).
//!
//! A language has candidates: the servers enabled plugins declare and the
//! servers the user describes. Users choose one and override how it starts in
//! `servers.json` documents of three layers: the host's user configuration
//! directory, the project's shared `.lithe/lsp/servers.json`, and its
//! machine-local `servers.local.json`. A script may compute the last overrides
//! at each start. Core owns the document format, the choice, the merge and the
//! bounds; the host reads and writes the files, runs the script and starts the
//! process. No rule here depends on the name of a language or a server.

use lithe_platform::{paths::is_absolute_path, Platform};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Longest `servers.json` the host reads, in bytes.
pub const MAX_DOCUMENT_BYTES: usize = 1024 * 1024;
/// Longest standard output of a tuning script, in bytes.
pub const MAX_SCRIPT_OUTPUT_BYTES: usize = 1024 * 1024;
/// How long a tuning script may run before the host stops it, in milliseconds.
pub const SCRIPT_TIMEOUT_MILLISECONDS: u64 = 10_000;

const MAX_ENTRIES: usize = 256;
const MAX_NAME_BYTES: usize = 128;
const MAX_ARGUMENTS: usize = 1024;
const MAX_TEXT_BYTES: usize = 32 * 1024;
/// Separates the plugin from the server in the key of a plugin's server. A
/// user's own server key cannot contain it, so the two never collide.
const PLUGIN_KEY_SEPARATOR: char = ':';

/// Where a `servers.json` document lives, from the weakest to the strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Layer {
    /// The user's configuration directory; applies to every project.
    Global,
    /// `.lithe/lsp/servers.json`, shared through version control.
    Project,
    /// `.lithe/lsp/servers.local.json`, this machine only.
    Local,
}

/// One `servers.json` document.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    #[serde(default)]
    languages: BTreeMap<String, LanguageChoice>,
    #[serde(default)]
    servers: BTreeMap<String, ServerEntry>,
}

/// The user's choice for one language.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LanguageChoice {
    /// The key of the chosen server; absent means automatic.
    #[serde(default)]
    server: Option<String>,
}

/// How a server starts: a server of the user's own, or overrides of a
/// plugin's.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServerEntry {
    #[serde(default)]
    display_name: Option<String>,
    /// The languages a server of the user's own serves.
    #[serde(default)]
    languages: Option<Vec<String>>,
    #[serde(default)]
    script: Option<Script>,
    #[serde(flatten)]
    overrides: Overrides,
}

/// A tuning script, relative to the directory of the document naming it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Script {
    path: String,
    /// The interpreter and its arguments; absent uses the script's shebang.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    command: Vec<String>,
}

/// The start values a document or a script may replace.
///
/// `command` starts a whole new command line, so arguments of a weaker layer
/// never reach another program.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Overrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arguments: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    environment: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initialization_options: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_configuration: Option<Map<String, Value>>,
}

impl Overrides {
    fn apply(&mut self, stronger: &Overrides) {
        if stronger.command.is_some() {
            self.command.clone_from(&stronger.command);
            self.arguments = None;
        }
        if stronger.arguments.is_some() {
            self.arguments.clone_from(&stronger.arguments);
        }
        self.environment.extend(stronger.environment.clone());
        merge_optional(
            &mut self.initialization_options,
            &stronger.initialization_options,
        );
        merge_optional(
            &mut self.workspace_configuration,
            &stronger.workspace_configuration,
        );
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(command) = &self.command {
            if command.trim().is_empty() || !is_text(command) {
                return Err("command must name a program.".to_string());
            }
        }
        if let Some(arguments) = &self.arguments {
            if arguments.len() > MAX_ARGUMENTS || !arguments.iter().all(|text| is_text(text)) {
                return Err("arguments holds at most 1024 texts of at most 32 KiB.".to_string());
            }
        }
        if self.environment.len() > MAX_ENTRIES
            || self.environment.iter().any(|(name, value)| {
                name.is_empty() || name.contains(['=', '\0']) || !is_text(value)
            })
        {
            return Err(
                "environment holds at most 256 variables whose names have no '='.".to_string(),
            );
        }
        Ok(())
    }
}

fn is_text(value: &str) -> bool {
    value.len() <= MAX_TEXT_BYTES && !value.contains('\0')
}

fn is_name(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= MAX_NAME_BYTES
        && !value.chars().any(char::is_control)
}

/// Merges objects member by member; any other value, arrays included,
/// replaces the weaker one.
fn merge(target: &mut Map<String, Value>, stronger: &Map<String, Value>) {
    for (key, value) in stronger {
        match (target.get_mut(key), value) {
            (Some(Value::Object(current)), Value::Object(value)) => merge(current, value),
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
}

fn merge_optional(target: &mut Option<Map<String, Value>>, stronger: &Option<Map<String, Value>>) {
    if let Some(stronger) = stronger {
        merge(target.get_or_insert_with(Map::new), stronger);
    }
}

/// Why a document was left out, for the settings page and a notification.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Problem {
    layer: Layer,
    message: String,
    /// One-based position in the document, when the text itself is malformed.
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    column: Option<usize>,
}

fn parse(text: &str) -> Result<Document, (String, Option<(usize, usize)>)> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(("The document is larger than 1 MiB.".to_string(), None));
    }
    if text.trim().is_empty() {
        return Ok(Document::default());
    }
    let document: Document = serde_json::from_str(text).map_err(|error| {
        if error.line() == 0 {
            return (error.to_string(), None);
        }
        // The position is a field of its own, so the message does not repeat it.
        let position = (error.line(), error.column());
        let text = error.to_string();
        let suffix = format!(" at line {} column {}", position.0, position.1);
        let message = text.strip_suffix(&suffix).unwrap_or(&text);
        (message.to_string(), Some(position))
    })?;
    validate(&document).map_err(|message| (message, None))?;
    Ok(document)
}

fn validate(document: &Document) -> Result<(), String> {
    if document.languages.len() > MAX_ENTRIES || document.servers.len() > MAX_ENTRIES {
        return Err("At most 256 languages and 256 servers are allowed.".to_string());
    }
    for (language, choice) in &document.languages {
        if !is_name(language) || choice.server.as_deref().is_some_and(|key| !is_name(key)) {
            return Err(format!(
                "languages.{language}: a name is empty or too long."
            ));
        }
    }
    for (key, entry) in &document.servers {
        let refuse = |message: &str| Err(format!("servers.{key}: {message}"));
        if !is_name(key)
            || entry
                .display_name
                .as_deref()
                .is_some_and(|name| !is_name(name))
        {
            return refuse("a name is empty or too long.");
        }
        if let Some(languages) = &entry.languages {
            if key.contains(PLUGIN_KEY_SEPARATOR) {
                return refuse("a plugin's server keeps the languages its plugin declares.");
            }
            if languages.len() > MAX_ENTRIES || !languages.iter().all(|language| is_name(language))
            {
                return refuse("languages must be language IDs.");
            }
        }
        if let Err(message) = entry.overrides.validate() {
            return refuse(&message);
        }
        if let Some(script) = &entry.script {
            if !is_script_path(&script.path) {
                return refuse("script.path must stay inside the directory of this file.");
            }
            if script.command.len() > MAX_ARGUMENTS
                || !script.command.iter().all(|text| is_text(text))
                || script
                    .command
                    .first()
                    .is_some_and(|program| program.trim().is_empty())
            {
                return refuse("script.command must name the interpreter and its arguments.");
            }
        }
    }
    Ok(())
}

/// A `/`-separated path that cannot leave its directory on any platform.
fn is_script_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_TEXT_BYTES
        && !path.contains(['\\', '\0', ':'])
        && !path
            .split('/')
            .any(|component| matches!(component, "" | "." | ".."))
}

/// A server an enabled plugin declares for the language.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Candidate {
    #[serde(rename = "pluginID")]
    plugin_id: String,
    #[serde(rename = "serverID")]
    server_id: String,
    display_name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Layers {
    #[serde(default)]
    global: Option<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    local: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResolveRequest {
    #[serde(rename = "languageID")]
    language_id: String,
    /// The plugins' servers, in the order automatic choice prefers them.
    #[serde(default)]
    candidates: Vec<Candidate>,
    /// The text of each document; an absent one does not exist.
    #[serde(default)]
    layers: Layers,
    /// Whether the user trusts the workspace. Without it the project's own
    /// documents are not read, since they can name programs to run.
    project_code_allowed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum ServerKind {
    Plugin,
    Custom,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedServer {
    key: String,
    kind: ServerKind,
    display_name: String,
    #[serde(rename = "pluginID", skip_serializing_if = "Option::is_none")]
    plugin_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResolvedScript {
    layer: Layer,
    #[serde(flatten)]
    script: Script,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResolveResponse {
    /// Every server the user can choose, plugins' first.
    servers: Vec<ListedServer>,
    /// The layer that chose the server; absent when the choice is automatic.
    #[serde(skip_serializing_if = "Option::is_none")]
    chosen_by: Option<Layer>,
    /// The choice that names no available server, so the automatic one runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    missing_choice: Option<String>,
    /// The server that runs; absent when the language has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    server: Option<ListedServer>,
    /// The merged overrides of the server that runs.
    overrides: Overrides,
    #[serde(skip_serializing_if = "Option::is_none")]
    script: Option<ResolvedScript>,
    /// Whether the start runs a program the user's documents name, which needs
    /// a trusted workspace; a plugin's own server keeps its own rule.
    requires_trust: bool,
    problems: Vec<Problem>,
}

/// Executes `lsp.serverConfiguration.resolve`.
pub fn resolve_command(payload: Value) -> Result<Value, CoreError> {
    let request: ResolveRequest = decode(payload)?;
    Ok(encode(resolve(request)))
}

fn resolve(request: ResolveRequest) -> ResolveResponse {
    let mut problems = Vec::new();
    let mut documents = Vec::new();
    let trusted = |text: Option<String>| text.filter(|_| request.project_code_allowed);
    for (layer, text) in [
        (Layer::Global, request.layers.global),
        (Layer::Project, trusted(request.layers.project)),
        (Layer::Local, trusted(request.layers.local)),
    ] {
        match text.as_deref().map(parse) {
            None => {}
            Some(Ok(document)) => documents.push((layer, document)),
            Some(Err((message, position))) => problems.push(Problem {
                layer,
                message,
                line: position.map(|(line, _)| line),
                column: position.map(|(_, column)| column),
            }),
        }
    }

    let mut servers: Vec<ListedServer> = request
        .candidates
        .into_iter()
        .map(|candidate| ListedServer {
            key: format!(
                "{}{PLUGIN_KEY_SEPARATOR}{}",
                candidate.plugin_id, candidate.server_id
            ),
            kind: ServerKind::Plugin,
            display_name: candidate.display_name,
            plugin_id: Some(candidate.plugin_id),
        })
        .collect();
    servers.extend(custom_servers(&documents, &request.language_id));

    let choice = documents.iter().rev().find_map(|(layer, document)| {
        let choice = document.languages.get(&request.language_id)?;
        Some((*layer, choice.server.clone()?))
    });
    let chosen = choice
        .as_ref()
        .and_then(|(_, key)| servers.iter().find(|server| server.key == *key));
    let missing_choice = match (&choice, chosen) {
        (Some((_, key)), None) => Some(key.clone()),
        _ => None,
    };
    let chosen_by = chosen.and(choice.as_ref()).map(|(layer, _)| *layer);
    let server = chosen.or_else(|| servers.first()).cloned();

    let mut overrides = Overrides::default();
    let mut script = None;
    if let Some(server) = &server {
        for (layer, document) in &documents {
            let Some(entry) = document.servers.get(&server.key) else {
                continue;
            };
            overrides.apply(&entry.overrides);
            if let Some(named) = &entry.script {
                script = Some(ResolvedScript {
                    layer: *layer,
                    script: named.clone(),
                });
            }
        }
    }
    let requires_trust = server
        .as_ref()
        .is_some_and(|server| server.kind == ServerKind::Custom)
        || overrides.command.is_some()
        || script.is_some();
    ResolveResponse {
        servers,
        chosen_by,
        missing_choice,
        server,
        overrides,
        script,
        requires_trust,
        problems,
    }
}

/// The user's own servers of a language, by key. One needs a command and the
/// language, and a stronger layer may supply either.
fn custom_servers(documents: &[(Layer, Document)], language: &str) -> Vec<ListedServer> {
    let keys: BTreeSet<&String> = documents
        .iter()
        .flat_map(|(_, document)| document.servers.keys())
        .filter(|key| !key.contains(PLUGIN_KEY_SEPARATOR))
        .collect();
    keys.into_iter()
        .filter_map(|key| {
            let entries: Vec<&ServerEntry> = documents
                .iter()
                .rev()
                .filter_map(|(_, document)| document.servers.get(key))
                .collect();
            let languages = entries.iter().find_map(|entry| entry.languages.as_ref())?;
            let runnable = entries
                .iter()
                .any(|entry| entry.overrides.command.is_some());
            if !runnable || !languages.iter().any(|served| served == language) {
                return None;
            }
            let name = entries.iter().find_map(|entry| entry.display_name.clone());
            Some(ListedServer {
                key: key.clone(),
                kind: ServerKind::Custom,
                display_name: name.unwrap_or_else(|| key.clone()),
                plugin_id: None,
            })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanRequest {
    /// The plugin's launch plan; absent for a server of the user's own.
    #[serde(default)]
    plan: Option<Map<String, Value>>,
    overrides: Overrides,
}

/// Executes `lsp.serverConfiguration.plan`: a launch plan with overrides
/// applied. A replaced command becomes `launch: {kind: "command", command}`,
/// and the plan then needs nothing from the plugin's package or toolchain.
pub fn plan_command(payload: Value) -> Result<Value, CoreError> {
    let request: PlanRequest = decode(payload)?;
    request.overrides.validate().map_err(invalid)?;
    if request.plan.is_none() && request.overrides.command.is_none() {
        return Err(invalid("A custom language server needs a command."));
    }
    let plan = apply_to_plan(request.plan.unwrap_or_default(), &request.overrides)?;
    Ok(json!({ "plan": plan }))
}

fn apply_to_plan(
    mut plan: Map<String, Value>,
    overrides: &Overrides,
) -> Result<Map<String, Value>, CoreError> {
    let mut effective = plan_values(&plan)?;
    effective.apply(overrides);
    if let Some(command) = &overrides.command {
        plan.insert(
            "launch".to_string(),
            json!({ "kind": "command", "command": command }),
        );
        for field in [
            "validationArguments",
            "runtimeRequirements",
            "requiredPackagePaths",
        ] {
            plan.insert(field.to_string(), json!([]));
        }
    }
    plan.insert(
        "arguments".to_string(),
        json!(effective.arguments.unwrap_or_default()),
    );
    plan.insert("environment".to_string(), json!(effective.environment));
    for (field, value) in [
        ("initializationOptions", effective.initialization_options),
        ("workspaceConfiguration", effective.workspace_configuration),
    ] {
        if let Some(value) = value {
            plan.insert(field.to_string(), Value::Object(value));
        }
    }
    Ok(plan)
}

/// The values of a launch plan that overrides can replace. A host encodes an
/// absent value as null.
fn plan_values(plan: &Map<String, Value>) -> Result<Overrides, CoreError> {
    let mut values = Map::new();
    for field in [
        "arguments",
        "environment",
        "initializationOptions",
        "workspaceConfiguration",
    ] {
        if let Some(value) = plan.get(field).filter(|value| !value.is_null()) {
            values.insert(field.to_string(), value.clone());
        }
    }
    decode(Value::Object(values))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScriptRunRequest {
    script: Script,
    /// The first line of the script file.
    first_line: String,
    windows: bool,
    #[serde(rename = "languageID")]
    language_id: String,
    server: String,
    os: String,
    arch: String,
    workspace: String,
    plan: Map<String, Value>,
}

/// Executes `lsp.serverConfiguration.scriptRun`: the interpreter command, to
/// which the host appends the script's path, and the script's standard input.
pub fn script_run_command(payload: Value) -> Result<Value, CoreError> {
    let request: ScriptRunRequest = decode(payload)?;
    let platform = if request.windows {
        Platform::Windows
    } else {
        Platform::Unix
    };
    let command = if request.script.command.is_empty() {
        shebang(&request.first_line, platform)
    } else {
        request.script.command
    };
    let input = json!({
        "version": 0,
        "event": "launch",
        "language": request.language_id,
        "server": request.server,
        "platform": { "os": request.os, "arch": request.arch },
        "workspace": request.workspace,
        "configuration": plan_values(&request.plan)?,
    });
    Ok(json!({
        "command": command,
        "input": input.to_string(),
        "timeoutMilliseconds": SCRIPT_TIMEOUT_MILLISECONDS,
        "maximumOutputBytes": MAX_SCRIPT_OUTPUT_BYTES,
    }))
}

/// The interpreter a `#!` line names, empty without one. `env` is resolved by
/// name on `PATH` everywhere, and Windows has none of the absolute paths
/// scripts name, so there the program's file name is used.
fn shebang(first_line: &str, platform: Platform) -> Vec<String> {
    let Some(line) = first_line.trim_start_matches('\u{feff}').strip_prefix("#!") else {
        return Vec::new();
    };
    let mut words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let file_name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    if words
        .first()
        .is_some_and(|program| file_name(program) == "env")
    {
        words.remove(0);
        if words.first().is_some_and(|word| word == "-S") {
            words.remove(0);
        }
    } else if platform == Platform::Windows {
        if let Some(program) = words.first_mut() {
            if !is_absolute_path(program, platform) || program.starts_with('/') {
                *program = file_name(program);
            }
        }
    }
    words
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScriptAnswerRequest {
    plan: Map<String, Value>,
    /// The script's whole standard output; blank changes nothing.
    output: String,
}

/// What a script may answer.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScriptAnswer {
    #[serde(flatten)]
    overrides: Overrides,
}

/// Executes `lsp.serverConfiguration.applyScript`: the plan with the script's
/// answer applied, or an error that leaves the host its unchanged plan.
pub fn apply_script_command(payload: Value) -> Result<Value, CoreError> {
    let request: ScriptAnswerRequest = decode(payload)?;
    if request.output.len() > MAX_SCRIPT_OUTPUT_BYTES {
        return Err(invalid("The script printed more than 1 MiB."));
    }
    let answer = if request.output.trim().is_empty() {
        ScriptAnswer::default()
    } else {
        serde_json::from_str(&request.output).map_err(|error| {
            invalid("The script did not print a JSON object of start values.")
                .with_details(error.to_string())
        })?
    };
    answer.overrides.validate().map_err(invalid)?;
    let plan = apply_to_plan(request.plan, &answer.overrides)?;
    Ok(json!({ "plan": plan }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditRequest {
    #[serde(default)]
    text: Option<String>,
    /// Applied in order; none only formats the document.
    #[serde(default)]
    edits: Vec<Edit>,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Edit {
    /// The user chose a server, or automatic choice without one.
    Select {
        #[serde(rename = "languageID")]
        language_id: String,
        #[serde(default)]
        server: Option<String>,
    },
    /// The user enabled a plugin that serves the language: it becomes the
    /// choice unless the user chose a server of their own.
    PluginEnabled {
        #[serde(rename = "languageID")]
        language_id: String,
        #[serde(rename = "pluginID")]
        plugin_id: String,
        #[serde(rename = "serverID")]
        server_id: String,
    },
    /// Replaces one server entry, or removes it without a value.
    SetServer {
        server: String,
        #[serde(default)]
        value: Option<Map<String, Value>>,
    },
}

/// Executes `lsp.serverConfiguration.edit`: the document with edits applied,
/// indented by two spaces and ending in a newline. Member order is kept.
pub fn edit_command(payload: Value) -> Result<Value, CoreError> {
    let request: EditRequest = decode(payload)?;
    let text = request.text.unwrap_or_default();
    parse(&text).map_err(document_error)?;
    let mut root: Map<String, Value> = if text.trim().is_empty() {
        Map::new()
    } else {
        serde_json::from_str(&text).map_err(|error| document_error((error.to_string(), None)))?
    };
    for edit in request.edits {
        match edit {
            Edit::Select {
                language_id,
                server,
            } => select(&mut root, language_id, server),
            Edit::PluginEnabled {
                language_id,
                plugin_id,
                server_id,
            } => {
                let own = root
                    .get("languages")
                    .and_then(|languages| languages.get(&language_id)?.get("server")?.as_str())
                    .is_some_and(|key| !key.contains(PLUGIN_KEY_SEPARATOR));
                if !own {
                    let key = format!("{plugin_id}{PLUGIN_KEY_SEPARATOR}{server_id}");
                    select(&mut root, language_id, Some(key));
                }
            }
            Edit::SetServer { server, value } => {
                set_member(&mut root, "servers", server, value.map(Value::Object));
            }
        }
    }
    let mut text = serde_json::to_string_pretty(&root).expect("a JSON object encodes");
    text.push('\n');
    parse(&text).map_err(document_error)?;
    Ok(json!({ "text": text }))
}

fn select(root: &mut Map<String, Value>, language: String, server: Option<String>) {
    let value = server.map(|server| json!({ "server": server }));
    set_member(root, "languages", language, value);
}

/// Sets or removes one member of a section, dropping a section left empty.
fn set_member(root: &mut Map<String, Value>, section: &str, key: String, value: Option<Value>) {
    let members = root
        .entry(section)
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(members) = members else {
        return;
    };
    match value {
        Some(value) => {
            members.insert(key, value);
        }
        None => {
            members.shift_remove(&key);
        }
    }
    if members.is_empty() {
        root.shift_remove(section);
    }
}

fn document_error((message, position): (String, Option<(usize, usize)>)) -> CoreError {
    let error = invalid("The language server configuration is not valid.");
    let details = match position {
        Some((line, column)) => json!({ "message": message, "line": line, "column": column }),
        None => json!({ "message": message }),
    };
    error.with_details(details.to_string())
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, message)
}

fn decode<T: serde::de::DeserializeOwned>(payload: Value) -> Result<T, CoreError> {
    serde_json::from_value(payload).map_err(|error| {
        invalid("Invalid language server configuration request").with_details(error.to_string())
    })
}

fn encode(value: impl Serialize) -> Value {
    serde_json::to_value(value).expect("language server configuration responses encode")
}
