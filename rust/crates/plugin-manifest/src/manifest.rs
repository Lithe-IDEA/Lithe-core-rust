//! The manifest model: `DeclarativePluginManifest`, the declarations it carries and
//! its accessors.

use super::*;

/// `plugin.json` schema version that identifies a declarative manifest.
pub const DECLARATIVE_MANIFEST_SCHEMA_VERSION: u32 = 0;

/// Most tool definitions one plugin may require.
pub(crate) const MAX_REQUIRED_TOOLS: usize = 32;

/// CPU architectures a host may report for `${arch}`.
pub(crate) const KNOWN_ARCHITECTURES: &[&str] = &["arm64", "x86_64"];

/// Root of a declarative `plugin.json`. Unknown fields are refused so a newer
/// manifest feature cannot be silently ignored by an older host.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeclarativePluginManifest {
    schema_version: u32,
    pub(crate) id: String,
    pub(crate) display_name: String,
    pub(crate) version: String,
    #[serde(rename = "pluginAPIVersion")]
    plugin_api_version: u32,
    /// Capability versions the manifest was written against; see
    /// `lithe_plugin_model::capabilities`.
    pub(crate) requires: Requires,
    pub(crate) vendor: PluginVendor,
    /// The plugin's source repository, `https://github.com/<owner>/<name>`.
    /// Together with the ID it tells two plugins of the same name apart: a run
    /// configuration document records it and refuses a plugin built elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) repository: Option<String>,
    #[serde(default)]
    pub(crate) permissions: Vec<String>,
    #[serde(default)]
    pub(crate) activation_events: Vec<String>,
    #[serde(default)]
    pub(crate) languages: Vec<LanguageDeclaration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ui: Option<UIContributions>,
    /// Data-only themes and plugin-scoped colors. No code runs to list them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) contributes: Option<lithe_theme::Contributions>,
    #[serde(default)]
    pub(crate) language_servers: Vec<LanguageServerDeclaration>,
    #[serde(default)]
    pub(crate) execution_providers: Vec<ExecutionProviderDeclaration>,
    /// User-adjustable options of the plugin; see `lithe_plugin_model::settings`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) settings: Vec<SettingDeclaration>,
    /// Buttons on settings pages that invoke the plugin's functions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) setting_actions: Vec<SettingAction>,
    /// Plugin-owned parts of settings pages: search keywords and an optional
    /// view; see `lithe_plugin_model::settings::SettingRegion`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) setting_regions: Vec<SettingRegion>,
    /// Project-level build tools the plugin describes. The shape and its
    /// validation live in `lithe_build`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) build_systems: Vec<lithe_build::BuildSystemDeclaration>,
    /// Run configurations planned by the plugin backend without build detection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) run_configuration_types: Vec<lithe_build::BackendRunType>,
    /// Version control systems the plugin implements. The shape and its
    /// validation live in `lithe_vcs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) vcs_providers: Vec<lithe_vcs::VcsProviderDeclaration>,
    /// Debug adapters the plugin implements. The shape and its validation
    /// live in `lithe_debug::adapters`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) debug_adapters: Vec<lithe_debug::adapters::DebugAdapterDeclaration>,
    /// How the host installs bare commands for system launches, agent tools
    /// and packaged build providers. See `command_installers`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) command_installers: Vec<crate::command_installers::CommandInstallerDeclaration>,
    /// Pinned runtime archives managed outside the installed package, with a
    /// backend resolver that owns tool-specific discovery and validation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) managed_runtimes: Option<crate::managed_runtimes::ManagedRuntimes>,
    /// Entries of the New Project window. The shape and its validation live
    /// in `lithe_project_generators`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) project_generators: Vec<lithe_project_generators::ProjectGeneratorDeclaration>,
    /// The plugin's own process serving its pages; see `lithe_plugin_backend`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) backend: Option<lithe_plugin_backend::BackendDeclaration>,
    /// Additional files or trees used only on the UI host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) local_only_paths: Vec<String>,
    /// Tool policies owned by plugins, never a host-maintained definition table.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) tool_definitions: Vec<Value>,
    /// Fact providers served by the plugin's existing backend process.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) toolchain_providers: Vec<Value>,
    /// Independent shortcut importers implemented by this plugin's backend.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) keymap_import_providers: Vec<lithe_plugin_keymap_import::ProviderDeclaration>,
    /// Tool-definition IDs the plugin's processes and Run requests name;
    /// hosts resolve them through plugin-owned toolchains.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) requires_tools: Vec<String>,
    /// Patterns that turn console output into links; see
    /// `lithe_plugin_output_links`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) output_link_matchers: Vec<lithe_plugin_output_links::OutputLinkMatcher>,
    /// Functions this plugin exports to other plugins and the exported
    /// functions it calls; see `lithe_plugin_functions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) plugin_functions: Option<lithe_plugin_functions::PluginFunctionsDeclaration>,
    /// Extension points this plugin offers and the points of other plugins it
    /// extends; see `lithe_plugin_extensions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) plugin_extensions: Option<lithe_plugin_extensions::PluginExtensionsDeclaration>,
    /// Agent command-line tools the plugin drives; see `lithe_plugin_agents`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) agents: Vec<lithe_plugin_agents::AgentDeclaration>,
}

