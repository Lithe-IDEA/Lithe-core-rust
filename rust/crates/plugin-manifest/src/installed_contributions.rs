//! `plugins.installed.contributions`: the contribution catalog of installed
//! plugins, projected once from their validated manifests.
//!
//! A host reads each selected package's `plugin.json` and sends the bytes
//! here instead of decoding contribution sections itself. Core validates every
//! manifest, applies the contract defaults, filters and orders the entries,
//! and returns what each workbench surface lists: languages, search language
//! selectors, build systems, debug adapters, VCS providers, output link
//! matchers, cross-plugin function declarations, tool windows, application
//! windows, commands, commit actions, custom editors, file menus, agent plugins
//! and the Installed tab summaries. One manifest that fails validation is reported by
//! its index and contributes nothing; the others are unaffected.
//!
//! Lists whose order spans plugins (`toolWindows`, `windows`, `toolCommands`,
//! `commitActions`, `customEditors`, `fileMenus`, `agentPlugins`, `summaries`) are
//! sorted here and name their plugin by `pluginIndex`. Per-plugin sections keep the
//! order of the request, which is the host's installed-version selection order.

use super::ui_localization::{
    decode_contributions_localization, has_localizable_contributions, UiLocalization,
};
use super::*;
use lithe_plugin_model::settings::LocalizationRequest;

/// Most installed plugins one request may carry, matching
/// `plugins.installed.select`.
const MAX_PLUGINS: usize = 4096;

/// Largest grammar file the host reads for a language that declares one.
const MAX_GRAMMAR_BYTES: u64 = 16 << 20;

/// Largest standalone first-line metadata file the host reads for a language
/// without a grammar.
const MAX_FIRST_LINE_METADATA_BYTES: u64 = 4096;

const COMMAND: &str = "plugins.installed.contributions";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContributionsPayload {
    /// Interface language; absent returns the manifest titles unchanged.
    #[serde(default)]
    language: Option<String>,
    plugins: Vec<InstalledPlugin>,
}

/// One installed package as the host found it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstalledPlugin {
    /// The installed identity the host keys the package by.
    #[serde(rename = "pluginID")]
    plugin_id: String,
    /// The package's `plugin.json`, or `null` when the host could not read
    /// it. Such a plugin contributes nothing but keeps its summary row.
    manifest: Value,
    /// Packaged translation files the host read for `language`, by
    /// package-relative path (`l10n/<language>.json`); absent until the host
    /// reads the candidates Core names.
    #[serde(default)]
    localizations: Option<BTreeMap<String, String>>,
}

/// `plugins.installed.contributions`: projects the contribution catalog of
/// the installed plugins the host sends, in the shape the module
/// documentation describes and `rust/contracts/rust-core-api.md` specifies.
/// A malformed payload, an empty plugin ID, a missing `manifest` key or more
/// than 4096 plugins is `invalid_request`.
pub fn installed_contributions_command(payload: Value) -> Result<Value, CoreError> {
    let payload: ContributionsPayload = decode_payload(payload, COMMAND)?;
    if payload.plugins.len() > MAX_PLUGINS {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            format!("Invalid {COMMAND} payload"),
        )
        .with_details(format!("At most {MAX_PLUGINS} plugins are accepted.")));
    }
    if payload
        .plugins
        .iter()
        .any(|plugin| plugin.plugin_id.is_empty())
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            format!("Invalid {COMMAND} payload"),
        )
        .with_details("Every plugin needs a non-empty pluginID."));
    }
    let language = payload.language;
    let mut catalog = Catalog::default();
    for (index, plugin) in payload.plugins.into_iter().enumerate() {
        let localization =
            LocalizationRequest::new(language.as_deref(), plugin.localizations.as_ref()).map_err(
                |message| {
                    CoreError::new(
                        ErrorCode::InvalidRequest,
                        format!("Invalid {COMMAND} payload"),
                    )
                    .with_details(message)
                },
            )?;
        let manifest = match plugin.manifest {
            Value::Null => None,
            value => match validate_manifest_value(value) {
                Ok(manifest)
                    if manifest.id != plugin.plugin_id
                        && manifest
                            .ui
                            .as_ref()
                            .is_some_and(|ui| !ui.terminal_providers.is_empty()) =>
                {
                    let error = invalid(
                        "id",
                        "Installed terminal provider owner does not match the manifest.",
                    );
                    catalog
                        .rejected
                        .push(json!({ "index": index, "error": error }));
                    None
                }
                Ok(manifest) => Some(manifest),
                Err(error) => {
                    catalog
                        .rejected
                        .push(json!({ "index": index, "error": error }));
                    None
                }
            },
        };
        let ui_localization = match (localization, manifest.as_ref()) {
            (Some(request), Some(manifest)) if has_localizable_contributions(manifest) => {
                let (chosen, mut report) =
                    request.select_with(|text| decode_contributions_localization(text, manifest));
                report["pluginIndex"] = json!(index);
                report["pluginID"] = json!(&plugin.plugin_id);
                catalog.localizations.push(report);
                chosen
            }
            _ => None,
        };
        catalog.add(
            index,
            &plugin.plugin_id,
            manifest.as_ref(),
            ui_localization.as_ref(),
        );
    }
    Ok(catalog.finish())
}

