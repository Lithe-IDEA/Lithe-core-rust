//! Which installed plugins lack a plugin they depend on.

use super::{ExtensionDeclaration, PluginExtensionsDeclaration};
use serde::Serialize;

/// One installed plugin as the host found it.
#[derive(Debug, Clone, Copy)]
pub struct InstalledDeclaration<'a> {
    /// The plugin's section; `None` when it declares none.
    pub section: Option<&'a PluginExtensionsDeclaration>,
    /// Whether the user has the plugin switched on.
    pub enabled: bool,
}

/// A point an enabled plugin extends that no running plugin offers to it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnmetDependency {
    /// Stable `plugin.dependency.*` code.
    pub code: &'static str,
    /// The extended point.
    pub point: String,
    /// The version of the point the extension was written for.
    pub version: u32,
    /// Plugin ID to install, as the extension names it.
    #[serde(rename = "providerID")]
    pub provider_id: String,
    /// Display name of that plugin.
    pub provider_name: String,
    /// English text that names the plugin the user lacks.
    pub message: String,
}

/// No installed plugin offers the point.
const MISSING: &str = "plugin.dependency.missing";
/// The plugin that offers it is switched off.
const DISABLED: &str = "plugin.dependency.disabled";
/// The plugins that offer it do so in other versions.
const VERSION_MISMATCH: &str = "plugin.dependency.versionMismatch";
/// The plugin that offers it lacks a dependency itself.
const BLOCKED: &str = "plugin.dependency.blocked";

/// The unmet dependencies of every plugin, in request order. An entry is empty
/// for a plugin that can run and for one that is switched off.
///
/// A plugin that lacks a dependency offers nothing, so what depends on it
/// lacks one too. Two plugins that extend each other's points meet each other's
/// dependency.
pub fn unmet_dependencies(plugins: &[InstalledDeclaration<'_>]) -> Vec<Vec<UnmetDependency>> {
    let mut runs: Vec<bool> = plugins.iter().map(|plugin| plugin.enabled).collect();
    loop {
        let blocked: Vec<usize> = (0..plugins.len())
            .filter(|&index| {
                runs[index]
                    && extensions(&plugins[index])
                        .any(|extension| !offered(plugins, extension, |other| runs[other]))
            })
            .collect();
        if blocked.is_empty() {
            break;
        }
        for index in blocked {
            runs[index] = false;
        }
    }
    plugins
        .iter()
        .map(|plugin| {
            if !plugin.enabled {
                return Vec::new();
            }
            extensions(plugin)
                .filter(|extension| !offered(plugins, extension, |other| runs[other]))
                .map(|extension| describe(plugins, &runs, extension))
                .collect()
        })
        .collect()
}

fn extensions<'a>(
    plugin: &InstalledDeclaration<'a>,
) -> impl Iterator<Item = &'a ExtensionDeclaration> {
    plugin
        .section
        .into_iter()
        .flat_map(|section| &section.extensions)
}

/// Whether a plugin that `counts` offers the point in the extension's version.
fn offered(
    plugins: &[InstalledDeclaration<'_>],
    extension: &ExtensionDeclaration,
    counts: impl Fn(usize) -> bool,
) -> bool {
    offers(plugins, extension, counts, |version| {
        version == extension.version
    })
}

fn offers(
    plugins: &[InstalledDeclaration<'_>],
    extension: &ExtensionDeclaration,
    counts: impl Fn(usize) -> bool,
    accepts: impl Fn(u32) -> bool,
) -> bool {
    plugins.iter().enumerate().any(|(index, plugin)| {
        counts(index)
            && plugin.section.is_some_and(|section| {
                section
                    .points
                    .iter()
                    .any(|point| point.id == extension.point && accepts(point.version))
            })
    })
}

/// Names what the user can do about it: finish what a blocked plugin lacks,
/// switch one on, update one, or install one, in that order.
fn describe(
    plugins: &[InstalledDeclaration<'_>],
    runs: &[bool],
    extension: &ExtensionDeclaration,
) -> UnmetDependency {
    let name = &extension.provider.name;
    let (code, message) = if offered(plugins, extension, |index| {
        plugins[index].enabled && !runs[index]
    }) {
        (
            BLOCKED,
            format!("Depends on {name}, which lacks a plugin it depends on."),
        )
    } else if offered(plugins, extension, |index| !plugins[index].enabled) {
        (
            DISABLED,
            format!("Depends on {name}, which is switched off."),
        )
    } else if offers(plugins, extension, |_| true, |_| true) {
        (
            VERSION_MISMATCH,
            format!("Depends on another version of {name} than the installed one."),
        )
    } else {
        (
            MISSING,
            format!("Depends on {name}, which is not installed."),
        )
    };
    UnmetDependency {
        code,
        point: extension.point.clone(),
        version: extension.version,
        provider_id: extension.provider.id.clone(),
        provider_name: name.clone(),
        message,
    }
}
