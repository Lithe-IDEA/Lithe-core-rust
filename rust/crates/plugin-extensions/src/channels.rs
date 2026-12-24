//! Which plugins an extension point connects: the plugin that offers it and
//! the plugins that extend it in the version it offers.
//!
//! The two declarations are the consent both sides give, so a channel between
//! their backends needs no permission of its own.

use crate::PluginExtensionsDeclaration;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// One plugin at the other side of an extension point.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPeer {
    /// The plugin's ID.
    #[serde(rename = "pluginID")]
    pub plugin_id: String,
    /// Version of the point's contract the two plugins share.
    pub version: u32,
    /// The extension's own `data`, when the peer is the one that extends the
    /// point and declares some.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Map<String, Value>>,
}

impl PluginExtensionsDeclaration {
    /// The points the plugin offers or extends, each once.
    pub fn point_ids(&self) -> BTreeSet<&str> {
        let offered = self.points.iter().map(|point| point.id.as_str());
        let extended = self.extensions.iter().map(|entry| entry.point.as_str());
        offered.chain(extended).collect()
    }

    /// Whether the plugin offers or extends `point`.
    pub fn takes_part_in(&self, point: &str) -> bool {
        self.point_ids().contains(point)
    }

    /// `other` as the other side of `point`: one of the two plugins offers the
    /// point and the other extends it in that version. `None` when nothing
    /// connects them there, two extensions of one point included.
    pub fn peer(&self, point: &str, other_id: &str, other: &Self) -> Option<ChannelPeer> {
        let (version, data) = match self.extended_version(point) {
            Some(version) => (other.offers(point, version).then_some(version)?, None),
            None => {
                let extension = other.extensions.iter().find(|entry| entry.point == point)?;
                let version = self
                    .offers(point, extension.version)
                    .then_some(extension.version)?;
                (version, extension.data.clone())
            }
        };
        Some(ChannelPeer {
            plugin_id: other_id.to_string(),
            version,
            data,
        })
    }

    /// Whether one of the two plugins offers `point` and the other extends it,
    /// whatever the versions.
    pub fn is_opposite(&self, point: &str, other: &Self) -> bool {
        let extends = |section: &Self| section.extended_version(point).is_some();
        let offers = |section: &Self| section.points.iter().any(|offered| offered.id == point);
        (extends(self) && offers(other)) || (offers(self) && extends(other))
    }

    fn extended_version(&self, point: &str) -> Option<u32> {
        let extension = self.extensions.iter().find(|entry| entry.point == point)?;
        Some(extension.version)
    }

    fn offers(&self, point: &str, version: u32) -> bool {
        self.points
            .iter()
            .any(|offered| offered.id == point && offered.version == version)
    }
}