/// The catalog while plugins are added, before the cross-plugin lists are
/// ordered.
#[derive(Default)]
struct Catalog {
    plugins: Vec<Value>,
    tool_windows: Vec<Ranked>,
    windows: Vec<Ranked>,
    tool_commands: Vec<Ranked>,
    commit_actions: Vec<Ranked>,
    new_items: Vec<Ranked>,
    custom_editors: Vec<Ranked>,
    file_menus: Vec<Ranked>,
    agent_plugins: Vec<(String, Value)>,
    summaries: Vec<(String, String, Value)>,
    localizations: Vec<Value>,
    rejected: Vec<Value>,
}

/// A tool window or command with the keys it is ordered by: plugin ID, the
/// declared `order`, then its own ID.
struct Ranked {
    plugin_id: String,
    order: i32,
    id: String,
    entry: Value,
}

impl Catalog {
    fn add(
        &mut self,
        index: usize,
        plugin_id: &str,
        manifest: Option<&DeclarativePluginManifest>,
        ui_localization: Option<&UiLocalization>,
    ) {
        let mut plugin = json!({ "pluginID": plugin_id });
        let name = manifest.map_or(plugin_id, |manifest| manifest.display_name.as_str());
        let mut summary = json!({ "pluginIndex": index, "pluginID": plugin_id });
        if let Some(manifest) = manifest {
            describe_runtime(&mut plugin, manifest);
            if let Some(contributes) = &manifest.contributes {
                if let Some(appearance) = contributes.appearance() {
                    plugin["contributes"] = appearance;
                }
                if !contributes.snippets.is_empty() {
                    plugin["snippets"] = json!(contributes.snippets);
                }
            }
            put(&mut plugin, "languages", languages(manifest));
            put(&mut plugin, "searchLanguages", search_languages(manifest));
            put(
                &mut plugin,
                "buildSystems",
                manifest
                    .build_systems
                    .iter()
                    .map(|system| {
                        let mut view = system.presentation();
                        if let Some(build_loc) = ui_localization.and_then(UiLocalization::build) {
                            build_loc.apply_to_presentation(&system.id, &mut view);
                        }
                        view
                    })
                    .collect(),
            );
            put(
                &mut plugin,
                "debugAdapters",
                manifest
                    .debug_adapters
                    .iter()
                    .map(lithe_debug::adapters::DebugAdapterDeclaration::presentation)
                    .collect(),
            );
            put(
                &mut plugin,
                "vcsProviders",
                manifest
                    .vcs_providers
                    .iter()
                    .map(|provider| {
                        let display_name = provider.display_name();
                        json!({ "id": provider.id, "displayName": display_name })
                    })
                    .collect(),
            );
            put(
                &mut plugin,
                "outputLinkMatchers",
                manifest
                    .output_link_matchers
                    .iter()
                    .map(|matcher| json!(matcher))
                    .collect(),
            );
            if let Some(functions) = &manifest.plugin_functions {
                plugin["functions"] = function_declarations(functions);
            }
            if let Some(extensions) = &manifest.plugin_extensions {
                plugin["pluginExtensions"] = json!(extensions);
            }
            if let Some(ui) = &manifest.ui {
                put(
                    &mut plugin,
                    "terminalProviders",
                    ui.terminal_providers
                        .iter()
                        .map(|provider| provider.presentation(plugin_id))
                        .collect(),
                );
            }
            self.add_ui(index, plugin_id, manifest, ui_localization);
            if let Some(agents) = agent_plugin(index, plugin_id, manifest, ui_localization) {
                self.agent_plugins.push((plugin_id.to_string(), agents));
            }
            describe(&mut summary, manifest, ui_localization);
        }
        self.plugins.push(plugin);
        self.summaries
            .push((name.to_lowercase(), plugin_id.to_string(), summary));
    }

