//! Permission names, the set the contract knows, and the checks that tie each
//! declared contribution to its permission.

use super::*;

const PERMISSION_LANGUAGE_SERVER: &str = "languageServer.launch";

const PERMISSION_RUN: &str = "process.run";

const PERMISSION_TEST: &str = "process.test";

pub(crate) const PERMISSION_TERMINAL_PROVIDE: &str = "terminal.provide";

pub(crate) const PERMISSION_UI: &str = "ui.contribute";

/// Running the plugin's own scripts in a host-managed web view.
const PERMISSION_UI_WEB: &str = "ui.web";

/// Running a declared build system's executable: model, task, test, and
/// dependency commands.
const PERMISSION_BUILD: &str = "process.build";

/// Letting a VCS provider change the working copy and contact its server.
const PERMISSION_VCS: &str = "process.vcs";

/// Creating projects: writing template files, running scaffolding tools,
/// and downloading project archives.
const PERMISSION_PROJECT_GENERATE: &str = "project.generate";

/// Starting the plugin's own backend process.
const PERMISSION_BACKEND: &str = "backend.launch";

/// Supplying facts that can change the executable selected for a defined tool.
const PERMISSION_TOOLCHAINS: &str = "toolchains.provide";

/// Providing normalized shortcuts during an explicit import.
const PERMISSION_KEYMAPS: &str = "keymaps.provide";

/// Reading declared files from the explicitly selected import source.
const PERMISSION_KEYMAP_SOURCES: &str = "keymaps.readSelectedSources";

/// Letting the backend keep secrets in the host's credential store, private
/// to the plugin.
pub(crate) const PERMISSION_CREDENTIALS: &str = "credentials.store";

/// Letting the backend list the open workspaces and read their folders and
/// its per-workspace state directory.
pub(crate) const PERMISSION_WORKSPACE_METADATA: &str = "workspace.metadata";

/// Starting a debug session the plugin's adapter serves.
const PERMISSION_DEBUG_LAUNCH: &str = "debug.launch";

/// Attaching the plugin's adapter to a running process.
const PERMISSION_DEBUG_ATTACH: &str = "debug.attach";

/// Letting the backend start a debug session on one of its own adapters
/// (`lithe/host/debug/start`), a host-method permission of the backend.
const PERMISSION_DEBUG_START: &str = "debug.start";

/// Installing, after the user confirms each time, a command the plugin's
/// launches need with one of its required tools.
const PERMISSION_COMMAND_INSTALL: &str = "commands.install";

/// Downloading and installing the manifest's pinned runtime archives after
/// approval of the plugin installation or update.
const PERMISSION_RUNTIME_INSTALL: &str = "runtimes.install";

const KNOWN_PERMISSIONS: &[&str] = &[
    lithe_plugin_agents::PERMISSION_AGENTS_CONFIGURATION,
    lithe_plugin_agents::PERMISSION_AGENTS_RUN,
    lithe_plugin_agents::PERMISSION_AGENTS_SESSIONS,
    PERMISSION_BACKEND,
    PERMISSION_BUILD,
    PERMISSION_COMMAND_INSTALL,
    PERMISSION_CREDENTIALS,
    PERMISSION_DEBUG_ATTACH,
    PERMISSION_DEBUG_LAUNCH,
    PERMISSION_LANGUAGE_SERVER,
    PERMISSION_KEYMAPS,
    PERMISSION_KEYMAP_SOURCES,
    PERMISSION_PROJECT_GENERATE,
    PERMISSION_RUN,
    PERMISSION_RUNTIME_INSTALL,
    PERMISSION_TEST,
    PERMISSION_TOOLCHAINS,
    PERMISSION_TERMINAL_PROVIDE,
    PERMISSION_UI,
    PERMISSION_UI_WEB,
    PERMISSION_VCS,
    PERMISSION_WORKSPACE_METADATA,
];

