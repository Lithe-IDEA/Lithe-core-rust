//! Manifest declarations only. These grant no backend terminal methods.

use serde::{Deserialize, Serialize};

/// The provider permission, independent of terminal creation.
pub const PERMISSION: &str = "terminal.provide";

/// One entry in ui.terminalProviders.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalProvider {
    /// Plugin-prefixed UI identity.
    pub id: String,
    /// Label for the host's picker.
    pub title: String,
    /// Package-relative library pin, not consent to load.
    pub native_view: NativeView,
    /// Whole rows; only one can be bound at a time per session.
    pub variants: Vec<Variant>,
}

impl TerminalProvider {
    /// Required on-demand activation event.
    pub fn activation_event(&self) -> String {
        format!("onTerminalProvider:{}", self.id)
    }
}

/// Native library declaration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeView {
    /// Relative path in this package.
    pub library: String,
    /// Lowercase hexadecimal digest of the library.
    pub sha256: String,
    /// Optional native request queue limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_pending: Option<u16>,
}

/// One terminal implementation supported by this library.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    /// Stable identity scoped to the provider.
    pub id: String,
    /// stream or managed.
    pub session: String,
    /// canvas, bitmap, texture or child.
    pub surface: String,
    /// Supported local or remote workspace authorities.
    pub authority: Vec<String>,
    /// Declared features; an empty list means none.
    pub features: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn provider_matches_manifest() {
        let manifest: Value = serde_json::from_str(include_str!(
            "../../../../contract/v1/fixtures/ui/native-terminal.plugin.json"
        ))
        .unwrap();
        let entry = &manifest["ui"]["terminalProviders"][0];
        let provider: TerminalProvider = serde_json::from_value(entry.clone()).unwrap();
        assert_eq!(provider.activation_event(), manifest["activationEvents"][0]);
        assert_eq!(PERMISSION, manifest["permissions"][1]);
        assert_eq!(serde_json::to_value(provider).unwrap(), *entry);
    }
}