    fn add_ui(
        &mut self,
        index: usize,
        plugin_id: &str,
        manifest: &DeclarativePluginManifest,
        ui_localization: Option<&UiLocalization>,
    ) {
        let Some(ui) = &manifest.ui else {
            return;
        };
        for window in &ui.tool_windows {
            let title = ui_localization
                .and_then(|l| l.tool_window_title(&window.id))
                .unwrap_or(window.title.as_str());
            let mut entry = json!({
                "pluginIndex": index,
                "pluginID": plugin_id,
                "pluginName": manifest.display_name,
                "id": window.id,
                "title": title,
                "placement": window.placement,
                "order": window.order,
            });
            if let Some(language_id) = &window.language_id {
                entry["languageID"] = json!(language_id);
            }
            if let Some(text) = &window.text {
                entry["text"] = json!(text);
            }
            if let Some(web) = &window.web {
                entry["web"] = json!(web.entry);
            }
            if let Some(view) = &window.view {
                entry["view"] = json!(view.function);
            }
            if let Some(native_view) = &window.native_view {
                entry["nativeView"] = json!(native_view);
            }
            if let Some(process_view) = &window.process_view {
                entry["processView"] = json!(process_view);
                if window.header == ToolWindowHeader::Plugin {
                    entry["header"] = json!(window.header);
                }
            }
            if let Some(icon) = &window.icon {
                entry["icon"] = json!(icon);
            }
            self.tool_windows.push(Ranked {
                plugin_id: plugin_id.to_string(),
                order: window.order,
                id: window.id.clone(),
                entry,
            });
        }
        for window in &ui.windows {
            let mut entry = json!(window);
            if let Some(title) = ui_localization.and_then(|l| l.window_title(&window.id)) {
                entry["title"] = json!(title);
            }
            entry["pluginIndex"] = json!(index);
            entry["pluginID"] = json!(plugin_id);
            entry["pluginName"] = json!(manifest.display_name);
            self.windows.push(Ranked {
                plugin_id: plugin_id.to_string(),
                order: 0,
                id: window.id.clone(),
                entry,
            });
        }
        for command in &ui.commands {
            let title = ui_localization
                .and_then(|l| l.command_title(&command.id))
                .unwrap_or(command.title.as_str());
            let mut entry = json!({
                "pluginIndex": index,
                "pluginID": plugin_id,
                "id": command.id,
                "title": title,
                "order": command.order,
                "placements": command.placements,
            });
            if let Some(window) = &command.tool_window_id {
                entry["toolWindowID"] = json!(window);
            }
            if let Some(window) = &command.window_id {
                entry["windowID"] = json!(window);
            }
            self.tool_commands.push(Ranked {
                plugin_id: plugin_id.to_string(),
                order: command.order,
                id: command.id.clone(),
                entry,
            });
        }
        for action in &ui.new_items {
            let mut item = action.clone();
            if let Some(strings) = ui_localization {
                if let Some(title) = strings.new_item_title(&item.id) {
                    title.clone_into(&mut item.title);
                }
                for variant in &mut item.variants {
                    if let Some(title) =
                        strings.new_item_title(&format!("{}.{}", item.id, variant.id))
                    {
                        title.clone_into(&mut variant.title);
                    }
                }
            }
            let mut entry = json!(item);
            entry["pluginIndex"] = json!(index);
            entry["pluginID"] = json!(plugin_id);
            self.new_items.push(Ranked {
                plugin_id: plugin_id.to_string(),
                order: action.order,
                id: action.id.clone(),
                entry,
            });
        }
        for action in &ui.commit_actions {
            let mut entry = json!(action);
            if let Some(title) = ui_localization.and_then(|l| l.commit_action_title(&action.id)) {
                entry["title"] = json!(title);
            }
            entry["pluginIndex"] = json!(index);
            entry["pluginID"] = json!(plugin_id);
            entry["pluginName"] = json!(manifest.display_name);
            self.commit_actions.push(Ranked {
                plugin_id: plugin_id.to_string(),
                order: action.order,
                id: action.id.clone(),
                entry,
            });
        }
        for editor in &ui.custom_editors {
            let mut entry = json!(editor);
            if let Some(title) = ui_localization.and_then(|l| l.custom_editor_title(&editor.id)) {
                entry["title"] = json!(title);
            }
            entry["pluginIndex"] = json!(index);
            entry["pluginID"] = json!(plugin_id);
            entry["pluginName"] = json!(manifest.display_name);
            self.custom_editors.push(Ranked {
                plugin_id: plugin_id.to_string(),
                order: editor.order,
                id: editor.id.clone(),
                entry,
            });
        }
        for menu in &ui.file_menus {
            let mut translated = menu.clone();
            if let Some(strings) = ui_localization {
                translated.translate(|id| strings.file_menu_item_title(id));
            }
            let mut entry = json!(translated);
            entry["pluginIndex"] = json!(index);
            entry["pluginID"] = json!(plugin_id);
            entry["pluginName"] = json!(manifest.display_name);
            self.file_menus.push(Ranked {
                plugin_id: plugin_id.to_string(),
                order: menu.order,
                id: menu.id.clone(),
                entry,
            });
        }
    }

