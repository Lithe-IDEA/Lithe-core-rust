//! Where a plugin's native library runs: inside the host's own process or in a
//! helper process that can crash without it.
//!
//! The mode belongs to the library, not to the surface that happens to open it
//! first. Every surface of a manifest that pins one of the same digests gets
//! the same answer, so a library that runs isolated for one of them is never
//! mapped into the host by another. A mode that cannot be honoured is a
//! rejection; Core never answers with the other mode instead.
//!
//! A plugin version that crashed the host repeatedly loses the host's process:
//! its libraries run isolated where the host can do that and not at all where it
//! cannot, until the user allows it again or another version is installed.

use super::*;

/// A kind of surface that a native library can draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SurfaceKind {
    ToolWindow,
    /// A terminal provider's sessions and its settings page.
    TerminalProvider,
    SettingRegion,
    CustomEditor,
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
    #[serde(default)]
    crashes: Vec<Crash>,
}

/// A crash of the host that happened in the plugin's native code.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Crash {
    /// The plugin version that ran. Another version says nothing about this one.
    version: String,
    at_ms: i64,
}

/// Two crashes no further apart than this are not a coincidence any more. Each
/// one costs the user the whole host, so there is no waiting for a third.
const REPEATED_CRASH_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Whether the version of the manifest crashed the host repeatedly. The answer
/// does not depend on the current time: a crash that no longer happens because
/// the library is kept out of the host is no evidence that it got better.
fn crashes_repeatedly(manifest: &DeclarativePluginManifest, crashes: &[Crash]) -> bool {
    let mut times: Vec<_> = crashes
        .iter()
        .filter(|crash| crash.version == manifest.version)
        .map(|crash| crash.at_ms)
        .collect();
    times.sort_unstable();
    times
        .windows(2)
        .any(|pair| pair[1].saturating_sub(pair[0]) <= REPEATED_CRASH_WINDOW_MS)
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
    /// The user's choice for plugins without a per-plugin override.
    #[serde(default)]
    default: Option<Preference>,
    #[serde(default)]
    crashes: Vec<Crash>,
}

/// List the modes a user can choose for a whole plugin
/// (`plugins.nativeExecution.options`), so a host offers a choice only where
/// every answer to it works.
pub fn native_execution_options_command(payload: Value) -> Result<Value, CoreError> {
    let request: OptionsRequest = decode_payload(payload, "plugins.nativeExecution.options")?;
    Ok(outcome(options(request).map(|plan| ("options", plan))))
}

/// Whether `auto` isolates a library shared by `kinds` on a host with
/// `isolable` and `trial`. Terminal providers isolate by default wherever the
/// host can run them out of process; other native surfaces stay in process
/// unless trialled.
fn auto_isolates(
    kinds: &BTreeSet<SurfaceKind>,
    isolable: &BTreeSet<SurfaceKind>,
    trial: &BTreeSet<SurfaceKind>,
) -> Option<&'static str> {
    if !kinds.is_disjoint(trial) {
        Some("trial")
    } else if kinds.contains(&SurfaceKind::TerminalProvider)
        && isolable.contains(&SurfaceKind::TerminalProvider)
    {
        Some("automatic")
    } else {
        None
    }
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
        vec![IN_PROCESS, ISOLATED]
    } else {
        vec![IN_PROCESS]
    };
    let protected = crashes_repeatedly(&manifest, &request.crashes);
    let default_preference = request.default.unwrap_or(Preference::Auto);
    let automatic: BTreeSet<_> = surfaces
        .iter()
        .filter_map(|(kind, id, _)| Some((kind, kinds_sharing_library(&manifest, *kind, id)?)))
        .map(|(kind, kinds)| {
            let isolated = match default_preference {
                Preference::Isolated => true,
                Preference::InProcess => false,
                Preference::Auto => {
                    auto_isolates(&kinds, &request.isolable, &request.trial).is_some()
                }
            };
            match isolated {
                true => ISOLATED,
                false if protected => protected_mode(request.isolable.contains(kind)),
                false => IN_PROCESS,
            }
        })
        .collect();
    let mut plan = json!({ "modes": modes });
    if automatic.len() == 1 {
        plan["automatic"] = json!(automatic.first());
    }
    if protected {
        plan["crashesRepeatedly"] = json!(true);
    }
    Ok(plan)
}

const IN_PROCESS: &str = "inProcess";
const ISOLATED: &str = "isolated";
/// The library is not loaded at all. Only the crash protection answers this.
const PAUSED: &str = "paused";

/// Where a library runs that is kept out of the host's process.
fn protected_mode(isolable: bool) -> &'static str {
    if isolable {
        ISOLATED
    } else {
        PAUSED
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
        Preference::Auto => match auto_isolates(&kinds, &request.isolable, &request.trial) {
            Some(reason) => (true, reason),
            None => (false, "automatic"),
        },
    };
    let isolable = request.isolable.contains(&request.surface.kind);
    if isolated && !isolable {
        return Err(PluginRejection::at(
            lithe_plugin_rpc::codes::HOST_UNAVAILABLE,
            "surface",
            "The library has to run in a process of its own, which this host cannot do for this surface.",
        ));
    }
    // Below a wish to isolate, which protects as well and must not become a pause,
    // and above every other choice, which was made before the plugin crashed.
    if !isolated && crashes_repeatedly(&manifest, &request.crashes) {
        return Ok(json!({ "mode": protected_mode(isolable), "reason": "repeatedCrashes" }));
    }
    let mode = if isolated { ISOLATED } else { IN_PROCESS };
    Ok(json!({ "mode": mode, "reason": reason }))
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
            .chain(ui().flat_map(|ui| &ui.custom_editors).filter_map(|editor| {
                let view = editor.native_view.as_ref()?;
                Some((SurfaceKind::CustomEditor, editor.id.as_str(), view))
            }))
    }
}
