//! `agents[]` of a plugin manifest (plan API-45): the agent command-line
//! tools a plugin drives, how Core starts them, and where they keep their
//! local session files.
//!
//! Core knows no agent. Everything agent-specific comes from the plugin:
//!
//! - `tool` names one of the plugin's required tools. The host discovers it
//!   and probes its version like any other tool, so the command is always the
//!   official CLI the user installed, never a path the plugin chose.
//! - `native.function` is a backend function that answers the command line
//!   of a native session. The answer can only run `tool` and carries no
//!   environment, so a plugin cannot redirect the CLI's model traffic.
//! - `acp.arguments` runs `tool` as an Agent Client Protocol server, and
//!   `terminal.arguments` runs its interactive interface in a terminal.
//!   `terminal.resumeArguments` continues one recorded session there; its
//!   only template is the session ID, which Core substitutes after checking
//!   that the ID is safe as one command-line argument.
//! - `update.arguments` runs `tool` to update itself, after the user
//!   confirms.
//! - `latestVersion.function` is a backend function that answers the newest
//!   version of the CLI, from where the CLI would update. Only the plugin
//!   knows that place and how to ask it; Core decides when it is asked,
//!   checks the answer and keeps it. `install.url` is the page that explains
//!   how to install the CLI; the commands that install it are the plugin's
//!   command installers for the commands of `tool`.
//! - `sessionSources` names the directories of the CLI's session files and
//!   the backend functions that parse and display them. Core reads the files
//!   only after the user consents, per agent.
//! - `configuration` names where the CLI keeps its instructions, skills and
//!   the files that hold its MCP servers and hooks, and the backend functions
//!   that read and edit those files. Core writes them only when the user
//!   applies a change, and only through a staged copy it checks first.
//!   `configuration.providers` names the backend functions that report and
//!   change the CLI's model, model providers and profiles in those files,
//!   and the one that reaches a provider over the network when the user
//!   asks for its models or a connection test.
//!   `configuration.mcpServers` says which transports the CLI's MCP servers
//!   connect with and which further fields it keeps, so Core writes no
//!   field the CLI does not read. `configuration.hooks` says what the CLI
//!   calls each portable hook event of [`HOOK_EVENTS`] it runs, and each
//!   matcher of it, so Core writes a library hook under the CLI's own names
//!   and reads the CLI's hooks back into the library's.
//! - `usage` says which usage features the plugin implements for the agent:
//!   backend functions that read its current rate limits or exchange rates
//!   when the user asks, and whether the user may set prices for its models
//!   or alerts on its rate-limit windows. Core refuses a feature the plugin
//!   leaves out.
//!   `configuration.subagents`, `commands` and `rules` name the directory
//!   that holds each such item of the CLI as one file, the extension of
//!   those files and which fields of [`DOCUMENT_CATEGORIES`] the CLI keeps;
//!   only the backend reads and writes their format.
//!
//! Note: the decision is recorded in .agents/notes/proposed/architecture/2026-11-25-agent-native-cli-and-local-session-records.md

use globset::Glob;
use lithe_plugin_model::{
    invalid, is_environment_name, is_function_id, is_identifier, PluginRejection, UIIcon,
    Validation,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Most agents one plugin declares.
pub const MAX_AGENTS: usize = 8;

/// Most session sources one agent declares.
pub const MAX_SESSION_SOURCES: usize = 4;

/// Most root candidates of one session source.
const MAX_ROOTS: usize = 4;

/// Most include patterns of one session source.
const MAX_INCLUDES: usize = 16;

/// Longest agent or session-source ID, in bytes.
const MAX_ID_BYTES: usize = 64;

/// Longest display name, in characters.
const MAX_DISPLAY_NAME_CHARS: usize = 64;

/// Most fixed arguments of `acp`, `terminal` or `update`.
const MAX_DECLARED_ARGUMENTS: usize = 64;

/// Longest fixed argument, in bytes.
const MAX_DECLARED_ARGUMENT_BYTES: usize = 4096;

/// Most arguments a launch function may answer.
pub const MAX_LAUNCH_ARGUMENTS: usize = 1024;

/// Longest argument a launch function may answer, in bytes.
pub const MAX_LAUNCH_ARGUMENT_BYTES: usize = 32 * 1024;

/// Default and bounds of `native.timeoutMilliseconds`.
pub const DEFAULT_LAUNCH_TIMEOUT_MILLISECONDS: u64 = 15_000;
const MIN_LAUNCH_TIMEOUT_MILLISECONDS: u64 = 1_000;
const MAX_LAUNCH_TIMEOUT_MILLISECONDS: u64 = 120_000;

/// Prefix of the activation event of one agent, `onAgent:<id>`.
pub const ON_AGENT_PREFIX: &str = "onAgent:";

/// Manifest permission of `agents[]`: Core may run each agent's tool in the
/// forms it declares, after the user starts a session.
pub const PERMISSION_AGENTS_RUN: &str = "agents.run";

/// Manifest permission of `sessionSources`: after the user consents per
/// agent, Core reads the listed session files and the backend parses them.
pub const PERMISSION_AGENTS_SESSIONS: &str = "agents.sessions.read";

/// Manifest permission of `configuration`: when the user applies a change
/// from Lithe's agent library, Core edits the declared configuration files,
/// writes the instruction file and links skills into the skills directory.
pub const PERMISSION_AGENTS_CONFIGURATION: &str = "agents.configuration";

/// Most configuration files one agent declares.
pub const MAX_CONFIGURATION_FILES: usize = 8;

/// The changes a providers `edit` function can make, in the order the
/// contract lists them. An agent declares the ones its CLI supports.
pub const PROVIDER_OPERATIONS: [&str; 12] = [
    "addProvider",
    "updateProvider",
    "removeProvider",
    "setProviderEnabled",
    "setModel",
    "setEffort",
    "setSpeed",
    "setModelMenu",
    "setProviderModels",
    "setProvider",
    "setProfile",
    "setSetting",
];

/// The transports an MCP server connects with, in the order the contract
/// lists them. An agent that declares no `mcpServers.transports` takes all.
pub const MCP_TRANSPORTS: [&str; 3] = ["stdio", "http", "sse"];

/// The MCP server fields, beyond its name, transport, command, arguments and
/// URL, that a CLI can keep, in the order the contract lists them. Core
/// writes a field into an agent only when its plugin declares it.
pub const MCP_SERVER_FIELDS: [&str; 6] = [
    "environment",
    "headers",
    "enabled",
    "disabledTools",
    "startupTimeout",
    "callTimeout",
];

/// The requests a providers `probe` function answers, in the order the
/// contract lists them: list the models a provider serves, and send it the
/// smallest request its protocol takes. Each reaches the network, and Core
/// asks for one only for a request the user started.
pub const PROVIDER_PROBES: [&str; 2] = ["fetchModels", "testConnection"];

/// The portable hook events, in the order the contract lists them, each
/// with the matchers that narrow it: a tool event to shell commands or file
/// edits, a session start to how the session started. A library hook names
/// one of them, or an event as one CLI names it. Each holds a `-`, which no
/// CLI's event name does ([`is_cli_hook_event`]), so the two never meet.
pub const HOOK_EVENTS: [(&str, &[&str]); 5] = [
    ("turn-end", &[]),
    ("after-tool", &["shell", "edit"]),
    ("before-tool", &["shell", "edit"]),
    ("prompt-submit", &[]),
    (
        "session-start",
        &["startup", "resume", "clear", "compact", "fork"],
    ),
];

/// The matchers that narrow the portable hook event `event`, in the order
/// the contract lists them; `None` when `event` is no portable event.
pub fn hook_event_matchers(event: &str) -> Option<&'static [&'static str]> {
    HOOK_EVENTS
        .iter()
        .find(|(portable, _)| *portable == event)
        .map(|(_, matchers)| *matchers)
}