    fn finish(mut self) -> Value {
        // Stable sorts: equal keys keep the request's order, so the result
        // depends only on the request.
        for list in [
            &mut self.tool_windows,
            &mut self.windows,
            &mut self.tool_commands,
            &mut self.commit_actions,
            &mut self.new_items,
            &mut self.custom_editors,
            &mut self.file_menus,
        ] {
            list.sort_by(|left, right| {
                (&left.plugin_id, left.order, &left.id).cmp(&(
                    &right.plugin_id,
                    right.order,
                    &right.id,
                ))
            });
        }
        self.agent_plugins
            .sort_by(|left, right| left.0.cmp(&right.0));
        // The Installed tab lists plugins by name, case-insensitively, then by
        // ID; a plugin without a readable manifest is named by its ID.
        self.summaries
            .sort_by(|left, right| (&left.0, &left.1).cmp(&(&right.0, &right.1)));
        let mut catalog = json!({
            "plugins": self.plugins,
            "toolWindows": self.tool_windows.into_iter().map(|ranked| ranked.entry).collect::<Vec<_>>(),
            "toolCommands": self.tool_commands.into_iter().map(|ranked| ranked.entry).collect::<Vec<_>>(),
            "agentPlugins": self.agent_plugins.into_iter().map(|(_, entry)| entry).collect::<Vec<_>>(),
            "summaries": self.summaries.into_iter().map(|(_, _, entry)| entry).collect::<Vec<_>>(),
            "rejected": self.rejected,
        });
        put(
            &mut catalog,
            "windows",
            self.windows
                .into_iter()
                .map(|ranked| ranked.entry)
                .collect(),
        );
        put(
            &mut catalog,
            "commitActions",
            self.commit_actions
                .into_iter()
                .map(|ranked| ranked.entry)
                .collect(),
        );
        put(
            &mut catalog,
            "newItems",
            self.new_items
                .into_iter()
                .map(|ranked| ranked.entry)
                .collect(),
        );
        put(
            &mut catalog,
            "customEditors",
            self.custom_editors
                .into_iter()
                .map(|ranked| ranked.entry)
                .collect(),
        );
        put(
            &mut catalog,
            "fileMenus",
            self.file_menus
                .into_iter()
                .map(|ranked| ranked.entry)
                .collect(),
        );
        put(&mut catalog, "localizations", self.localizations);
        catalog
    }
}

/// Sets `key` to `entries` when there are any, so an empty section is absent.
fn put(target: &mut Value, key: &str, entries: Vec<Value>) {
    if !entries.is_empty() {
        target[key] = Value::Array(entries);
    }
}