/// UI supplied by plugins. The host owns every window shell: docking, title,
/// activity bar, order, visibility, layout and lifecycle. A window body is
/// text, web content that the host loads from the package into a sandboxed
/// web view inside that shell, or a plugin view the backend draws and the
/// host renders natively (see `lithe_plugin_ui`), or a native library view,
/// or a view the plugin's own process draws.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UIContributions {
    #[serde(default)]
    pub(crate) tool_windows: Vec<UIToolWindow>,
    /// Windows of their own, outside every workspace window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) windows: Vec<UIWindow>,
    #[serde(default)]
    pub(crate) commands: Vec<UICommand>,
    /// New file and directory proposals made by the plugin backend.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) new_items: Vec<new_items::NewItem>,
    /// Buttons beside the commit message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) commit_actions: Vec<commit_actions::UICommitAction>,
    /// Editors offered for the files their patterns name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) custom_editors: Vec<custom_editors::UICustomEditor>,
    /// Entries in the context menu of the files their patterns name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) file_menus: Vec<file_menus::UIFileMenu>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) terminal_providers: Vec<TerminalProvider>,
}

/// Who draws the title row in a docked tool window.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ToolWindowHeader {
    #[default]
    Host,
    Plugin,
}

impl ToolWindowHeader {
    fn is_host(&self) -> bool {
        *self == Self::Host
    }
}

/// A stable tool-window identity and exactly one body declaration.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UIToolWindow {
    pub(crate) id: String,
    pub(crate) title: String,
    /// Initial dock, or a root in the Project tree.
    pub(crate) placement: UIDock,
    /// Start this plugin's language server on first expansion of a Project root.
    #[serde(
        default,
        rename = "languageID",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) language_id: Option<String>,
    /// Sort rank within the dock; ties fall back to the identifier.
    #[serde(default)]
    pub(crate) order: i32,
    /// Plain text shown in the window body; the host never interprets markup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) text: Option<String>,
    /// The plugin's own page shown in the window body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) web: Option<UIWebContent>,
    /// Backend function that draws the window body as a plugin view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) view: Option<ViewDeclaration>,
    /// Package library and digest for a native tool-window body.
    #[serde(
        default,
        deserialize_with = "NativeView::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) native_view: Option<NativeView>,
    /// Body the plugin's own process draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) process_view: Option<ProcessView>,
    /// Only a process view can draw its own header.
    #[serde(default, skip_serializing_if = "ToolWindowHeader::is_host")]
    pub(crate) header: ToolWindowHeader,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<UIIcon>,
}

/// A window of the application rather than of a workspace, such as a manager
/// for things every project shares. The host creates it, shows at most one of
/// each, and keeps where the user put it; the plugin's process draws the body.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UIWindow {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) process_view: ProcessView,
    /// Size of the body when the window first opens; the host picks one when
    /// absent and prefers the size the user last gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<UIWindowSize>,
    /// Smallest size the user can give the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) minimum_size: Option<UIWindowSize>,
}