/// Longest hook event name a CLI gives, in bytes.
pub const MAX_HOOK_EVENT_BYTES: usize = 64;

/// Whether `event` is a hook event as the CLIs name them: 1 to
/// [`MAX_HOOK_EVENT_BYTES`] ASCII letters, digits and `_`.
pub fn is_cli_hook_event(event: &str) -> bool {
    !event.is_empty()
        && event.len() <= MAX_HOOK_EVENT_BYTES
        && event.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Longest matcher a hooks declaration gives the CLI, in characters.
const MAX_HOOK_MATCHER_CHARS: usize = 256;

/// The library's document categories, in the order the contract lists
/// them, each with the fields beyond a document's name, description and
/// body that a CLI may keep. Each document of a category is one file in the
/// directory its agent declares, in the CLI's own format; Core never reads
/// that format, only the backend does.
pub const DOCUMENT_CATEGORIES: [(&str, &[&str]); 3] = [
    (
        "subagents",
        &["model", "effort", "tools", "skills", "mcpServers"],
    ),
    ("commands", &["argumentHint", "model"]),
    ("rules", &["paths"]),
];

/// The fields of the document category `category` a CLI may keep, in the
/// contract's order; `None` when `category` is no document category.
pub fn document_fields(category: &str) -> Option<&'static [&'static str]> {
    DOCUMENT_CATEGORIES
        .iter()
        .find(|(known, _)| *known == category)
        .map(|(_, fields)| *fields)
}

/// Longest extension of a document file, in bytes.
const MAX_DOCUMENT_EXTENSION_BYTES: usize = 32;

/// Template variable of the user's home directory in a session root.
const USER_HOME_VARIABLE: &str = "${userHome}";

/// One agent a plugin drives.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentDeclaration {
    /// The agent's ID, unique within the plugin.
    pub id: String,
    /// The name Lithe shows for the agent.
    pub display_name: String,
    /// The icon Lithe shows for the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<UIIcon>,
    /// One of the plugin's `requiresTools`: the only executable any form of
    /// this agent runs.
    pub tool: String,
    /// The native form: the backend speaks the CLI's own protocol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeDeclaration>,
    /// The ACP form: the arguments that start the CLI's ACP server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<ArgumentsDeclaration>,
    /// The terminal form: the arguments that start the CLI's own interface,
    /// and optionally those that continue a recorded session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalDeclaration>,
    /// How the user updates the CLI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateDeclaration>,
    /// The backend function that answers the newest version of the CLI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<LatestVersionDeclaration>,
    /// Where the user reads how to install the CLI when it is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<InstallDeclaration>,
    /// Where the CLI keeps its session files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub session_sources: Vec<SessionSourceDeclaration>,
    /// Where the CLI keeps the configuration Lithe's agent library manages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<ConfigurationDeclaration>,
    /// The usage features the plugin implements for the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<UsageDeclaration>,
}

/// The usage features a plugin implements for one agent. A feature left out
/// is one the host shows as unsupported and Core refuses with
/// `agentUsage.notDeclared`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageDeclaration {
    /// Backend function that reads the agent's current rate-limit windows
    /// when the user asks Lithe to refresh them. How it learns them is the
    /// plugin's own business; Core makes no request for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limits: Option<String>,
    /// Backend function that answers exchange rates from US dollars, which
    /// Lithe uses to show costs in another currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchange_rates: Option<String>,
    /// Whether the user may set per-model prices for the agent's calls,
    /// which Core keeps and uses before the price table.
    #[serde(default, skip_serializing_if = "is_false")]
    pub custom_prices: bool,
    /// Whether the user may set alert thresholds on the agent's rate-limit
    /// windows.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rate_limit_alerts: bool,
}

impl UsageDeclaration {
    /// Whether the declaration names a backend function.
    pub fn has_function(&self) -> bool {
        self.rate_limits.is_some() || self.exchange_rates.is_some()
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The configuration of an agent that Lithe's agent library reads and
/// changes: an instruction file and a skills directory Core handles itself,
/// and files in the CLI's own formats the backend reads and edits.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigurationDeclaration {
    /// The Markdown file the CLI reads as the user's own instructions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<RootsDeclaration>,
    /// The directory of the CLI's user skills, one directory with a
    /// `SKILL.md` per skill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<RootsDeclaration>,
    /// The files that hold the CLI's MCP servers, hooks and environment
    /// variables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ConfigurationFileDeclaration>,
    /// Backend function that reports the MCP servers, hooks and environment
    /// variables of `files`, and the subagents, commands and rules of their
    /// directories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<String>,
    /// Backend function that applies changes to a staged copy of one file,
    /// a declared file or a document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<String>,
    /// Backend functions that report and change the CLI's model, model
    /// providers and profiles kept in `files`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub providers: Option<ProvidersDeclaration>,
    /// What the CLI's MCP servers can hold, as `read` reports them and
    /// `edit` writes them; see [`ConfigurationDeclaration::mcp_server_support`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_servers: Option<McpServersDeclaration>,
    /// What the CLI calls the portable hook events it runs, as `read`
    /// reports its hooks and `edit` writes them. Without it the library
    /// gives the agent only hooks named by a CLI's own event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks: Option<HooksDeclaration>,
    /// The directory of the CLI's user subagents, one file each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents: Option<DocumentsDeclaration>,
    /// The directory of the CLI's user slash commands, one file each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands: Option<DocumentsDeclaration>,
    /// The directory of the CLI's user rules, one file each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<DocumentsDeclaration>,
}

/// Where a CLI keeps the documents of one category of
/// [`DOCUMENT_CATEGORIES`]: a directory whose files with `extension` each
/// hold one document. `read` reports what each file holds and `edit` writes
/// one; Core lists the directory, keeps the files' backups and removes one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocumentsDeclaration {
    /// Path candidates of the directory, written like session roots.
    pub roots: Vec<String>,
    /// What every document file's name ends with after a `.`: lowercase
    /// ASCII letters and digits in `.`-separated parts, such as `md` or
    /// `agent.md`.
    pub extension: String,
    /// The fields of the category the CLI keeps, each once; a field left
    /// out is written into no agent of this plugin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
}

impl DocumentsDeclaration {
    /// Whether the CLI keeps `field` of the category.
    pub fn keeps(&self, field: &str) -> bool {
        self.fields.iter().any(|known| known == field)
    }
}

/// The portable hook events of [`HOOK_EVENTS`] a CLI runs, each under the
/// CLI's own name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HooksDeclaration {
    /// By portable event; at least one. Two portable events never share a
    /// CLI event, so a CLI's hook reads back as one portable event.
    pub events: BTreeMap<String, HookEventDeclaration>,
}

impl HooksDeclaration {
    /// What the CLI calls the portable event `event`; `None` when it runs no
    /// such event.
    pub fn event(&self, event: &str) -> Option<&HookEventDeclaration> {
        self.events.get(event)
    }

    /// The portable event the CLI's event `event` is, with its declaration.
    pub fn portable(&self, event: &str) -> Option<(&str, &HookEventDeclaration)> {
        self.events
            .iter()
            .find(|(_, declared)| declared.event == event)
            .map(|(portable, declared)| (portable.as_str(), declared))
    }
}

/// One portable hook event as a CLI runs it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HookEventDeclaration {
    /// The CLI's own name for the event, as [`is_cli_hook_event`] allows.
    pub event: String,
    /// By matcher of the portable event ([`hook_event_matchers`]), the
    /// CLI's own matcher for it; each distinct. A matcher left out is one
    /// the CLI cannot narrow the event to.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub matchers: BTreeMap<String, String>,
}