/// Each language with what the host reads from the package for it.
///
/// `grammar` names the file and the most bytes to read: the declared grammar,
/// which must exist, or the optional standalone first-line metadata
/// `grammars/<id>.first-line.json`, whose absence is not an error. The host
/// passes the text to `plugins.declarative.decodeGrammar`.
/// `requiresFirstLineMatch` is set when the language names no file extension
/// or file name: it can match a document only by its first line, so without
/// a decoded first-line pattern it matches nothing and the host reports it.
fn languages(manifest: &DeclarativePluginManifest) -> Vec<Value> {
    manifest
        .languages
        .iter()
        .map(|language| {
            let grammar = match &language.grammar {
                Some(grammar) => json!({
                    "path": grammar.path(),
                    "maxBytes": MAX_GRAMMAR_BYTES,
                    "required": true,
                }),
                None => json!({
                    "path": format!("grammars/{}.first-line.json", language.id),
                    "maxBytes": MAX_FIRST_LINE_METADATA_BYTES,
                    "required": false,
                }),
            };
            let mut entry = json!({ "id": language.id, "grammar": grammar });
            if !language.file_extensions.is_empty() {
                entry["fileExtensions"] = json!(language.file_extensions);
            }
            if !language.file_names.is_empty() {
                entry["fileNames"] = json!(language.file_names);
            }
            if let Some(configuration) = &language.configuration {
                entry["configuration"] = json!(configuration);
            }
            if language.file_extensions.is_empty() && language.file_names.is_empty() {
                entry["requiresFirstLineMatch"] = json!(true);
            }
            entry
        })
        .collect()
}

/// One selector per language server and the language it serves, in server
/// order: the files Search Everywhere may ask that server about, in the shape
/// `workspace.search` takes as `languageSources`. Project file names count as
/// file names here.
fn search_languages(manifest: &DeclarativePluginManifest) -> Vec<Value> {
    let mut sources = Vec::new();
    for server in &manifest.language_servers {
        for language in manifest
            .languages
            .iter()
            .filter(|language| language.id == server.language_id)
        {
            let mut file_names = language.file_names.clone();
            file_names.extend(language.project_file_names.iter().cloned());
            sources.push(json!({
                "languageId": language.id,
                "fileExtensions": language.file_extensions,
                "fileNames": file_names,
            }));
        }
    }
    sources
}

/// The plugin's `pluginFunctions`, with both lists always present.
fn function_declarations(functions: &lithe_plugin_functions::PluginFunctionsDeclaration) -> Value {
    let mut declared = json!(functions);
    for key in ["exports", "calls"] {
        if declared.get(key).is_none() {
            declared[key] = json!([]);
        }
    }
    declared
}

/// The agent plugin entry, present when the plugin takes part in API-45: it
/// declares agents or holds `agents.usage.read`. Session roots are kept as
/// written and listed once, first occurrence first; an icon is listed only
/// when it names a package file.
fn agent_plugin(
    index: usize,
    plugin_id: &str,
    manifest: &DeclarativePluginManifest,
    ui_localization: Option<&UiLocalization>,
) -> Option<Value> {
    let agents = manifest.agents();
    let reads_usage = manifest
        .permissions
        .iter()
        .any(|permission| permission == lithe_plugin_rpc::PERMISSION_AGENTS_USAGE);
    if agents.is_empty() && !reads_usage {
        return None;
    }
    let mut roots: Vec<&str> = Vec::new();
    let mut icons = serde_json::Map::new();
    let mut display_names = BTreeMap::new();
    for agent in agents {
        for root in agent
            .session_sources
            .iter()
            .flat_map(|source| &source.roots)
        {
            if !roots.contains(&root.as_str()) {
                roots.push(root);
            }
        }
        if let Some(icon) = agent.icon.as_ref().map(|icon| json!(icon)) {
            if icon.get("path").is_some() {
                icons.insert(agent.id.clone(), icon);
            }
        }
        if let Some(name) = ui_localization.and_then(|l| l.agent_display_name(&agent.id)) {
            display_names.insert(agent.id.as_str(), name);
        }
    }
    let mut entry = json!({
        "pluginIndex": index,
        "pluginID": plugin_id,
        "displayName": manifest.display_name,
        "agents": agents.iter().map(|agent| &agent.id).collect::<Vec<_>>(),
    });
    if !display_names.is_empty() {
        entry["agentDisplayNames"] = json!(display_names);
    }
    put(
        &mut entry,
        "permissions",
        manifest.permissions.iter().map(|p| json!(p)).collect(),
    );
    put(
        &mut entry,
        "sessionRoots",
        roots.into_iter().map(|root| json!(root)).collect(),
    );
    if !icons.is_empty() {
        entry["icons"] = Value::Object(icons);
    }
    Some(entry)
}

