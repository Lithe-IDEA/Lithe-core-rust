//! Where a plugin's native library runs: inside the host's own process or in a
//! helper process that can crash without it.
//!
//! The mode belongs to the library, not to the surface that happens to open it
//! first. Every surface of a manifest that pins one of the same digests gets
//! the same answer, so a library that runs isolated for one of them is never
//! mapped into the host by another. A mode that cannot be honoured is a
//! rejection; Core never answers with the other mode instead.

use super::*;

/// A kind of surface that a native library can draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SurfaceKind {
    ToolWindow,
    /// A terminal provider's sessions and its settings page.
    TerminalProvider,
    SettingRegion,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Surface {
    kind: SurfaceKind,
    id: String,
}

/// What a user may ask for. The effective mode is never `auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Preference {
    Auto,
    InProcess,
    Isolated,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Preferences {
    /// The user's choice for this plugin; absent means the default applies.
    plugin: Option<Preference>,
    /// The user's choice for every plugin without one of its own.
    default: Option<Preference>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    manifest: Value,
    surface: Surface,
    /// Kinds this host can run in a helper process on this platform.
    isolable: BTreeSet<SurfaceKind>,
    /// Kinds whose libraries `auto` isolates because the user is trying it.
    #[serde(default)]
    trial: BTreeSet<SurfaceKind>,
    #[serde(default)]
    preferences: Preferences,
}

/// Decide where the library behind one surface runs
/// (`plugins.nativeExecution.resolve`). The answer grants nothing: identity,
/// signature, permissions and consent are checked by the host as before.
pub fn resolve_native_execution_command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = decode_payload(payload, "plugins.nativeExecution.resolve")?;
    Ok(outcome(resolve(request).map(|plan| ("execution", plan))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OptionsRequest {
    manifest: Value,
    isolable: BTreeSet<SurfaceKind>,
    #[serde(default)]
    trial: BTreeSet<SurfaceKind>,
}

/// List the modes a user can choose for a whole plugin
/// (`plugins.nativeExecution.options`), so a host offers a choice only where
/// every answer to it works.
pub fn native_execution_options_command(payload: Value) -> Result<Value, CoreError> {
    let request: OptionsRequest = decode_payload(payload, "plugins.nativeExecution.options")?;
    Ok(outcome(options(request).map(|plan| ("options", plan))))
}

fn options(request: OptionsRequest) -> Validation<Value> {
    let manifest = validate_manifest_value(request.manifest)?;
    let surfaces: Vec<_> = manifest.native_surfaces().collect();
    if surfaces.is_empty() {
        return Ok(json!({ "modes": [] }));
    }
    // One surface that has to stay in the host's process keeps the plugin there:
    // isolating the plugin would only make that surface unusable.
    let isolable = surfaces
        .iter()
        .all(|(kind, _, _)| request.isolable.contains(kind));
    let modes = if isolable {
        vec![mode(false), mode(true)]
    } else {
        vec![mode(false)]
    };
    let automatic: BTreeSet<_> = surfaces
        .iter()
        .filter_map(|(kind, id, _)| kinds_sharing_library(&manifest, *kind, id))
        .map(|kinds| mode(!kinds.is_disjoint(&request.trial)))
        .collect();
    let mut plan = json!({ "modes": modes });
    if automatic.len() == 1 {
        plan["automatic"] = json!(automatic.first());
    }
    Ok(plan)
}

/// The name of an effective mode.
fn mode(isolated: bool) -> &'static str {
    if isolated {
        "isolated"
    } else {
        "inProcess"
    }
}

fn resolve(request: Request) -> Validation<Value> {
    let manifest = validate_manifest_value(request.manifest)?;
    let kinds = kinds_sharing_library(&manifest, request.surface.kind, &request.surface.id)
        .ok_or_else(|| {
            PluginRejection::at(
                lithe_plugin_rpc::codes::HOST_PERMISSION_DENIED,
                "surface",
                "The plugin declares no native view for this surface.",
            )
        })?;
    // The more specific choice wins, and `auto` is a choice too: it takes the
    // plugin out of the user's default. The manifest has no say in it, so a
    // plugin cannot ask to be isolated less.
    let (preference, source) = match (request.preferences.plugin, request.preferences.default) {
        (Some(choice), _) => (choice, "pluginPreference"),
        (None, Some(choice)) => (choice, "defaultPreference"),
        (None, None) => (Preference::Auto, "automatic"),
    };
    let (isolated, reason) = match preference {
        Preference::Isolated => (true, source),
        Preference::InProcess => (false, source),
        Preference::Auto if !kinds.is_disjoint(&request.trial) => (true, "trial"),
        Preference::Auto => (false, "automatic"),
    };
    if isolated && !request.isolable.contains(&request.surface.kind) {
        return Err(PluginRejection::at(
            lithe_plugin_rpc::codes::HOST_UNAVAILABLE,
            "surface",
            "The library has to run in a process of its own, which this host cannot do for this surface.",
        ));
    }
    Ok(json!({ "mode": mode(isolated), "reason": reason }))
}

/// The kinds of all surfaces that load a library the surface `kind` and `id`
/// name loads, itself included; nothing when the manifest declares no such
/// native surface.
fn kinds_sharing_library(
    manifest: &DeclarativePluginManifest,
    kind: SurfaceKind,
    id: &str,
) -> Option<BTreeSet<SurfaceKind>> {
    let surfaces: Vec<_> = manifest.native_surfaces().collect();
    let opened = surfaces
        .iter()
        .find(|(other_kind, other_id, _)| *other_kind == kind && *other_id == id)?;
    let mut digests: BTreeSet<&str> = opened.2.digests().collect();
    // Libraries chain: a view may import a library that a third view opens. Each
    // round either adds a digest or is the last.
    loop {
        let known = digests.len();
        for (_, _, view) in &surfaces {
            if view.digests().any(|digest| digests.contains(digest)) {
                digests.extend(view.digests());
            }
        }
        if digests.len() == known {
            break;
        }
    }
    Some(
        surfaces
            .iter()
            .filter(|(_, _, view)| view.digests().any(|digest| digests.contains(digest)))
            .map(|(kind, _, _)| *kind)
            .collect(),
    )
}

impl DeclarativePluginManifest {
    /// Every native contribution with the surface that opens it.
    pub(crate) fn native_surfaces(&self) -> impl Iterator<Item = (SurfaceKind, &str, &NativeView)> {
        let ui = || self.ui.iter();
        ui().flat_map(|ui| &ui.tool_windows)
            .filter_map(|window| {
                let view = window.native_view.as_ref()?;
                Some((SurfaceKind::ToolWindow, window.id.as_str(), view))
            })
            .chain(ui().flat_map(|ui| &ui.terminal_providers).map(|provider| {
                let view = provider.native_view();
                (SurfaceKind::TerminalProvider, provider.id.as_str(), view)
            }))
            .chain(self.setting_regions.iter().filter_map(|region| {
                let view = region.native_view.as_ref()?;
                Some((SurfaceKind::SettingRegion, region.id.as_str(), view))
            }))
    }
}