impl HookEventDeclaration {
    /// The matcher of the portable event that the CLI's matcher `matcher`
    /// is.
    pub fn portable_matcher(&self, matcher: &str) -> Option<&str> {
        self.matchers
            .iter()
            .find(|(_, declared)| declared.as_str() == matcher)
            .map(|(portable, _)| portable.as_str())
    }
}

impl ConfigurationDeclaration {
    /// The directory of the document category `category`, if the agent
    /// declares one.
    pub fn documents(&self, category: &str) -> Option<&DocumentsDeclaration> {
        match category {
            "subagents" => self.subagents.as_ref(),
            "commands" => self.commands.as_ref(),
            "rules" => self.rules.as_ref(),
            _ => None,
        }
    }

    /// The document categories the agent declares, in the contract's
    /// order, each with its declaration.
    pub fn declared_documents(&self) -> Vec<(&'static str, &DocumentsDeclaration)> {
        DOCUMENT_CATEGORIES
            .iter()
            .filter_map(|(category, _)| Some((*category, self.documents(category)?)))
            .collect()
    }

    /// What the CLI's MCP servers can hold. Without a declaration they take
    /// every transport and none of [`MCP_SERVER_FIELDS`], which is all a
    /// plugin written before the declaration reads and writes.
    pub fn mcp_server_support(&self) -> McpServerSupport {
        let declared = self.mcp_servers.as_ref();
        McpServerSupport {
            transports: declared
                .and_then(|declared| declared.transports.clone())
                .unwrap_or_else(|| MCP_TRANSPORTS.iter().map(|t| t.to_string()).collect()),
            fields: declared.map_or_else(Vec::new, |declared| declared.fields.clone()),
        }
    }
}

/// The transports and the fields of [`MCP_SERVER_FIELDS`] the CLI's MCP
/// servers take, as the manifest declares them.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpServersDeclaration {
    /// The transports of [`MCP_TRANSPORTS`] the CLI connects with, each once;
    /// absent is all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transports: Option<Vec<String>>,
    /// The fields of [`MCP_SERVER_FIELDS`] the CLI keeps, each once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
}

/// What an agent's MCP servers take, with the declaration's defaults
/// applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpServerSupport {
    /// The transports the CLI connects with.
    pub transports: Vec<String>,
    /// The fields of [`MCP_SERVER_FIELDS`] the CLI keeps.
    pub fields: Vec<String>,
}

impl McpServerSupport {
    /// Whether the CLI connects with `transport`.
    pub fn takes_transport(&self, transport: &str) -> bool {
        self.transports.iter().any(|known| known == transport)
    }

    /// Whether the CLI keeps `field`, one of [`MCP_SERVER_FIELDS`].
    pub fn keeps(&self, field: &str) -> bool {
        self.fields.iter().any(|known| known == field)
    }
}

/// The model and model providers of an agent, read and changed by backend
/// functions in the declared configuration files. `read` may also list the
/// models the agent offers with the reasoning efforts and speeds each takes;
/// Core keeps which of them Lithe's pickers show. Keys are write-only: a
/// change may carry one to `edit`, and `read` reports only whether one is
/// set, never a value.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProvidersDeclaration {
    /// Backend function that reports the model, providers, profiles,
    /// account label and the models the agent offers.
    pub read: String,
    /// Backend function that applies one change to a staged copy of one
    /// file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<String>,
    /// The changes `edit` makes, from [`PROVIDER_OPERATIONS`]; Core refuses
    /// any other before calling the plugin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operations: Vec<String>,
    /// Who keeps the list of custom providers.
    #[serde(default, skip_serializing_if = "ListKeptBy::is_cli")]
    pub list_kept_by: ListKeptBy,
    /// Whether `edit` saves the request headers that `addProvider` and
    /// `updateProvider` carry. Header values are write-only, like keys.
    #[serde(default, skip_serializing_if = "is_false")]
    pub edits_headers: bool,
    /// Backend function that reaches a provider over the network for the
    /// user: it lists the models the provider serves, or sends it the
    /// smallest request its protocol takes, with the key and headers the
    /// plugin keeps for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<String>,
    /// The requests `probe` answers, from [`PROVIDER_PROBES`]; Core refuses
    /// any other before calling the plugin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<String>,
}

impl ProvidersDeclaration {
    /// What the catalog and the install review show of the declaration: the
    /// changes `edit` makes and, when declared, the probes and whether
    /// headers are saved. Function IDs stay inside Core.
    pub fn summary(&self) -> Value {
        let mut summary = json!({ "operations": self.operations });
        if !self.probes.is_empty() {
            summary["probes"] = json!(self.probes);
        }
        if self.edits_headers {
            summary["editsHeaders"] = json!(true);
        }
        summary
    }
}

/// Who keeps an agent's list of custom providers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ListKeptBy {
    /// The CLI's configuration holds every provider, each with its key.
    #[default]
    Cli,
    /// The CLI's configuration holds one active custom endpoint; Lithe keeps
    /// the providers the user saved, without keys, and hands the chosen one
    /// to the plugin's `edit` on `setProvider`. The plugin keeps each key in
    /// its own credentials.
    Lithe,
}

impl ListKeptBy {
    /// Whether this is the default, which a manifest leaves out.
    pub fn is_cli(&self) -> bool {
        *self == Self::Cli
    }
}

/// A path given as root candidates; the first that resolves is used.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RootsDeclaration {
    /// Path candidates, written like session roots.
    pub roots: Vec<String>,
}

/// One configuration file in the CLI's own format.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigurationFileDeclaration {
    /// The file's ID, unique within the agent.
    pub id: String,
    /// Path candidates, written like session roots.
    pub roots: Vec<String>,
}

/// The backend function that answers a native session's command line.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeDeclaration {
    /// The backend function that answers the launch arguments.
    pub function: String,
    /// How long Core waits for that function; see
    /// [`NativeDeclaration::timeout_milliseconds`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_milliseconds: Option<u64>,
    /// The image types the CLI takes as images in a prompt, from
    /// [`IMAGE_TYPES`]. Core sends any other attachment, and every attachment
    /// when this is empty, as a file link.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_types: Vec<String>,
}

/// The image types a prompt may carry as images. Core reads each attachment's
/// first bytes to tell its type, so only types with a fixed signature are
/// listed.
pub const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

impl NativeDeclaration {
    /// How long Core waits for the launch function.
    pub fn timeout_milliseconds(&self) -> u64 {
        self.timeout_milliseconds
            .unwrap_or(DEFAULT_LAUNCH_TIMEOUT_MILLISECONDS)
    }
}

/// Fixed arguments Core passes to the agent's tool.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArgumentsDeclaration {
    /// The arguments, after the tool's path.
    pub arguments: Vec<String>,
}

/// The terminal form of an agent: the CLI's own interactive interface.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalDeclaration {
    /// The arguments that start a new session, after the tool's path. Fixed:
    /// they take no templates.
    pub arguments: Vec<String>,
    /// The arguments that continue one recorded session instead, after the
    /// tool's path. Every occurrence of [`SESSION_ID_PLACEHOLDER`] is replaced
    /// by the session's ID; it must occur at least once, and no other `${`
    /// may appear. Absent when the CLI cannot continue a session this way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_arguments: Option<Vec<String>>,
}

/// The template of `terminal.resumeArguments` that stands for the ID of the
/// session to continue.
pub const SESSION_ID_PLACEHOLDER: &str = "${sessionID}";

/// Longest session ID Core puts on a command line, in bytes. It matches the
/// longest ID the session cache keeps.
pub const MAX_RESUMABLE_SESSION_ID_BYTES: usize = 256;