/// Only validated declarations may participate in activation, discovery or
/// launch. Keep the package key separate from the manifest's own identity.
fn describe_runtime(plugin: &mut Value, manifest: &DeclarativePluginManifest) {
    plugin["identity"] = json!({
        "id": manifest.id, "displayName": manifest.display_name, "version": manifest.version,
    });
    if manifest.backend.is_some() {
        plugin["hasBackend"] = json!(true);
    }
    if manifest.managed_runtimes.is_some() {
        plugin["hasManagedRuntimes"] = json!(true);
    }
    if !manifest.activation_events.is_empty() {
        plugin["activationEvents"] = json!(manifest.activation_events);
    }
    if !manifest.requires_tools.is_empty() {
        plugin["requiresTools"] = json!(manifest.requires_tools);
    }
    put(
        plugin,
        "toolchainProviderIDs",
        manifest
            .toolchain_providers
            .iter()
            .map(|provider| provider["id"].clone())
            .collect(),
    );
    put(plugin, "languageServers", manifest.language_servers.iter().map(|server| json!({
        "languageID": server.language_id,
        "backendLaunch": matches!(server.process.launch, LanguageServerLaunch::Backend { .. }),
    })).collect());
    if !manifest.agents.is_empty() {
        plugin["agentTools"] = Value::Object(
            manifest
                .agents
                .iter()
                .map(|agent| (agent.id.clone(), json!(agent.tool)))
                .collect(),
        );
    }
}