/// Size of a window body in points.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UIWindowSize {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// A page from the plugin package. The host serves only package files to it,
/// grants no network, navigation or storage, and talks to it through the
/// plugin web bridge, which reaches only this plugin's own declarations.
///
/// Note: the decision is recorded in .agents/notes/implemented/architecture/2026-10-18-plugin-web-content-in-host-windows.md
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UIWebContent {
    /// Package-relative HTML entry, e.g. `ui/index.html`.
    pub(crate) entry: String,
}

/// Where a tool window appears initially. Project roots belong to the project
/// browser and do not participate in the layout of independent docks.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum UIDock {
    Left,
    Bottom,
    Right,
    Project,
}

/// Opens one of this plugin's own windows, or runs on its backend.
/// Commands cannot invoke arbitrary host actions or execute a process.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UICommand {
    pub(crate) id: String,
    pub(crate) title: String,
    /// Absent for a command the plugin backend handles.
    #[serde(
        default,
        rename = "toolWindowID",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) tool_window_id: Option<String>,
    /// The `ui.windows` entry the command opens, instead of a tool window.
    #[serde(default, rename = "windowID", skip_serializing_if = "Option::is_none")]
    pub(crate) window_id: Option<String>,
    #[serde(default)]
    pub(crate) order: i32,
    pub(crate) placements: Vec<UICommandPlacement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<UIIcon>,
}

/// Host surface that may list a plugin command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum UICommandPlacement {
    CommandPalette,
    Toolbar,
    Menu,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PluginVendor {
    pub(crate) id: String,
    pub(crate) display_name: String,
    pub(crate) signature_requirement: SignatureRequirement,
    /// Optional trust for the host's sealed built-in copy only. Installation
    /// from every other origin still requires the primary publisher signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) bundled_signature_requirement: Option<SignatureRequirement>,
}