/// Whether `session_id` can go on a command line as part of one argument
/// without quoting in any shell Lithe writes for, and without a CLI reading
/// it as an option: ASCII letters, digits, `.`, `_`, `:` and `-`, not
/// starting with `-`. IDs come from the agent's own files through its plugin,
/// so Core checks them before it builds a command from them.
pub fn is_resumable_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= MAX_RESUMABLE_SESSION_ID_BYTES
        && !session_id.starts_with('-')
        && session_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

/// The arguments that continue `session_id` in the terminal form of `agent`,
/// or `None` when the agent declares no `terminal.resumeArguments` or the ID
/// is not [resumable](is_resumable_session_id).
pub fn resume_arguments(agent: &AgentDeclaration, session_id: &str) -> Option<Vec<String>> {
    let template = agent.terminal.as_ref()?.resume_arguments.as_ref()?;
    if !is_resumable_session_id(session_id) {
        return None;
    }
    Some(
        template
            .iter()
            .map(|argument| argument.replace(SESSION_ID_PLACEHOLDER, session_id))
            .collect(),
    )
}

/// How the user updates the agent's CLI: arguments for its own tool, such
/// as `update`. A CLI without a self-update command declares none.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateDeclaration {
    /// The arguments of the update command, after the tool's path.
    pub arguments: Vec<String>,
}

/// How Core learns the newest version of the agent's CLI: a backend
/// function, because only the plugin knows where the CLI is published and
/// how its installation updates. Core calls it only when the host asks, at
/// most once per check interval unless the user asks again.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LatestVersionDeclaration {
    /// The backend function that answers the newest version.
    pub function: String,
}

/// How the user installs the agent's CLI when it is missing. The commands
/// that install it are the plugin's command installers for the commands of
/// the agent's tool; this adds the page that explains it.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstallDeclaration {
    /// An `https` page about installing the CLI, which the host opens only
    /// when the user clicks it; see [`is_page_url`].
    pub url: String,
}

/// Longest page URL an agent declaration or a latest-version answer may
/// carry, in bytes.
pub const MAX_PAGE_URL_BYTES: usize = 2048;

/// Whether `url` is a page Lithe may open in the browser for the user: an
/// `https` URL with a host, no user or password and no fragment, without a
/// space or control character, at most [`MAX_PAGE_URL_BYTES`]. A query is
/// allowed. The host opens it only on the user's click.
pub fn is_page_url(url: &str) -> bool {
    if url.len() > MAX_PAGE_URL_BYTES
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '#')
    {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    let host = authority.strip_prefix('[').map_or_else(
        || authority.split(':').next().unwrap_or_default(),
        |v6| v6.split(']').next().unwrap_or_default(),
    );
    !authority.contains('@') && !host.is_empty()
}

/// The format of a session source's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionFormat {
    /// One JSON value per line.
    JsonLines,
}

/// One directory of an agent's session files.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionSourceDeclaration {
    /// The source's ID, unique within the agent.
    pub id: String,
    /// Revision of this source's scan output. Omitted by legacy plugins.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parser_version"
    )]
    pub parser_version: Option<std::num::NonZeroU32>,
    /// Root candidates. The first one whose variables all resolve is used.
    pub roots: Vec<String>,
    /// Root-relative glob patterns of the files to read.
    pub include: Vec<String>,
    /// Format consumed by scan and read, after any conversion.
    pub format: SessionFormat,
    /// Backend function returning a full snapshot of the matched raw inputs.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_present"
    )]
    pub convert: Option<String>,
    /// Only converters may opt into paged snapshots. Absence selects one-shot conversion.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_present"
    )]
    pub paged: Option<bool>,
    /// Backend function that parses new lines of one file.
    pub scan: String,
    /// Backend function that turns a byte range of one file into messages.
    pub read: String,
}

// Explicit null is not an omitted conversion field.
fn deserialize_present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

// A missing revision is allowed, but an explicit value must be a positive integer.
fn deserialize_parser_version<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<std::num::NonZeroU32>, D::Error> {
    let number = f64::deserialize(deserializer)?;
    if number.fract() != 0.0 || !(1.0..=f64::from(u32::MAX)).contains(&number) {
        return Err(serde::de::Error::custom(
            "expected a positive 32-bit integer",
        ));
    }
    Ok(std::num::NonZeroU32::new(number as u32))
}

/// What the rest of the manifest offers the agents.
pub struct DeclarationContext<'a> {
    /// The plugin's `requiresTools`.
    pub required_tools: &'a BTreeSet<String>,
    /// Whether the plugin declares a backend, the only process that serves
    /// launch, conversion, scan and read functions.
    pub has_backend: bool,
}

impl AgentDeclaration {
    /// Whether Core starts the backend for this agent: a native session, a
    /// session source, configuration files, the latest version or a usage
    /// function are served by backend functions. A terminal or ACP agent
    /// alone runs only its tool.
    pub fn needs_backend(&self) -> bool {
        self.native.is_some()
            || !self.session_sources.is_empty()
            || self.latest_version.is_some()
            || self.configuration.as_ref().is_some_and(|configuration| {
                configuration.read.is_some() || configuration.providers.is_some()
            })
            || self
                .usage
                .as_ref()
                .is_some_and(UsageDeclaration::has_function)
    }
}

/// The activation event that starts the backend for `agent`, declared by
/// every agent that [needs the backend](AgentDeclaration::needs_backend).
pub fn activation_event(agent: &AgentDeclaration) -> String {
    format!("{ON_AGENT_PREFIX}{}", agent.id)
}

/// Whether any agent needs the backend.
pub fn uses_backend(agents: &[AgentDeclaration]) -> bool {
    agents.iter().any(AgentDeclaration::needs_backend)
}

/// Whether any agent declares configuration, which needs
/// `agents.configuration`.
pub fn has_configuration(agents: &[AgentDeclaration]) -> bool {
    agents.iter().any(|agent| agent.configuration.is_some())
}

/// Whether any agent has a native session, which needs `agents.native`.
pub fn has_native(agents: &[AgentDeclaration]) -> bool {
    agents.iter().any(|agent| agent.native.is_some())
}