/// Fills the Installed tab summary: names, permissions, the settings count,
/// the capabilities in the order the detail shows them and how the plugin
/// draws its interface.
fn describe(
    summary: &mut Value,
    manifest: &DeclarativePluginManifest,
    ui_localization: Option<&UiLocalization>,
) {
    summary["name"] = json!(manifest.display_name);
    summary["vendor"] = json!(manifest.vendor.display_name);
    if !manifest.permissions.is_empty() {
        summary["permissions"] = json!(manifest.permissions);
    }
    let settings = manifest.settings.len() + manifest.setting_actions.len();
    if settings > 0 {
        summary["settings"] = json!(settings);
    }
    let language_title = |id: &str| {
        manifest
            .languages
            .iter()
            .find(|language| language.id == id && !language.display_name.is_empty())
            .map_or(id.to_string(), |language| language.display_name.clone())
    };
    let capability =
        |kind: &str, id: &str, title: &str| json!({ "kind": kind, "id": id, "title": title });
    let mut capabilities = Vec::new();
    for language in &manifest.languages {
        let mut entry = capability("language", &language.id, &language.display_name);
        if !language.file_extensions.is_empty() {
            entry["extensions"] = json!(language.file_extensions);
        }
        capabilities.push(entry);
    }
    for server in &manifest.language_servers {
        let mut entry = capability(
            "languageServer",
            &server.language_id,
            &language_title(&server.language_id),
        );
        match &server.process.launch {
            LanguageServerLaunch::SystemCommand { commands } => entry["commands"] = json!(commands),
            _ => entry["packaged"] = json!(true),
        }
        capabilities.push(entry);
    }
    for provider in &manifest.execution_providers {
        let title = language_title(&provider.language_id);
        if provider.run.is_some() {
            capabilities.push(capability("run", &provider.language_id, &title));
        }
        if provider.test.is_some() {
            capabilities.push(capability("test", &provider.language_id, &title));
        }
    }
    for system in &manifest.build_systems {
        let title = ui_localization
            .and_then(UiLocalization::build)
            .and_then(|build| build.system_display_name(&system.id))
            .unwrap_or_else(|| system.display_name());
        let mut entry = capability("buildSystem", &system.id, title);
        if system.task_count() > 0 {
            entry["tasks"] = json!(system.task_count());
        }
        capabilities.push(entry);
        if system.declares_runs() {
            capabilities.push(capability("run", &system.id, title));
        }
        if system.declares_tests() {
            capabilities.push(capability("test", &system.id, title));
        }
    }
    for adapter in &manifest.debug_adapters {
        capabilities.push(capability("debugger", &adapter.id, adapter.display_name()));
    }
    for generator in &manifest.project_generators {
        let mut entry = capability("projectTemplate", generator.id(), generator.display_name());
        if let Some(description) = generator.description() {
            entry["description"] = json!(description);
        }
        capabilities.push(entry);
    }
    if let Some(ui) = &manifest.ui {
        for provider in &ui.terminal_providers {
            capabilities.push(capability(
                "terminalProvider",
                &provider.id,
                &provider.title,
            ));
        }
        for window in &ui.tool_windows {
            let title = ui_localization
                .and_then(|l| l.tool_window_title(&window.id))
                .unwrap_or(window.title.as_str());
            capabilities.push(capability("toolWindow", &window.id, title));
        }
        for window in &ui.windows {
            let title = ui_localization
                .and_then(|l| l.window_title(&window.id))
                .unwrap_or(window.title.as_str());
            capabilities.push(capability("window", &window.id, title));
        }
        for command in &ui.commands {
            let title = ui_localization
                .and_then(|l| l.command_title(&command.id))
                .unwrap_or(command.title.as_str());
            capabilities.push(capability("command", &command.id, title));
        }
        for action in &ui.commit_actions {
            let title = ui_localization
                .and_then(|l| l.commit_action_title(&action.id))
                .unwrap_or(action.title.as_str());
            capabilities.push(capability("commitAction", &action.id, title));
        }
        for action in &ui.new_items {
            let title = ui_localization
                .and_then(|l| l.new_item_title(&action.id))
                .unwrap_or(action.title.as_str());
            capabilities.push(capability("newItem", &action.id, title));
        }
        for editor in &ui.custom_editors {
            let title = ui_localization
                .and_then(|l| l.custom_editor_title(&editor.id))
                .unwrap_or(editor.title.as_str());
            capabilities.push(capability("customEditor", &editor.id, title));
        }
        for item in ui.file_menus.iter().flat_map(|menu| &menu.items) {
            let title = ui_localization
                .and_then(|l| l.file_menu_item_title(&item.id))
                .unwrap_or(item.title.as_str());
            capabilities.push(capability("fileMenuItem", &item.id, title));
        }
    }
    for provider in &manifest.vcs_providers {
        capabilities.push(capability(
            "versionControl",
            &provider.id,
            provider.display_name(),
        ));
    }
    for agent in manifest.agents() {
        let title = ui_localization
            .and_then(|l| l.agent_display_name(&agent.id))
            .unwrap_or(agent.display_name.as_str());
        capabilities.push(capability("agent", &agent.id, title));
    }
    put(summary, "capabilities", capabilities);
    put(summary, "interfaces", interfaces(manifest));
}

