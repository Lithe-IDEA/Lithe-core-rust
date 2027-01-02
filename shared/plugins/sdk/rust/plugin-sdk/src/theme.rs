//! Manifest authoring types for data-only API-27 themes and colors.
//! No backend call is needed. Core validates contributions at installation.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The `contributes` section of a manifest with UI 0 and `ui.contribute`.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contributions {
    /// Selectable palettes owned by this package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<Theme>,
    /// Local IDs exposed as CSS variables to the owner's pages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<Color>,
    /// Offered by editor completion without a running backend.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snippets: Vec<Snippet>,
}

/// Text offered for a prefix in some languages.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snippet {
    /// The word that offers the snippet.
    pub prefix: String,
    /// Text in LSP snippet syntax.
    pub body: String,
    /// Shown next to the prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Language IDs the snippet is offered in.
    pub languages: Vec<String>,
}

/// The appearance slot a theme may occupy.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// A palette for light surfaces.
    Light,
    /// A palette for dark surfaces.
    Dark,
}

/// A portable palette. The owner qualifies the ID at discovery.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Theme {
    /// Theme document version, independent of the plugin API.
    pub version: u32,
    /// Stable local ID.
    pub id: String,
    /// User-facing name.
    pub name: String,
    /// Light or dark.
    #[serde(rename = "type")]
    pub appearance: Appearance,
    /// Optional selector of a built-in or plugin base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    /// Named colors referenced with @.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub palette: BTreeMap<String, String>,
    /// Workbench and window roles.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, String>,
    /// Syntax roles without the syntax prefix.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub syntax: BTreeMap<String, String>,
    /// Ordered TextMate scope rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_mate_rules: Vec<ScopeRule>,
    /// Styles keyed by token selector.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub semantic_token_colors: BTreeMap<String, TokenStyle>,
}

impl Theme {
    /// Creates a minimal v1 theme; unassigned roles inherit.
    pub fn new(id: impl Into<String>, name: impl Into<String>, appearance: Appearance) -> Self {
        Self {
            version: 1,
            id: id.into(),
            name: name.into(),
            appearance,
            extends: None,
            palette: BTreeMap::new(),
            colors: BTreeMap::new(),
            syntax: BTreeMap::new(),
            text_mate_rules: Vec::new(),
            semantic_token_colors: BTreeMap::new(),
        }
    }
}

/// A local color with defaults in both appearances.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Color {
    /// Local CSS-safe identifier.
    pub id: String,
    /// Human-readable purpose of this role.
    pub description: String,
    /// Default for light themes.
    pub light: String,
    /// Default for dark themes.
    pub dark: String,
}

/// One TextMate selector and its style.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScopeRule {
    /// Comma-separated scopes.
    pub scope: String,
    /// Overrides applied for matching tokens.
    pub settings: TokenStyle,
}

/// Token styling. An explicit empty font style clears inherited emphasis.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenStyle {
    /// Foreground color or palette reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    /// Space-separated font styles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_style: Option<String>,
}

#[test]
fn contributions_round_trip() {
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../contract/v1/fixtures/manifest/themes.plugin.json"
    ))
    .unwrap();
    let data: Contributions = serde_json::from_value(manifest["contributes"].clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&data).unwrap(),
        manifest["contributes"]
    );
    let dusk = Theme::new("dusk", "Dusk", Appearance::Dark);
    assert_eq!(dusk.id, data.themes[0].id);
}

#[test]
fn snippets_round_trip() {
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../contract/v1/fixtures/manifest/snippets.plugin.json"
    ))
    .unwrap();
    let data: Contributions = serde_json::from_value(manifest["contributes"].clone()).unwrap();
    assert_eq!(data.snippets[0].prefix, "forr");
    assert_eq!(
        serde_json::to_value(&data).unwrap(),
        manifest["contributes"]
    );
}