/// Checks the section and sorts it by agent ID.
pub fn validate_declarations(
    agents: &mut [AgentDeclaration],
    context: &DeclarationContext<'_>,
) -> Validation<()> {
    if agents.len() > MAX_AGENTS {
        return Err(invalid(
            "agents",
            format!("A plugin declares at most {MAX_AGENTS} agents."),
        ));
    }
    let mut ids = BTreeSet::new();
    for (index, agent) in agents.iter().enumerate() {
        let field = format!("agents[{index}]");
        if !is_short_id(&agent.id) {
            return Err(invalid(
                format!("{field}.id"),
                "An agent ID uses lowercase letters, digits and hyphens.",
            ));
        }
        if !ids.insert(agent.id.as_str()) {
            return Err(invalid(
                format!("{field}.id"),
                "An agent is declared more than once.",
            ));
        }
        check_display_name(&agent.display_name, &format!("{field}.displayName"))?;
        if let Some(icon) = &agent.icon {
            icon.validate_at(&format!("{field}.icon"))?;
        }
        if !context.required_tools.contains(&agent.tool) {
            return Err(invalid(
                format!("{field}.tool"),
                "An agent's tool must be one of the plugin's requiresTools.",
            ));
        }
        if agent.native.is_none() && agent.acp.is_none() && agent.terminal.is_none() {
            return Err(invalid(
                field.clone(),
                "An agent declares at least one of native, acp and terminal.",
            ));
        }
        if let Some(native) = &agent.native {
            if !is_function_id(&native.function) {
                return Err(invalid(
                    format!("{field}.native.function"),
                    "A launch function ID is dot-separated lowerCamelCase segments.",
                ));
            }
            if let Some(timeout) = native.timeout_milliseconds {
                if !(MIN_LAUNCH_TIMEOUT_MILLISECONDS..=MAX_LAUNCH_TIMEOUT_MILLISECONDS)
                    .contains(&timeout)
                {
                    return Err(invalid(
                        format!("{field}.native.timeoutMilliseconds"),
                        "A launch timeout is between 1000 and 120000 milliseconds.",
                    ));
                }
            }
            let mut types = BTreeSet::new();
            for kind in &native.image_types {
                if !IMAGE_TYPES.contains(&kind.as_str()) || !types.insert(kind.as_str()) {
                    return Err(invalid(
                        format!("{field}.native.imageTypes"),
                        "Image types are distinct values of image/png, image/jpeg, image/gif and image/webp.",
                    ));
                }
            }
        }
        if let Some(acp) = &agent.acp {
            check_arguments(&acp.arguments, &format!("{field}.acp.arguments"))?;
        }
        if let Some(terminal) = &agent.terminal {
            check_arguments(&terminal.arguments, &format!("{field}.terminal.arguments"))?;
            if let Some(resume) = &terminal.resume_arguments {
                check_resume_arguments(resume, &format!("{field}.terminal.resumeArguments"))?;
            }
        }
        if let Some(update) = &agent.update {
            check_arguments(&update.arguments, &format!("{field}.update.arguments"))?;
            if update.arguments.is_empty() {
                return Err(invalid(
                    format!("{field}.update.arguments"),
                    "An update runs the tool with at least one argument.",
                ));
            }
        }
        if let Some(latest) = &agent.latest_version {
            if !is_function_id(&latest.function) {
                return Err(invalid(
                    format!("{field}.latestVersion.function"),
                    "A latest-version function ID is dot-separated lowerCamelCase segments.",
                ));
            }
        }
        if let Some(install) = &agent.install {
            if !is_page_url(&install.url) {
                return Err(invalid(
                    format!("{field}.install.url"),
                    "An install page is an https URL with a host, without a user, password, fragment, space or control character, at most 2048 bytes.",
                ));
            }
        }
        check_session_sources(&agent.session_sources, &field)?;
        if let Some(configuration) = &agent.configuration {
            check_configuration(configuration, &format!("{field}.configuration"))?;
        }
        if let Some(usage) = &agent.usage {
            check_usage(usage, &format!("{field}.usage"))?;
        }
        if agent.needs_backend() && !context.has_backend {
            return Err(invalid(
                field,
                "Native sessions, session sources, configuration files, the latest version and usage functions are served by the plugin backend.",
            ));
        }
    }
    agents.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(())
}

fn is_short_id(value: &str) -> bool {
    value.len() <= MAX_ID_BYTES
        && is_identifier(value)
        && !value.starts_with('-')
        && !value.ends_with('-')
}

/// Validates an agent display name: 1 to 64 characters without surrounding
/// spaces or control characters.
pub fn check_display_name(name: &str, field: &str) -> Validation<()> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.len() != name.len()
        || name.chars().count() > MAX_DISPLAY_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(invalid(
            field,
            "A display name is 1 to 64 characters without surrounding spaces or control characters.",
        ));
    }
    Ok(())
}

fn check_arguments(arguments: &[String], field: &str) -> Validation<()> {
    if arguments.len() > MAX_DECLARED_ARGUMENTS
        || arguments
            .iter()
            .any(|argument| argument.len() > MAX_DECLARED_ARGUMENT_BYTES || argument.contains('\0'))
    {
        return Err(invalid(
            field,
            "At most 64 arguments of at most 4 KiB each, without NUL, are allowed.",
        ));
    }
    Ok(())
}

/// Checks `terminal.resumeArguments`: the bounds of fixed arguments, the
/// session ID placeholder at least once, and no other template, so a later
/// template cannot be mistaken for literal text by an older Core.
fn check_resume_arguments(arguments: &[String], field: &str) -> Validation<()> {
    check_arguments(arguments, field)?;
    let names_session = arguments
        .iter()
        .any(|argument| argument.contains(SESSION_ID_PLACEHOLDER));
    let other_template = arguments
        .iter()
        .any(|argument| argument.replace(SESSION_ID_PLACEHOLDER, "").contains("${"));
    if !names_session || other_template {
        return Err(invalid(
            field,
            "Resume arguments name the session with ${sessionID} and use no other template.",
        ));
    }
    Ok(())
}

fn check_session_sources(
    sources: &[SessionSourceDeclaration],
    agent_field: &str,
) -> Validation<()> {
    if sources.len() > MAX_SESSION_SOURCES {
        return Err(invalid(
            format!("{agent_field}.sessionSources"),
            format!("An agent declares at most {MAX_SESSION_SOURCES} session sources."),
        ));
    }
    let mut ids = BTreeSet::new();
    for (index, source) in sources.iter().enumerate() {
        let field = format!("{agent_field}.sessionSources[{index}]");
        if !is_short_id(&source.id) {
            return Err(invalid(
                format!("{field}.id"),
                "A session source ID uses lowercase letters, digits and hyphens.",
            ));
        }
        if !ids.insert(source.id.as_str()) {
            return Err(invalid(
                format!("{field}.id"),
                "A session source is declared more than once.",
            ));
        }
        if source.roots.is_empty() || source.roots.len() > MAX_ROOTS {
            return Err(invalid(
                format!("{field}.roots"),
                format!("A session source has 1 to {MAX_ROOTS} root candidates."),
            ));
        }
        for (root_index, root) in source.roots.iter().enumerate() {
            parse_root(root).ok_or_else(|| {
                invalid(
                    format!("{field}.roots[{root_index}]"),
                    "A root starts with ${userHome} or ${env:NAME}, followed by relative path segments without `..`.",
                )
            })?;
        }
        if source.include.is_empty() || source.include.len() > MAX_INCLUDES {
            return Err(invalid(
                format!("{field}.include"),
                format!("A session source has 1 to {MAX_INCLUDES} include patterns."),
            ));
        }
        for (pattern_index, pattern) in source.include.iter().enumerate() {
            let relative = !pattern.is_empty()
                && !pattern.starts_with('/')
                && !pattern.contains('\\')
                && !pattern.contains('\0')
                && !pattern.split('/').any(|segment| segment == "..");
            if !relative || Glob::new(pattern).is_err() {
                return Err(invalid(
                    format!("{field}.include[{pattern_index}]"),
                    "An include pattern is a root-relative glob without `..`.",
                ));
            }
        }
        if source.paged.is_some() && source.convert.is_none() {
            return Err(invalid(
                format!("{field}.paged"),
                "Only a session source with a converter can declare paging.",
            ));
        }
        for (name, function) in [("scan", &source.scan), ("read", &source.read)]
            .into_iter()
            .chain(
                source
                    .convert
                    .as_ref()
                    .map(|function| ("convert", function)),
            )
        {
            if !is_function_id(function) {
                return Err(invalid(
                    format!("{field}.{name}"),
                    "A session function ID is dot-separated lowerCamelCase segments.",
                ));
            }
        }
    }
    Ok(())
}

fn check_roots(roots: &[String], field: &str) -> Validation<()> {
    if roots.is_empty() || roots.len() > MAX_ROOTS {
        return Err(invalid(
            field,
            format!("A path has 1 to {MAX_ROOTS} candidates."),
        ));
    }
    for (index, root) in roots.iter().enumerate() {
        let named = parse_root(root).is_some_and(|(_, segments)| !segments.is_empty());
        if !named {
            return Err(invalid(
                format!("{field}[{index}]"),
                "A configuration path starts with ${userHome} or ${env:NAME}, followed by at least one relative path segment without `..`.",
            ));
        }
    }
    Ok(())
}

