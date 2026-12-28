//! API-33 starter service metadata. Only display options cross back to the host.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Parameters sent to an `optionSource` function, without a workspace.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct GeneratorOptionRequest {
    pub metadata: serde_json::Map<String, serde_json::Value>,
}

/// A selector or item. Only item options need a group.
#[derive(Debug, Clone, Default, Serialize)]
pub struct GeneratorOption {
    pub value: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Return selectors and items in display order. The availability map
/// restricts item IDs to selector IDs. An absent entry means all selectors.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratorOptions {
    pub default: String,
    pub selectors: Vec<GeneratorOption>,
    pub items: Vec<GeneratorOption>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub available_for: BTreeMap<String, Vec<String>>,
}
