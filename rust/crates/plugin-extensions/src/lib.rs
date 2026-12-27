//! `pluginExtensions` of a plugin manifest: the extension points a plugin
//! offers and the points of other plugins it extends.
//!
//! An extension point is a contract between plugins that Lithe itself knows
//! nothing about: a database plugin offers a point for drivers, and each driver
//! plugin extends it.
//!
//! Extending a point is a dependency. A plugin whose point nobody offers has
//! no use, so [`unmet_dependencies`] names it and the host runs none of it.
//! The dependency is on the point, not on one plugin: any enabled plugin that
//! offers the point in the version the extension was written for meets it, so
//! one implementation can replace another. `provider` only names the plugin to
//! install when there is none.

mod channels;
mod dependencies;

pub use channels::ChannelPeer;
pub use dependencies::{unmet_dependencies, InstalledDeclaration, UnmetDependency};

use lithe_plugin_model::{invalid, is_function_id, is_plugin_id, Validation};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// Most points one plugin may offer, and most it may extend.
pub const MAX_ENTRIES: usize = 32;

/// Largest version of a point's contract.
pub(crate) const MAX_CONTRACT_VERSION: u32 = 1000;

/// Longest display name of a provider, in characters.
pub(crate) const MAX_NAME_CHARS: usize = 64;

/// Most bytes of one extension's `data`, as serialized JSON.
pub(crate) const MAX_DATA_BYTES: usize = 16 * 1024;

/// A point other plugins may extend.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PointDeclaration {
    pub(crate) id: String,
    /// Version of the contract extensions of the point follow. A plugin that
    /// serves two versions offers the point twice.
    pub(crate) version: u32,
}

/// The plugin to install for a point that no enabled plugin offers.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderReference {
    /// Plugin ID.
    pub id: String,
    /// Shown to the user, who may not have the plugin and its name.
    pub name: String,
}

/// An extension of a point another plugin offers.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ExtensionDeclaration {
    pub(crate) point: String,
    pub(crate) version: u32,
    pub(crate) provider: ProviderReference,
    /// What the point's contract asks an extension to say about itself. Only
    /// the plugin that offers the point reads it, so it can list its extensions
    /// without starting them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) data: Option<Map<String, Value>>,
}

/// The `pluginExtensions` section.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginExtensionsDeclaration {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) points: Vec<PointDeclaration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) extensions: Vec<ExtensionDeclaration>,
}

/// Checks a section and sorts both lists by point, so the same declaration
/// always reads the same way.
pub fn validate(section: &mut PluginExtensionsDeclaration) -> Validation<()> {
    if section.points.is_empty() && section.extensions.is_empty() {
        return Err(invalid(
            "pluginExtensions",
            "pluginExtensions declares no points and no extensions.",
        ));
    }
    if section.points.len() > MAX_ENTRIES {
        return Err(invalid(
            "pluginExtensions.points",
            "The plugin offers too many extension points.",
        ));
    }
    if section.extensions.len() > MAX_ENTRIES {
        return Err(invalid(
            "pluginExtensions.extensions",
            "The plugin extends too many extension points.",
        ));
    }
    let mut offered = BTreeSet::new();
    for (index, point) in section.points.iter().enumerate() {
        let field = format!("pluginExtensions.points[{index}]");
        check_point(&point.id, &format!("{field}.id"))?;
        check_version(point.version, &field)?;
        if !offered.insert((point.id.as_str(), point.version)) {
            return Err(invalid(
                format!("{field}.id"),
                "An extension point is offered twice in the same version.",
            ));
        }
    }
    let mut extended = BTreeSet::new();
    for (index, extension) in section.extensions.iter().enumerate() {
        let field = format!("pluginExtensions.extensions[{index}]");
        check_point(&extension.point, &format!("{field}.point"))?;
        check_version(extension.version, &field)?;
        if !extended.insert(extension.point.as_str()) {
            return Err(invalid(
                format!("{field}.point"),
                "An extension point is extended more than once.",
            ));
        }
        if section
            .points
            .iter()
            .any(|point| point.id == extension.point)
        {
            return Err(invalid(
                format!("{field}.point"),
                "A plugin does not extend a point it offers itself.",
            ));
        }
        check_provider(&extension.provider, &format!("{field}.provider"))?;
        check_data(extension.data.as_ref(), &field)?;
    }
    section
        .points
        .sort_by(|left, right| (&left.id, left.version).cmp(&(&right.id, right.version)));
    section
        .extensions
        .sort_by(|left, right| left.point.cmp(&right.point));
    Ok(())
}

fn check_point(id: &str, field: &str) -> Validation<()> {
    if is_function_id(id) {
        return Ok(());
    }
    Err(invalid(
        field,
        "An extension point ID is dot-separated lowerCamelCase segments.",
    ))
}

fn check_version(version: u32, field: &str) -> Validation<()> {
    if version == 0 || version > MAX_CONTRACT_VERSION {
        return Err(invalid(
            format!("{field}.version"),
            "An extension point version is a positive integer within the supported range.",
        ));
    }
    Ok(())
}

/// Checks the ID and name of a provider declared at `field`.
pub fn check_provider(provider: &ProviderReference, field: &str) -> Validation<()> {
    if !is_plugin_id(&provider.id) {
        return Err(invalid(
            format!("{field}.id"),
            "The provider is named by its plugin ID.",
        ));
    }
    let name = &provider.name;
    if name.trim().is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(invalid(
            format!("{field}.name"),
            "The provider's name is a short line of text.",
        ));
    }
    Ok(())
}

fn check_data(data: Option<&Map<String, Value>>, field: &str) -> Validation<()> {
    let bytes = data.map_or(0, |data| {
        serde_json::to_vec(data).map_or(usize::MAX, |json| json.len())
    });
    if bytes > MAX_DATA_BYTES {
        return Err(invalid(
            format!("{field}.data"),
            "An extension's data is at most 16 KiB of JSON.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