fn check_configuration(configuration: &ConfigurationDeclaration, field: &str) -> Validation<()> {
    let documents = configuration.declared_documents();
    if configuration.instructions.is_none()
        && configuration.skills.is_none()
        && configuration.files.is_empty()
        && documents.is_empty()
    {
        return Err(invalid(
            field,
            "Configuration declares at least one of instructions, skills, files, subagents, commands and rules.",
        ));
    }
    if let Some(instructions) = &configuration.instructions {
        check_roots(&instructions.roots, &format!("{field}.instructions.roots"))?;
    }
    if let Some(skills) = &configuration.skills {
        check_roots(&skills.roots, &format!("{field}.skills.roots"))?;
    }
    if configuration.files.len() > MAX_CONFIGURATION_FILES {
        return Err(invalid(
            format!("{field}.files"),
            format!("An agent declares at most {MAX_CONFIGURATION_FILES} configuration files."),
        ));
    }
    let mut ids = BTreeSet::new();
    for (index, file) in configuration.files.iter().enumerate() {
        let file_field = format!("{field}.files[{index}]");
        if !is_short_id(&file.id) {
            return Err(invalid(
                format!("{file_field}.id"),
                "A configuration file ID uses lowercase letters, digits and hyphens.",
            ));
        }
        if !ids.insert(file.id.as_str()) {
            return Err(invalid(
                format!("{file_field}.id"),
                "A configuration file is declared more than once.",
            ));
        }
        check_roots(&file.roots, &format!("{file_field}.roots"))?;
    }
    match (configuration.files.is_empty(), &configuration.read) {
        (false, None) if configuration.providers.is_none() => {
            return Err(invalid(
                format!("{field}.read"),
                "Configuration files need a read function.",
            ))
        }
        (true, Some(_)) if documents.is_empty() => return Err(invalid(
            format!("{field}.read"),
            "A read function reads the declared configuration files, subagents, commands or rules.",
        )),
        _ => {}
    }
    if configuration.edit.is_some() && configuration.read.is_none() {
        return Err(invalid(
            format!("{field}.edit"),
            "An edit function needs configuration files and a read function.",
        ));
    }
    for (name, function) in [("read", &configuration.read), ("edit", &configuration.edit)] {
        if function
            .as_deref()
            .is_some_and(|function| !is_function_id(function))
        {
            return Err(invalid(
                format!("{field}.{name}"),
                "A configuration function ID is dot-separated lowerCamelCase segments.",
            ));
        }
    }
    if let Some(providers) = &configuration.providers {
        check_providers(providers, configuration, &format!("{field}.providers"))?;
    }
    if let Some(servers) = &configuration.mcp_servers {
        check_mcp_servers(servers, configuration, &format!("{field}.mcpServers"))?;
    }
    if let Some(hooks) = &configuration.hooks {
        check_hooks(hooks, configuration, &format!("{field}.hooks"))?;
    }
    for (category, declared) in documents {
        check_documents(
            declared,
            category,
            configuration,
            &format!("{field}.{category}"),
        )?;
    }
    Ok(())
}

/// Checks the directory of the document category `category`: read by the
/// `read` function, its roots, an extension of `.`-separated lowercase
/// ASCII letters and digits, and only the category's fields, each once.
fn check_documents(
    declared: &DocumentsDeclaration,
    category: &str,
    configuration: &ConfigurationDeclaration,
    field: &str,
) -> Validation<()> {
    if configuration.read.is_none() {
        return Err(invalid(
            field,
            "Subagents, commands and rules are what the read function reports.",
        ));
    }
    check_roots(&declared.roots, &format!("{field}.roots"))?;
    let extension = &declared.extension;
    if extension.is_empty()
        || extension.len() > MAX_DOCUMENT_EXTENSION_BYTES
        || !extension.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
    {
        return Err(invalid(
            format!("{field}.extension"),
            "An extension is 1 to 32 bytes of lowercase ASCII letters and digits in parts joined by single dots, without the leading dot.",
        ));
    }
    check_distinct_of(
        &declared.fields,
        document_fields(category).unwrap_or_default(),
        &format!("{field}.fields"),
        "A field is one the contract gives this category, listed once.",
    )
}

/// Checks `configuration.hooks`: only the events of [`HOOK_EVENTS`], each
/// under a distinct event of the CLI, and only the matchers each takes, each
/// under a distinct matcher of the CLI. Distinct names are what lets a
/// CLI's hook read back as exactly one portable hook.
fn check_hooks(
    hooks: &HooksDeclaration,
    configuration: &ConfigurationDeclaration,
    field: &str,
) -> Validation<()> {
    if configuration.read.is_none() {
        return Err(invalid(
            field,
            "Hook events describe the hooks the read function reports.",
        ));
    }
    if hooks.events.is_empty() {
        return Err(invalid(
            format!("{field}.events"),
            "Hooks declare at least one portable event.",
        ));
    }
    let mut events = BTreeSet::new();
    for (portable, declared) in &hooks.events {
        // An unknown key is the manifest's own text: the field stops before
        // it.
        let Some(kinds) = hook_event_matchers(portable) else {
            return Err(invalid(
                format!("{field}.events"),
                "A portable hook event is turn-end, after-tool, before-tool, prompt-submit or session-start.",
            ));
        };
        let event_field = format!("{field}.events.{portable}");
        if !is_cli_hook_event(&declared.event) || !events.insert(declared.event.as_str()) {
            return Err(invalid(
                format!("{event_field}.event"),
                "A portable event is a distinct event of the CLI: 1 to 64 ASCII letters, digits and _.",
            ));
        }
        let mut matchers = BTreeSet::new();
        for (kind, matcher) in &declared.matchers {
            if !kinds.contains(&kind.as_str()) {
                return Err(invalid(
                    format!("{event_field}.matchers"),
                    "A tool event is narrowed to shell or edit, a session start to startup, resume, clear, compact or fork; other events take no matcher.",
                ));
            }
            if !is_cli_matcher(matcher) || !matchers.insert(matcher.as_str()) {
                return Err(invalid(
                    format!("{event_field}.matchers.{kind}"),
                    "A matcher is a distinct CLI matcher of 1 to 256 characters without surrounding spaces or control characters.",
                ));
            }
        }
    }
    Ok(())
}

/// Whether `matcher` is a CLI's matcher a hooks declaration may give.
fn is_cli_matcher(matcher: &str) -> bool {
    !matcher.is_empty()
        && matcher.trim() == matcher
        && matcher.chars().count() <= MAX_HOOK_MATCHER_CHARS
        && !matcher.chars().any(char::is_control)
}

fn check_mcp_servers(
    servers: &McpServersDeclaration,
    configuration: &ConfigurationDeclaration,
    field: &str,
) -> Validation<()> {
    if configuration.read.is_none() {
        return Err(invalid(
            field,
            "MCP server support describes the servers the read function reports.",
        ));
    }
    if let Some(transports) = &servers.transports {
        if transports.is_empty() {
            return Err(invalid(
                format!("{field}.transports"),
                "A CLI takes at least one transport; leave transports out for all of them.",
            ));
        }
        check_distinct_of(
            transports,
            &MCP_TRANSPORTS,
            &format!("{field}.transports"),
            "A transport is stdio, http or sse, listed once.",
        )?;
    }
    check_distinct_of(
        &servers.fields,
        &MCP_SERVER_FIELDS,
        &format!("{field}.fields"),
        "A field is one of the contract's MCP server fields, listed once.",
    )
}

