//! Pure theme rules. The host owns file handles, native notifications, and
//! publication. No identifier or theme content is interpreted as a path.

mod catalog;
mod color;
mod command;
mod import;
mod resolve;
mod syntax;

use color::{normalize, Colors, REGISTRY};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub use catalog::Contributions;
pub use command::plan_cli;

/// Returns the native read budget and the safe subset of candidate file names.
pub const PLAN_READ: &str = "theme.planRead";
/// Resolves both appearance slots without mutating the user's files.
pub const RESOLVE: &str = "theme.resolve";
/// Plans a checked edit, a preview or a CLI result from a fresh observation.
pub const PLAN_EDIT: &str = "theme.planEdit";
/// Publishes JSON Schemas generated from the same color registry.
pub const SCHEMA: &str = "theme.schema";

const MAX_ENTRIES: usize = 512;
const MAX_THEMES: usize = 128;
const MAX_BYTES: usize = 256 * 1024;
const MAX_TOTAL: usize = 2 * 1024 * 1024;
const MAX_RULES: usize = 512;
const MAX_DEPTH: usize = 16;
const MAX_DIAGNOSTICS: usize = 64;

type Result<T> = std::result::Result<T, &'static str>;

/// Portable file stems are also stable IDs. Keep selectors and namespaces
/// out of this grammar, on every platform.
fn identifier(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        && lithe_platform::names::is_portable_windows_component(id)
}

fn name_valid(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name.trim() == name
        && !name.contains(['[', ']'])
        && !name.chars().any(char::is_control)
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| "Invalid theme request")
}

/// Stored selections are independent. High contrast has its own pair, so
/// switching it off restores both regular selections.
#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
struct Config {
    light_theme: String,
    dark_theme: String,
    high_contrast: bool,
    high_contrast_light_theme: String,
    high_contrast_dark_theme: String,
    plugin_theme_id: Option<String>,
}

impl Config {
    // Inactive contrast and appearance slots must survive edits too.
    fn selections(&self) -> [(&str, bool); 4] {
        [
            (&self.light_theme, false),
            (&self.dark_theme, true),
            (&self.high_contrast_light_theme, false),
            (&self.high_contrast_dark_theme, true),
        ]
    }

    fn slot_mut(&mut self, dark: bool) -> &mut String {
        match (self.high_contrast, dark) {
            (false, false) => &mut self.light_theme,
            (false, true) => &mut self.dark_theme,
            (true, false) => &mut self.high_contrast_light_theme,
            (true, true) => &mut self.high_contrast_dark_theme,
        }
    }

    fn selection(&self, catalog: &catalog::Catalog, dark: bool) -> String {
        let id = match (self.high_contrast, dark) {
            (false, false) => &self.light_theme,
            (false, true) => &self.dark_theme,
            (true, false) => &self.high_contrast_light_theme,
            (true, true) => &self.high_contrast_dark_theme,
        };
        // A legacy single plugin selection fills an unset matching regular
        // slot only. An explicit reset ("default") or contrast choice wins.
        if id.is_empty() && !self.high_contrast {
            if let Some(selector) = self
                .plugin_theme_id
                .as_deref()
                .filter(|s| s.starts_with("plugin:"))
            {
                if catalog
                    .docs
                    .get(selector)
                    .is_some_and(|doc| doc.dark() == dark)
                {
                    return selector.to_string();
                }
            }
        }
        if id.is_empty() || id == "default" {
            let prefix = if self.high_contrast {
                "contrast"
            } else {
                "default"
            };
            format!("{prefix}-{}", appearance(dark))
        } else {
            id.clone()
        }
    }
}

fn appearance(dark: bool) -> &'static str {
    if dark {
        "dark"
    } else {
        "light"
    }
}

/// Text is transported verbatim, including malformed JSON. Missing and
/// unreadable are distinct so a failed write never looks like a reset.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Input {
    config: Config,
    mode: String,
    system_dark: bool,
    files: Colors,
    read_errors: Colors,
    overrides: Option<String>,
    plugins: Vec<catalog::Plugin>,
    native_ansi: Vec<Option<String>>,
    syntax_overrides: Colors,
}

impl Input {
    fn dark(&self) -> bool {
        match self.mode.as_str() {
            "dark" => true,
            "light" => false,
            _ => self.system_dark,
        }
    }
    fn check(&self) -> Result<()> {
        if self.files.len() > MAX_THEMES
            || self.read_errors.len() > MAX_THEMES + 1
            // A failed read still occupies a slot in the next directory plan.
            || self.files.len() + self.read_errors.keys().filter(|id| {
                id.as_str() != "overrides.json" && !self.files.contains_key(*id)
            }).count() > MAX_THEMES
            || self.plugins.len() > MAX_THEMES
            || self.native_ansi.len() > 16
            || self.syntax_overrides.len() > MAX_RULES
            || self.files.values().map(String::len).sum::<usize>()
                + self.overrides.as_ref().map_or(0, String::len)
                > MAX_TOTAL
        {
            return Err("Theme read budget exceeded");
        }
        if !self.files.keys().all(|id| identifier(id)) {
            return Err("Invalid theme file identity");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
struct Diagnostic {
    code: &'static str,
    path: String,
    severity: &'static str,
}

impl Diagnostic {
    fn error(code: &'static str, path: impl Into<String>) -> Self {
        Self {
            code,
            path: path.into(),
            severity: "error",
        }
    }
    fn warn(out: &mut Vec<Self>, code: &'static str, path: impl Into<String>) {
        if out.len() < MAX_DIAGNOSTICS {
            out.push(Self {
                code,
                path: path.into(),
                severity: "warning",
            });
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Directory {
    entries: Vec<String>,
}

fn plan_read(payload: Value) -> Result<Value> {
    let Directory { entries } = decode(payload)?;
    if entries.len() > MAX_ENTRIES {
        return Err("Too many theme directory entries");
    }
    let names: BTreeSet<_> = entries
        .iter()
        .filter_map(|name| name.strip_suffix(".json"))
        .filter(|id| identifier(id))
        .collect();
    if names.len() > MAX_THEMES {
        return Err("Too many theme files");
    }
    Ok(
        json!({"maxEntries":MAX_ENTRIES,"maxBytes":MAX_BYTES,"maxTotal":MAX_TOTAL,
        "directory":"themes","overrides":"theme.overrides.json",
        "files":names.into_iter().map(|id|json!({"id":id,"name":format!("themes/{id}.json")})).collect::<Vec<_>>() }),
    )
}

/// Dispatches bounded, stateless commands. Only malformed envelopes fail the
/// request. Theme issues have stable diagnostic codes and paths in the reply.
pub fn execute(command: &str, payload: Value) -> std::result::Result<Value, &'static str> {
    match command {
        PLAN_READ => plan_read(payload),
        RESOLVE => {
            let input: Input = decode(payload)?;
            input.check()?;
            Ok(resolve::resolve(&input))
        }
        PLAN_EDIT => command::edit(payload),
        SCHEMA => command::schema(payload),
        _ => Err("Unknown theme command"),
    }
}

#[cfg(test)]
mod tests;