/// The ways the plugin draws its own interface, each once and in this order:
/// `nativeView` for a native library, `processView` for its own process, `web`
/// for a page and `view` for a node tree the host draws. Tool windows,
/// application windows, settings regions and terminal providers count; a text
/// window, a keyword-only region and a command draw nothing of the plugin's
/// own.
fn interfaces(manifest: &DeclarativePluginManifest) -> Vec<Value> {
    let windows = || manifest.ui.iter().flat_map(|ui| &ui.tool_windows);
    let editors = || manifest.ui.iter().flat_map(|ui| &ui.custom_editors);
    let regions = &manifest.setting_regions;
    // A terminal provider always has a native library body.
    let terminal = manifest
        .ui
        .as_ref()
        .is_some_and(|ui| !ui.terminal_providers.is_empty());
    [
        (
            "nativeView",
            terminal
                || windows().any(|window| window.native_view.is_some())
                || editors().any(|editor| editor.native_view.is_some())
                || regions.iter().any(|region| region.native_view.is_some()),
        ),
        (
            "processView",
            windows().any(|window| window.process_view.is_some())
                || editors().any(|editor| editor.process_view.is_some())
                || manifest.ui.iter().any(|ui| !ui.windows.is_empty()),
        ),
        ("web", windows().any(|window| window.web.is_some())),
        (
            "view",
            windows().any(|window| window.view.is_some())
                || regions.iter().any(|region| region.view.is_some()),
        ),
    ]
    .into_iter()
    .filter(|(_, declared)| *declared)
    .map(|(kind, _)| json!(kind))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_actions_and_process_header_survive_manifest_validation() {
        let mut manifest: Value = serde_json::from_str(include_str!(
            "../../../../shared/plugins/contract/v1/fixtures/ui/process-view.plugin.json"
        ))
        .unwrap();
        let project_view = |manifest: &Value| {
            installed_contributions_command(json!({
                "plugins":[{"pluginID":manifest["id"],"manifest":manifest}]
            }))
            .unwrap()
        };
        let grants = validate_manifest_value(manifest.clone())
            .unwrap()
            .backend_host_services();
        for method in [
            "lithe/host/workspace/requestTrust",
            "lithe/host/workspace/openFolder",
            "lithe/host/editor/showWorkspaceChanges",
            "lithe/host/window/openSettings",
            "lithe/host/window/setViewBadge",
            "lithe/host/settings/watch",
        ] {
            assert!(grants.contains(&method), "{method}");
        }
        let catalog = project_view(&manifest);
        assert_eq!(catalog["rejected"], json!([]), "{catalog}");
        assert_eq!(catalog["toolWindows"][0]["header"], "plugin");
        manifest["ui"]["toolWindows"][0]["header"] = json!("host");
        assert!(project_view(&manifest)["toolWindows"][0]
            .get("header")
            .is_none());
        manifest["ui"]["toolWindows"][0]["header"] = json!("plugin");
        let window = manifest["ui"]["toolWindows"][0].as_object_mut().unwrap();
        window.remove("processView");
        window.insert("text".into(), json!("Notes"));
        assert_ne!(project_view(&manifest)["rejected"], json!([]));
    }

    fn project(manifest: Value) -> Value {
        installed_contributions_command(
            json!({"plugins":[{"pluginID":"dev.lithe.test.themes","manifest":manifest}]}),
        )
        .unwrap()
    }

    #[test]
    fn theme_only_packages_use_the_existing_consent_and_never_activate_a_provider() {
        let manifest: Value = serde_json::from_str(include_str!(
            "../../../../shared/plugins/contract/v1/fixtures/manifest/themes.plugin.json"
        ))
        .unwrap();
        let result = project(manifest.clone());
        assert_eq!(result["rejected"], json!([]), "{result}");
        assert_eq!(result["plugins"][0]["contributes"], manifest["contributes"]);
        assert_ne!(result["plugins"][0]["hasBackend"], true);
        for (field, value) in [
            ("permissions", json!([])),
            ("requires", json!({})),
            ("contributes", json!({})),
            (
                "contributes",
                json!({"themes":[manifest["contributes"]["themes"][0],manifest["contributes"]["themes"][0]]}),
            ),
            (
                "contributes",
                json!({"colors":[{"id":"../badge","description":"Invalid","light":"#abc","dark":"#abc"}]}),
            ),
        ] {
            let mut bad = manifest.clone();
            bad[field] = value;
            let rejected = project(bad);
            assert_eq!(
                rejected["rejected"].as_array().unwrap().len(),
                1,
                "{field}: {rejected}"
            );
            assert!(rejected["plugins"][0].get("contributes").is_none());
        }
    }

    #[test]
    fn declared_snippets_reach_the_catalog_without_an_empty_theme_section() {
        let manifest: Value = serde_json::from_str(include_str!(
            "../../../../shared/plugins/contract/v1/fixtures/manifest/snippets.plugin.json"
        ))
        .unwrap();
        let result = project(manifest.clone());
        assert_eq!(result["rejected"], json!([]), "{result}");
        let plugin = &result["plugins"][0];
        assert_eq!(plugin["snippets"], manifest["contributes"]["snippets"]);
        assert!(plugin.get("contributes").is_none());
    }
}