/// Checks that every value of `values` is one of `known`, each once.
fn check_distinct_of(
    values: &[String],
    known: &[&str],
    field: &str,
    message: &str,
) -> Validation<()> {
    let mut seen = BTreeSet::new();
    for (index, value) in values.iter().enumerate() {
        if !known.contains(&value.as_str()) || !seen.insert(value.as_str()) {
            return Err(invalid(format!("{field}[{index}]"), message));
        }
    }
    Ok(())
}

/// Checks `usage`: at least one feature, and function IDs.
fn check_usage(usage: &UsageDeclaration, field: &str) -> Validation<()> {
    if !usage.has_function() && !usage.custom_prices && !usage.rate_limit_alerts {
        return Err(invalid(
            field,
            "A usage declaration declares at least one feature.",
        ));
    }
    for (name, function) in [
        ("rateLimits", &usage.rate_limits),
        ("exchangeRates", &usage.exchange_rates),
    ] {
        if function
            .as_deref()
            .is_some_and(|function| !is_function_id(function))
        {
            return Err(invalid(
                format!("{field}.{name}"),
                "A usage function ID is dot-separated lowerCamelCase segments.",
            ));
        }
    }
    Ok(())
}

fn check_providers(
    providers: &ProvidersDeclaration,
    configuration: &ConfigurationDeclaration,
    field: &str,
) -> Validation<()> {
    if configuration.files.is_empty() {
        return Err(invalid(
            field,
            "Providers are read from the declared configuration files.",
        ));
    }
    for (name, function) in [
        ("read", Some(&providers.read)),
        ("edit", providers.edit.as_ref()),
        ("probe", providers.probe.as_ref()),
    ] {
        if function.is_some_and(|function| !is_function_id(function)) {
            return Err(invalid(
                format!("{field}.{name}"),
                "A providers function ID is dot-separated lowerCamelCase segments.",
            ));
        }
    }
    match (&providers.edit, providers.operations.is_empty()) {
        (Some(_), true) => {
            return Err(invalid(
                format!("{field}.operations"),
                "A providers edit function declares the changes it makes.",
            ))
        }
        (None, false) => {
            return Err(invalid(
                format!("{field}.edit"),
                "Provider operations need an edit function.",
            ))
        }
        _ => {}
    }
    let mut seen = BTreeSet::new();
    for (index, operation) in providers.operations.iter().enumerate() {
        if !PROVIDER_OPERATIONS.contains(&operation.as_str()) || !seen.insert(operation.as_str()) {
            return Err(invalid(
                format!("{field}.operations[{index}]"),
                "A provider operation is one of the contract's operations, listed once.",
            ));
        }
    }
    match (&providers.probe, providers.probes.is_empty()) {
        (Some(_), true) => {
            return Err(invalid(
                format!("{field}.probes"),
                "A providers probe function declares the requests it answers.",
            ))
        }
        (None, false) => {
            return Err(invalid(
                format!("{field}.probe"),
                "Provider probes need a probe function.",
            ))
        }
        _ => {}
    }
    let mut seen = BTreeSet::new();
    for (index, probe) in providers.probes.iter().enumerate() {
        if !PROVIDER_PROBES.contains(&probe.as_str()) || !seen.insert(probe.as_str()) {
            return Err(invalid(
                format!("{field}.probes[{index}]"),
                "A provider probe is one of the contract's probes, listed once.",
            ));
        }
    }
    if providers.edits_headers {
        // Core keeps no header value, so a list Lithe keeps could not hand
        // the plugin a saved provider's headers when it is chosen.
        let saves_providers = providers
            .operations
            .iter()
            .any(|op| op == "addProvider" || op == "updateProvider");
        if !saves_providers || providers.list_kept_by == ListKeptBy::Lithe {
            return Err(invalid(
                format!("{field}.editsHeaders"),
                "Headers are saved by addProvider or updateProvider where the CLI keeps the list of providers.",
            ));
        }
    }
    if providers
        .operations
        .iter()
        .any(|op| op == "setProviderModels")
    {
        // Core adds the provider's entry before it writes its models: into
        // the CLI's provider list, or into an entry Lithe keeps and the
        // plugin reflects in the CLI's own model menu.
        if !providers.operations.iter().any(|op| op == "addProvider") {
            return Err(invalid(
                format!("{field}.operations"),
                "setProviderModels comes with addProvider.",
            ));
        }
    }
    Ok(())
}

/// The first part of a root: where it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RootBase {
    UserHome,
    Environment(String),
}

/// Splits a root template into its base variable and relative segments.
fn parse_root(root: &str) -> Option<(RootBase, Vec<&str>)> {
    let (base, rest) = if let Some(rest) = root.strip_prefix(USER_HOME_VARIABLE) {
        (RootBase::UserHome, rest)
    } else {
        let inner = root.strip_prefix("${env:")?;
        let (name, rest) = inner.split_once('}')?;
        if !is_environment_name(name) {
            return None;
        }
        (RootBase::Environment(name.to_string()), rest)
    };
    if rest.contains('$') || rest.contains('\\') || rest.contains('\0') {
        return None;
    }
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    let segments: Vec<&str> = rest
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments
        .iter()
        .any(|segment| *segment == ".." || *segment == ".")
    {
        return None;
    }
    Some((base, segments))
}

/// The environment variables the session and configuration roots of `agent`
/// read, so the host passes only those to [`resolve_root`].
pub fn root_variables(agent: &AgentDeclaration) -> BTreeSet<String> {
    let configuration = agent.configuration.iter().flat_map(|configuration| {
        configuration
            .instructions
            .iter()
            .chain(configuration.skills.iter())
            .flat_map(|roots| roots.roots.iter())
            .chain(
                configuration
                    .files
                    .iter()
                    .flat_map(|file| file.roots.iter()),
            )
            .chain(
                configuration
                    .declared_documents()
                    .into_iter()
                    .flat_map(|(_, declared)| declared.roots.iter()),
            )
    });
    agent
        .session_sources
        .iter()
        .flat_map(|source| source.roots.iter())
        .chain(configuration)
        .filter_map(|root| match parse_root(root)?.0 {
            RootBase::Environment(name) => Some(name),
            RootBase::UserHome => None,
        })
        .collect()
}

/// Resolves the first root candidate whose variable has a value. An
/// environment variable that is unset or empty skips its candidate. `None`
/// when no candidate resolves.
pub fn resolve_root(
    roots: &[String],
    user_home: &str,
    environment: &BTreeMap<String, String>,
) -> Option<PathBuf> {
    roots.iter().find_map(|root| {
        let (base, segments) = parse_root(root)?;
        let mut path = match base {
            RootBase::UserHome => PathBuf::from(user_home),
            RootBase::Environment(name) => {
                let value = environment.get(&name)?.trim();
                if value.is_empty() {
                    return None;
                }
                PathBuf::from(value)
            }
        };
        if !path.is_absolute() {
            return None;
        }
        for segment in segments {
            path.push(segment);
        }
        Some(path)
    })
}

