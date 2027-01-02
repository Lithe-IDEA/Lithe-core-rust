//! The `contributes` section of a manifest (plan API-27): data the host uses
//! without starting the plugin.

use lithe_plugin_editor::snippets::{self, Snippet};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Themes and plugin-scoped colors, and editor snippets.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Contributions {
    themes: Vec<Value>,
    colors: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) snippets: Vec<Snippet>,
}

impl Contributions {
    /// Validates the section at installation. Empty lists do not count.
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        snippets::validate(&self.snippets)?;
        match self.appearance() {
            Some(appearance) => serde_json::from_value::<lithe_theme::Contributions>(appearance)
                .map_err(|_| "Invalid contributed themes or colors")?
                .validate(),
            None if self.snippets.is_empty() => Err("Expected themes, colors or snippets"),
            None => Ok(()),
        }
    }

    /// The part that [`lithe_theme`] resolves, when there is one.
    pub(crate) fn appearance(&self) -> Option<Value> {
        (!self.themes.is_empty() || !self.colors.is_empty())
            .then(|| json!({ "themes": self.themes, "colors": self.colors }))
    }
}