/// How a package proves its origin. `sameTeamAsHost` is only honored by a
/// host for packages shipped inside its own signed installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SignatureRequirement {
    SameTeamAsHost,
    PublisherPackage,
    /// Community package without a Lithe signature. Its integrity comes from
    /// the marketplace index checksum and its trust from the user's explicit
    /// confirmation, so the official namespace can never use it.
    None,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LanguageDeclaration {
    pub(crate) id: String,
    pub(crate) display_name: String,
    #[serde(default)]
    pub(crate) file_extensions: Vec<String>,
    #[serde(default)]
    pub(crate) file_names: Vec<String>,
    #[serde(default)]
    pub(crate) project_file_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dependencies: Option<DependencyDeclaration>,
    /// Syntax highlighting from a package file; see `lithe_plugin_grammar`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) grammar: Option<lithe_plugin_grammar::GrammarDeclaration>,
    /// Comment and bracket behavior of the editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) configuration: Option<lithe_plugin_grammar::LanguageConfiguration>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DependencyDeclaration {
    #[serde(default)]
    pub(crate) management_file_names: Vec<String>,
    #[serde(default)]
    pub(crate) project_dependency_paths: Vec<String>,
    #[serde(default)]
    pub(crate) project_binary_paths: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LanguageServerDeclaration {
    #[serde(rename = "languageID")]
    pub(crate) language_id: String,
    /// LSP `languageId` sent for documents; defaults to the language ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) language_identifier: Option<String>,
    #[serde(flatten)]
    pub(crate) process: ServerProcess,
    /// `languageServers` 1: whether the server runs code or configuration
    /// the workspace controls, such as build scripts it imports. Absent
    /// means it does, so the server starts only in a trusted workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) executes_project_code: Option<bool>,
    /// Reserved. Core implements no host integration: a language server's
    /// run, test and debug support comes from the plugin's own backend and
    /// providers, so any value is refused with `plugin.integration.unsupported`
    /// instead of loading without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) host_integration: Option<Value>,
    /// Settings the server reads through `workspace/configuration` and
    /// receives again in `workspace/didChangeConfiguration` whenever one of
    /// the settings it names changes. String values are templates like
    /// `initializationOptions`, and may also name settings whose `effect`
    /// is `immediate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) workspace_configuration: Option<Value>,
    /// Fields that govern what the plugin backend may send to its own server,
    /// how the host keeps the server's state, and which setting lists the
    /// workspace's excluded directories.
    #[serde(flatten)]
    pub(crate) session: lithe_plugin_language_servers::SessionDeclaration,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ExecutionProviderDeclaration {
    #[serde(rename = "languageID")]
    pub(crate) language_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) run: Option<RunTemplate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) test: Option<TestTemplate>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RunTemplate {
    pub(crate) executable: ExecutableDeclaration,
    pub(crate) arguments: Vec<ArgumentTemplate>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TestTemplate {
    #[serde(rename = "frameworkID")]
    pub(crate) framework_id: String,
    pub(crate) workspace_label: String,
    pub(crate) project_markers: Vec<String>,
    pub(crate) test_file_patterns: Vec<String>,
    pub(crate) executable: ExecutableDeclaration,
    pub(crate) workspace_arguments: Vec<ArgumentTemplate>,
    pub(crate) file_arguments: Vec<ArgumentTemplate>,
    pub(crate) test_case_arguments: Vec<ArgumentTemplate>,
}

/// Exactly one of a bare command resolved on the host's tool path or a
/// host-owned project toolchain ID such as `project-go`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ExecutableDeclaration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) toolchain: Option<String>,
}

/// One argv element. A conditional element is emitted only when the request
/// selects (or does not select) a file.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum ArgumentTemplate {
    Literal(String),
    Conditional {
        value: String,
        when: ArgumentCondition,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ArgumentCondition {
    FileSelected,
    NoFileSelected,
}

impl DeclarativePluginManifest {
    /// Stable plugin ID.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Package-relative HTML entry of this plugin's web tool window
    /// `window_id`, or `None` when the plugin declares no such web window.
    pub fn web_window_entry(&self, window_id: &str) -> Option<&str> {
        self.ui
            .as_ref()?
            .tool_windows
            .iter()
            .find(|window| window.id == window_id)?
            .web
            .as_ref()
            .map(|web| web.entry.as_str())
    }

    /// Plugin version, `major.minor.patch`.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The version of `capability` the manifest requires. Validation has
    /// already checked that every used capability is listed.
    pub(crate) fn capability_version(&self, capability: &str) -> u32 {
        self.requires.get(capability).copied().unwrap_or_default()
    }

    /// Normalized, sorted permission list.
    pub fn permissions(&self) -> &[String] {
        &self.permissions
    }

    /// Capability versions the manifest requires.
    pub fn requires(&self) -> &Requires {
        &self.requires
    }

    /// The agent command-line tools the plugin drives (plan API-45).
    pub fn agents(&self) -> &[lithe_plugin_agents::AgentDeclaration] {
        &self.agents
    }

    /// Host services the plugin's backend may request, sorted; empty without
    /// a backend. Each is granted by one permission or one declaration.
    pub(crate) fn backend_host_services(&self) -> Vec<&'static str> {
        let mut services = Vec::new();
        if self.backend.is_none() {
            return services;
        }
        if self.permissions.iter().any(|p| p == PERMISSION_CREDENTIALS) {
            services.push(lithe_plugin_backend::HOST_SERVICE_CREDENTIALS);
        }
        if self
            .permissions
            .iter()
            .any(|p| p == PERMISSION_WORKSPACE_METADATA)
        {
            services.push(lithe_plugin_backend::HOST_SERVICE_WORKSPACE);
        }
        for permission in &self.permissions {
            services.extend(lithe_plugin_rpc::methods_for_permission(permission));
        }
        // Calling another plugin's exported function takes no permission: the
        // declaration, and the receiver's own export, are the consent. The
        // service lets the backend ask Core to find and call a provider.
        if self
            .plugin_functions
            .as_ref()
            .is_some_and(lithe_plugin_functions::PluginFunctionsDeclaration::calls_any)
        {
            services.push(lithe_plugin_rpc::HOST_SERVICE_FUNCTIONS);
        }
        // Channels take no permission either: both plugins name the extension
        // point that connects them, and Core checks both declarations.
        if self.plugin_extensions.is_some() {
            services.push(lithe_plugin_rpc::HOST_SERVICE_CHANNELS);
        }
        // No permission for the place of a required tool either: a backend runs
        // as the user and could look for it. The host answers for these only.
        if !self.requires_tools.is_empty() {
            services.push(lithe_plugin_rpc::HOST_SERVICE_TOOLS);
        }
        services.sort_unstable();
        services.dedup();
        services
    }
}

impl DeclarativePluginManifest {
    /// All native contributions use the same package resource and review contract.
    pub(crate) fn native_views(&self) -> impl Iterator<Item = &NativeView> {
        self.native_surfaces().map(|(_, _, view)| view)
    }

    /// Every program the host may start on this plugin's behalf, in a stable
    /// order. Each entry carries everything that decides what actually runs:
    /// the executable plus its arguments, the language server's validation
    /// probe, and the run/test argument templates. An update that changes any
    /// of these, even with the same executable, is a new program and must be
    /// approved again.
    pub fn programs(&self) -> Vec<Value> {
        let mut programs = Vec::new();
        for server in &self.language_servers {
            let mut program = server.process.program(ServerRole::LanguageServer);
            program["languageID"] = json!(server.language_id);
            programs.push(program);
            programs.extend(server.process.runtime_programs());
        }
        for provider in &self.execution_providers {
            if let Some(run) = &provider.run {
                programs.push(json!({
                    "kind": "run",
                    "languageID": provider.language_id,
                    "executable": run.executable,
                    "arguments": run.arguments,
                }));
            }
            if let Some(test) = &provider.test {
                programs.push(json!({
                    "kind": "test",
                    "languageID": provider.language_id,
                    "executable": test.executable,
                    "workspaceArguments": test.workspace_arguments,
                    "fileArguments": test.file_arguments,
                    "testCaseArguments": test.test_case_arguments,
                }));
            }
        }
        for build_system in &self.build_systems {
            programs.extend(lithe_build::programs(build_system));
        }
        for provider in &self.vcs_providers {
            programs.extend(lithe_vcs::programs(provider));
        }
        for adapter in &self.debug_adapters {
            programs.extend(lithe_debug::adapters::programs(adapter));
        }
        for generator in &self.project_generators {
            programs.extend(lithe_project_generators::programs(generator));
        }
        if let Some(backend) = &self.backend {
            programs.extend(lithe_plugin_backend::programs(backend));
        }
        for action in &self.setting_actions {
            if let Some(helper) = action
                .source_editor
                .as_ref()
                .and_then(|editor| editor.remote_helper.as_ref())
            {
                programs.push(json!({
                    "kind": "settingsHelper",
                    "actionID": action.id,
                    "executable": helper.executable,
                    "arguments": helper.arguments,
                    "resources": helper.resources,
                }));
            }
        }
        for installer in &self.command_installers {
            programs.push(crate::command_installers::programs(installer));
        }
        if let Some(runtimes) = &self.managed_runtimes {
            programs.extend(runtimes.programs());
        }
        for agent in &self.agents {
            programs.extend(lithe_plugin_agents::programs(agent));
        }
        // Install review records the pins, not permission to load a library.
        // Declared dependencies are part of what the load runs, so a changed
        // dependency is a new program to approve.
        for native in self.native_views() {
            let mut program = json!({
                "kind": "nativeView",
                "library": native.library,
                "sha256": native.sha256,
            });
            if !native.dependencies.is_empty() {
                program["dependencies"] = json!(native.dependencies);
            }
            programs.push(program);
        }
        // Order by kind, then language or tool, then the full serialized
        // value as a total tie-breaker; duplicates (two servers needing the
        // same runtime) collapse to one entry.
        programs.sort_by_key(|program| {
            let text = |key: &str| program[key].as_str().unwrap_or_default().to_string();
            (
                text("kind"),
                text("languageID"),
                text("tool"),
                program.to_string(),
            )
        });
        programs.dedup();
        programs
    }
}