/// A checked launch answer of a native session: the arguments for the
/// agent's tool. The tool itself is not in the answer's control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeLaunch {
    /// The arguments, after the tool's path.
    pub arguments: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LaunchAnswer {
    executable: LaunchExecutable,
    #[serde(default)]
    arguments: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum LaunchExecutable {
    Tool { tool: String },
}

/// Checks what a native launch function answered for `agent`. The answer
/// may name only the agent's own tool and carries no environment.
pub fn decode_native_launch(agent: &AgentDeclaration, answer: Value) -> Validation<NativeLaunch> {
    if let Some(object) = answer.as_object() {
        if object.contains_key("environment") || object.contains_key("env") {
            return Err(PluginRejection::new(
                "plugin.agents.launchEnvironment",
                "An agent launch cannot set environment variables.",
            ));
        }
    }
    let answer: LaunchAnswer = serde_json::from_value(answer).map_err(|error| {
        PluginRejection::new(
            "plugin.agents.invalidLaunch",
            format!("The agent launch answer is malformed: {error}"),
        )
    })?;
    let LaunchExecutable::Tool { tool } = answer.executable;
    if tool != agent.tool {
        return Err(PluginRejection::new(
            "plugin.agents.undeclaredTool",
            "An agent launch runs only the agent's own tool.",
        ));
    }
    if answer.arguments.len() > MAX_LAUNCH_ARGUMENTS
        || answer
            .arguments
            .iter()
            .any(|argument| argument.len() > MAX_LAUNCH_ARGUMENT_BYTES || argument.contains('\0'))
    {
        return Err(PluginRejection::new(
            "plugin.agents.invalidLaunch",
            "At most 1024 arguments of at most 32 KiB each, without NUL, are allowed.",
        ));
    }
    Ok(NativeLaunch {
        arguments: answer.arguments,
    })
}

/// The params Core passes to a native launch function.
pub fn launch_params(agent_id: &str, cwd: &str, resume: Option<&str>) -> Value {
    let mut params = json!({ "agentID": agent_id, "cwd": cwd });
    if let Some(resume) = resume {
        params["resume"] = json!(resume);
    }
    params
}

/// What the host shows of one agent: its forms, how it updates and how it is
/// installed. The session and version functions stay inside Core.
/// `installers` are the IDs of the plugin's command installers that provide
/// a command of the agent's tool, which the manifest knows.
pub fn catalog_entry(plugin_id: &str, agent: &AgentDeclaration, installers: &[String]) -> Value {
    let mut entry = json!({
        "pluginID": plugin_id,
        "agentID": agent.id,
        "displayName": agent.display_name,
        "tool": agent.tool,
        "modes": modes(agent),
        "forms": forms(agent),
        "readsSessions": !agent.session_sources.is_empty(),
        "checksLatestVersion": agent.latest_version.is_some(),
    });
    if !installers.is_empty() || agent.install.is_some() {
        entry["install"] = json!({ "installers": installers });
        if let Some(install) = &agent.install {
            entry["install"]["url"] = json!(install.url);
        }
    }
    if let Some(configuration) = &agent.configuration {
        entry["configuration"] = json!({
            "instructions": configuration.instructions.is_some(),
            "skills": configuration.skills.is_some(),
            "files": !configuration.files.is_empty(),
            "editable": configuration.edit.is_some(),
        });
        if let Some(providers) = &configuration.providers {
            entry["configuration"]["providers"] = providers.summary();
        }
        if configuration.read.is_some() {
            entry["configuration"]["mcpServers"] = json!(configuration.mcp_server_support());
        }
        if let Some(hooks) = &configuration.hooks {
            entry["configuration"]["hooks"] = json!(hooks);
        }
        for (category, declared) in configuration.declared_documents() {
            entry["configuration"][category] = json!({ "fields": declared.fields });
        }
    }
    if let Some(icon) = &agent.icon {
        entry["icon"] = json!(icon);
    }
    if let Some(usage) = &agent.usage {
        entry["usage"] = json!({
            "rateLimits": usage.rate_limits.is_some(),
            "exchangeRates": usage.exchange_rates.is_some(),
            "customPrices": usage.custom_prices,
            "rateLimitAlerts": usage.rate_limit_alerts,
        });
    }
    if let Some(native) = agent.native.as_ref().filter(|n| !n.image_types.is_empty()) {
        entry["imageTypes"] = json!(native.image_types);
    }
    if let Some(terminal) = &agent.terminal {
        entry["terminalArguments"] = json!(terminal.arguments);
    }
    if let Some(update) = &agent.update {
        entry["update"] = json!(update);
    }
    let variables = root_variables(agent);
    if !variables.is_empty() {
        entry["sessionRootVariables"] = json!(variables);
    }
    entry
}

/// The programs an agent runs, for the install review: each form with its
/// fixed arguments, the update command, the function that looks up the
/// newest version over the network, and where its session records are read.
/// A native launch's arguments come from the backend at start, so the entry
/// names the function that decides them.
pub fn programs(agent: &AgentDeclaration) -> Vec<Value> {
    let entry = |form: &str| {
        json!({
            "kind": "agent",
            "agentID": agent.id,
            "tool": agent.tool,
            "form": form,
        })
    };
    let mut programs = Vec::new();
    if let Some(native) = &agent.native {
        let mut program = entry("native");
        program["launchFunction"] = json!(native.function);
        programs.push(program);
    }
    for (form, arguments) in [
        ("acp", agent.acp.as_ref().map(|acp| &acp.arguments)),
        ("terminal", agent.terminal.as_ref().map(|t| &t.arguments)),
        ("update", agent.update.as_ref().map(|u| &u.arguments)),
    ] {
        if let Some(arguments) = arguments {
            let mut program = entry(form);
            program["arguments"] = json!(arguments);
            // The review shows how a recorded session is continued too, with
            // the placeholder as declared.
            if let Some(resume) = agent
                .terminal
                .as_ref()
                .filter(|_| form == "terminal")
                .and_then(|terminal| terminal.resume_arguments.as_ref())
            {
                program["resumeArguments"] = json!(resume);
            }
            programs.push(program);
        }
    }
    // The backend reaches the network to look the version up, so the user
    // sees the function before installing the plugin.
    if let Some(latest) = &agent.latest_version {
        programs.push(json!({
            "kind": "agentLatestVersion",
            "agentID": agent.id,
            "tool": agent.tool,
            "function": latest.function,
        }));
    }
    for source in &agent.session_sources {
        let mut program = json!({
            "kind": "agentSessions",
            "agentID": agent.id,
            "tool": agent.tool,
            "source": source.id,
            "roots": source.roots,
            "include": source.include,
        });
        if let Some(convert) = &source.convert {
            program["convert"] = json!(convert);
            if source.paged == Some(true) {
                program["paged"] = json!(true);
            }
        }
        programs.push(program);
    }
    if let Some(configuration) = &agent.configuration {
        let mut program = json!({
            "kind": "agentConfiguration",
            "agentID": agent.id,
            "tool": agent.tool,
            "files": configuration
                .files
                .iter()
                .map(|file| json!({ "id": file.id, "roots": file.roots }))
                .collect::<Vec<_>>(),
            "editable": configuration.edit.is_some(),
        });
        if let Some(instructions) = &configuration.instructions {
            program["instructions"] = json!(instructions.roots);
        }
        if let Some(skills) = &configuration.skills {
            program["skills"] = json!(skills.roots);
        }
        // The review shows the probes too: they reach the network when the
        // user asks.
        if let Some(providers) = &configuration.providers {
            program["providers"] = providers.summary();
        }
        if let Some(servers) = &configuration.mcp_servers {
            program["mcpServers"] = json!(servers);
        }
        if let Some(hooks) = &configuration.hooks {
            program["hooks"] = json!(hooks);
        }
        for (category, declared) in configuration.declared_documents() {
            program[category] = json!({ "roots": declared.roots, "extension": declared.extension });
        }
        programs.push(program);
    }
    programs
}

/// The connection modes in the order Core prefers them.
fn modes(agent: &AgentDeclaration) -> Vec<&'static str> {
    let mut modes = Vec::new();
    if agent.native.is_some() {
        modes.push("native");
    }
    if agent.acp.is_some() {
        modes.push("acp");
    }
    modes
}

fn forms(agent: &AgentDeclaration) -> Vec<&'static str> {
    let mut forms = Vec::new();
    if agent.native.is_some() || agent.acp.is_some() {
        forms.push("conversation");
    }
    if agent.terminal.is_some() {
        forms.push("terminal");
    }
    forms
}

#[cfg(test)]
mod tests;