impl DeclarativePluginManifest {
    pub(crate) fn validate_permissions(&mut self) -> Validation<()> {
        for permission in &self.permissions {
            if !KNOWN_PERMISSIONS.contains(&permission.as_str())
                && !lithe_plugin_rpc::HOST_PERMISSIONS.contains(&permission.as_str())
            {
                return Err(PluginRejection::at(
                    "plugin.permission.unknown",
                    "permissions",
                    format!("The plugin requests an unknown permission: {permission}."),
                ));
            }
        }
        self.permissions = sorted_unique(std::mem::take(&mut self.permissions));
        let mut required = BTreeSet::new();
        if let Some(ui) = &self.ui {
            required.insert(PERMISSION_UI);
            if ui.tool_windows.iter().any(|window| window.web.is_some()) {
                required.insert(PERMISSION_UI_WEB);
            }
            // The host tells a custom editor which document it shows.
            if !ui.custom_editors.is_empty() {
                required.insert("documents.read");
            }
        }
        if self
            .ui
            .as_ref()
            .is_some_and(|ui| !ui.terminal_providers.is_empty())
        {
            required.insert(PERMISSION_TERMINAL_PROVIDE);
        } else if self
            .permissions
            .iter()
            .any(|p| p == PERMISSION_TERMINAL_PROVIDE)
        {
            return Err(invalid(
                "permissions",
                "terminal.provide requires a terminal provider.",
            ));
        }
        // A settings region that draws a view contributes UI like a window.
        if self.contributes.is_some() || self.setting_regions.iter().any(SettingRegion::has_view) {
            required.insert(PERMISSION_UI);
        }
        // A provider process of its own is a server process like a language
        // server, so it needs the same consent.
        if !self.language_servers.is_empty()
            || !self.vcs_providers.is_empty()
            || self
                .build_systems
                .iter()
                .any(lithe_build::BuildSystemDeclaration::starts_own_provider)
        {
            required.insert(PERMISSION_LANGUAGE_SERVER);
        }
        for provider in &self.execution_providers {
            if provider.run.is_some() {
                required.insert(PERMISSION_RUN);
            }
            if provider.test.is_some() {
                required.insert(PERMISSION_TEST);
            }
        }
        if !self.build_systems.is_empty() {
            required.insert(PERMISSION_BUILD);
        }
        if !self.toolchain_providers.is_empty() {
            required.insert(PERMISSION_TOOLCHAINS);
        } else if self
            .permissions
            .iter()
            .any(|permission| permission == PERMISSION_TOOLCHAINS)
        {
            return Err(invalid(
                "permissions",
                "toolchains.provide requires a toolchain provider.",
            ));
        }
        if !self.keymap_import_providers.is_empty() {
            required.insert(PERMISSION_KEYMAPS);
            required.insert(PERMISSION_KEYMAP_SOURCES);
        } else if self.permissions.iter().any(|permission| {
            permission == PERMISSION_KEYMAPS || permission == PERMISSION_KEYMAP_SOURCES
        }) {
            return Err(invalid(
                "permissions",
                "Shortcut import permissions require a shortcut import provider.",
            ));
        }
        if !self.vcs_providers.is_empty() {
            required.insert(PERMISSION_VCS);
        }
        if !self.debug_adapters.is_empty() {
            required.insert(PERMISSION_DEBUG_LAUNCH);
        }
        if lithe_debug::adapters::serves_attach(&self.debug_adapters) {
            required.insert(PERMISSION_DEBUG_ATTACH);
        } else if self
            .permissions
            .iter()
            .any(|p| p == PERMISSION_DEBUG_ATTACH)
        {
            return Err(invalid(
                "permissions",
                "debug.attach is used by an adapter that serves attach; declare one or remove the permission.",
            ));
        }
        if !self.run_configuration_types.is_empty() {
            required.insert("run.start");
            required.insert(PERMISSION_WORKSPACE_METADATA);
            if self
                .run_configuration_types
                .iter()
                .any(|kind| kind.supports_debug())
            {
                required.insert(PERMISSION_DEBUG_START);
            }
        }
        if self.ui.as_ref().is_some_and(|ui| !ui.new_items.is_empty()) {
            required.insert(PERMISSION_PROJECT_GENERATE);
            required.insert(PERMISSION_WORKSPACE_METADATA);
        }
        if !self.project_generators.is_empty() {
            required.insert(PERMISSION_PROJECT_GENERATE);
        }
        if !self.command_installers.is_empty() {
            required.insert(PERMISSION_COMMAND_INSTALL);
        } else if self
            .permissions
            .iter()
            .any(|p| p == PERMISSION_COMMAND_INSTALL)
        {
            return Err(invalid(
                "permissions",
                "commands.install is used by a command installer; declare one or remove the permission.",
            ));
        }
        if self.managed_runtimes.is_some() {
            required.insert(PERMISSION_RUNTIME_INSTALL);
        } else if self
            .permissions
            .iter()
            .any(|p| p == PERMISSION_RUNTIME_INSTALL)
        {
            return Err(invalid(
                "permissions",
                "runtimes.install requires managedRuntimes.",
            ));
        }
        if self.backend.is_some() {
            required.insert(PERMISSION_BACKEND);
        } else if self.permissions.iter().any(|p| p == PERMISSION_CREDENTIALS) {
            // Only a backend can use the store; listing the permission
            // without one would show the user a grant nothing exercises.
            return Err(invalid(
                "permissions",
                "credentials.store is used by a plugin backend; declare one or remove the permission.",
            ));
        }
        // Only the plugin backend receives workspace contexts, so the grant
        // the user reviewed would otherwise never be exercised.
        if self
            .permissions
            .iter()
            .any(|p| p == PERMISSION_WORKSPACE_METADATA)
            && self.backend.is_none()
        {
            return Err(invalid(
                "permissions",
                "workspace.metadata is used by the plugin backend; declare one or remove the permission.",
            ));
        }
        if self
            .permissions
            .iter()
            .any(|p| lithe_plugin_rpc::HOST_PERMISSIONS.contains(&p.as_str()))
            && self.backend.is_none()
        {
            return Err(invalid(
                "permissions",
                "Host API permissions require the plugin backend.",
            ));
        }
        // Actions and providers both read the live document they annotate.
        if self
            .permissions
            .iter()
            .any(|permission| permission == "editor.actions" || permission == "editor.providers")
            && !self
                .permissions
                .iter()
                .any(|permission| permission == "documents.read")
        {
            return Err(invalid(
                "permissions",
                "Editor actions and providers require documents.read for live snapshots.",
            ));
        }
        // `lithe/host/debug/start` names one of the plugin's own adapters, so
        // the grant is useless without one.
        if self
            .permissions
            .iter()
            .any(|permission| permission == PERMISSION_DEBUG_START)
            && self.debug_adapters.is_empty()
        {
            return Err(invalid(
                "permissions",
                "debug.start starts the plugin's own debug adapters; declare one or remove the permission.",
            ));
        }
        self.require_agent_permissions(&mut required)?;
        // The backend reaches only the servers whose session fields expose
        // them; the grant without one would show the user a capability
        // nothing exercises.
        let language_server_request = lithe_plugin_rpc::PERMISSION_LANGUAGE_SERVER_REQUEST;
        if self
            .language_servers
            .iter()
            .any(|server| server.session.exposes_server())
        {
            required.insert(language_server_request);
        } else if self
            .permissions
            .iter()
            .any(|permission| permission == language_server_request)
        {
            return Err(invalid(
                "permissions",
                "languageServer.request is used by a server that lists requestMethods or forwardNotifications; declare one or remove the permission.",
            ));
        }
        for permission in required {
            if !self
                .permissions
                .iter()
                .any(|declared| declared == permission)
            {
                return Err(PluginRejection::at(
                    "plugin.permission.undeclared",
                    "permissions",
                    format!("The plugin uses {permission} without declaring the permission."),
                ));
            }
        }
        Ok(())
    }

    /// Ties `agents[]` to its permissions: running the agents' tools, reading
    /// their session files, translating native sessions and changing their
    /// configuration. A permission nothing exercises is refused.
    fn require_agent_permissions(&self, required: &mut BTreeSet<&'static str>) -> Validation<()> {
        let needs = [
            (
                lithe_plugin_agents::PERMISSION_AGENTS_RUN,
                !self.agents.is_empty(),
            ),
            (
                lithe_plugin_agents::PERMISSION_AGENTS_SESSIONS,
                self.agents
                    .iter()
                    .any(|agent| !agent.session_sources.is_empty()),
            ),
            (
                lithe_plugin_rpc::PERMISSION_AGENTS_NATIVE,
                lithe_plugin_agents::has_native(&self.agents),
            ),
            (
                lithe_plugin_agents::PERMISSION_AGENTS_CONFIGURATION,
                lithe_plugin_agents::has_configuration(&self.agents),
            ),
        ];
        for (permission, used) in needs {
            if used {
                required.insert(permission);
            } else if self.permissions.iter().any(|p| p == permission) {
                return Err(invalid(
                    "permissions",
                    format!("{permission} is declared, but no agent needs it."),
                ));
            }
        }
        Ok(())
    }
}
