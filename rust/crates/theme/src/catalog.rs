//! Read-only catalogs for bundled, user-owned and installed themes. Plugin
//! contributions are inline data: no package traversal or backend activation.

use super::*;
use crate::color::Entry;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Document {
    pub version: u32,
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub extends: Option<String>,
    #[serde(default)]
    pub palette: BTreeMap<String, Value>,
    #[serde(default)]
    pub colors: BTreeMap<String, Value>,
    #[serde(default)]
    pub syntax: BTreeMap<String, Value>,
    #[serde(default, rename = "textMateRules")]
    pub lexical: Vec<Value>,
    #[serde(default, rename = "semanticTokenColors")]
    pub semantic: BTreeMap<String, Value>,
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    schema: Option<String>,
}

impl Document {
    pub fn read(text: &str, expected: Option<&str>) -> std::result::Result<Self, Diagnostic> {
        if text.len() > MAX_BYTES {
            return Err(Diagnostic::error("file_too_large", "$"));
        }
        let value: Value = serde_json::from_str(text).map_err(|e| {
            Diagnostic::error("invalid_json", format!("$:{}:{}", e.line(), e.column()))
        })?;
        if value["version"] != 1 {
            return Err(Diagnostic::error("invalid_version", "version"));
        }
        if !value["id"]
            .as_str()
            .is_some_and(|id| identifier(id) && expected.is_none_or(|stem| stem == id))
        {
            return Err(Diagnostic::error("invalid_id", "id"));
        }
        if !matches!(value["type"].as_str(), Some("dark" | "light")) {
            return Err(Diagnostic::error("invalid_type", "type"));
        }
        if !value["name"].as_str().is_some_and(name_valid) {
            return Err(Diagnostic::error("invalid_name", "name"));
        }
        let doc: Self = serde_json::from_value(value)
            .map_err(|_| Diagnostic::error("invalid_document", "$"))?;
        if doc.colors.len() + doc.syntax.len() + doc.palette.len() > MAX_RULES
            || doc.lexical.len() + doc.semantic.len() > MAX_RULES
        {
            return Err(Diagnostic::error("too_many_rules", "$"));
        }
        Ok(doc)
    }

    pub fn dark(&self) -> bool {
        self.kind == "dark"
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PluginColor {
    id: String,
    description: String,
    light: String,
    dark: String,
}

/// Optional, data-only API-27 declarations in a plugin manifest. The host
/// keeps ownership of all built-in IDs, and namespaces the plugin's own IDs.
#[derive(Default, Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Contributions {
    themes: Vec<Value>,
    colors: Vec<PluginColor>,
}

impl Contributions {
    /// Validates a whole contribution at installation, before any color or
    /// theme can be projected to a window. Empty sections do not count.
    pub fn validate(&self) -> std::result::Result<(), &'static str> {
        if self.themes.is_empty() && self.colors.is_empty()
            || self.themes.len() > 16
            || self.colors.len() > 64
        {
            return Err("Expected 1–16 themes or 1–64 colors");
        }
        let mut names = BTreeSet::new();
        for color in &self.colors {
            if !identifier(&color.id)
                || color.id.len() > 40
                || color.id.contains('_')
                || !names.insert(&color.id)
                || !name_valid(&color.description)
                || normalize(&color.light).is_none()
                || normalize(&color.dark).is_none()
            {
                return Err("Invalid or duplicate contributed color");
            }
        }
        let mut themes = BTreeSet::new();
        for entry in &self.themes {
            let doc = Document::read(&entry.to_string(), None)
                .map_err(|_| "Invalid contributed theme")?;
            if !themes.insert(doc.id) {
                return Err("Duplicate contributed theme");
            }
            if doc
                .extends
                .as_ref()
                .is_some_and(|base| base.starts_with("custom:"))
            {
                return Err("Plugin themes cannot depend on user files");
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plugin {
    #[serde(rename = "pluginID")]
    pub owner: String,
    pub contributes: Contributions,
}

pub(crate) struct Catalog {
    pub docs: BTreeMap<String, Document>,
    pub entries: BTreeMap<String, Entry>,
    pub errors: BTreeMap<String, Diagnostic>,
    pub variables: BTreeMap<String, Colors>,
}

impl Catalog {
    pub fn build(input: &Input) -> Self {
        let mut out = Self {
            docs: BTreeMap::new(),
            entries: REGISTRY.clone(),
            errors: BTreeMap::new(),
            variables: BTreeMap::new(),
        };
        for (id, text) in &input.files {
            let key = format!("custom:{id}");
            match Document::read(text, Some(id)) {
                Ok(doc) => {
                    out.docs.insert(key, doc);
                }
                Err(error) => {
                    out.errors.insert(key, error);
                }
            }
        }
        for (id, reason) in &input.read_errors {
            if id != "overrides.json" {
                out.errors.insert(
                    format!("custom:{id}"),
                    Diagnostic::error(read_error(reason), "$"),
                );
            }
        }
        for plugin in &input.plugins {
            let owner = &plugin.owner;
            if !lithe_plugin_model::is_plugin_id(owner) || plugin.contributes.validate().is_err() {
                out.errors.insert(
                    format!("plugin:{owner}"),
                    Diagnostic::error("invalid_contribution", "contributes"),
                );
                continue;
            }
            for color in &plugin.contributes.colors {
                let id = format!("plugin.{owner}.{}", color.id);
                out.variables
                    .entry(owner.clone())
                    .or_default()
                    .insert(format!("--lithe-plugin-{}", color.id), id.clone());
                out.entries.insert(
                    id,
                    Entry {
                        light: normalize(&color.light).expect("validated color"),
                        dark: normalize(&color.dark).expect("validated color"),
                        description: color.description.clone(),
                        derive: None,
                    },
                );
            }
            for theme in &plugin.contributes.themes {
                let doc: Document =
                    serde_json::from_value(theme.clone()).expect("validated plugin theme");
                out.docs.insert(format!("plugin:{owner}:{}", doc.id), doc);
            }
        }
        for (id, name, kind, base, colors) in [
            ("default-light", "Lithe Light", "light", None, json!({})),
            ("default-dark", "Lithe Dark", "dark", None, json!({})),
            (
                "contrast-light",
                "High Contrast Light",
                "light",
                Some("default-light"),
                json!({"ui.background":"#fff","ui.text":"#000","ui.primary":"#0029A0","ui.subtle":"#262626","ui.line":"#363636","ui.selection":"#B5DAFF","ui.primaryForeground":"#fff"}),
            ),
            (
                "contrast-dark",
                "High Contrast Dark",
                "dark",
                Some("default-dark"),
                json!({"ui.background":"#000","ui.text":"#fff","ui.primary":"#FFFF00","ui.subtle":"#E0E0E0","ui.line":"#CBCBCB","ui.selection":"#143A80","ui.primaryForeground":"#000"}),
            ),
            (
                "mist",
                "Mist",
                "light",
                Some("default-light"),
                json!({"ui.background":"#F7FAFC","ui.panel":"#EDF3F5","ui.text":"#17303B","ui.primary":"#126258","syntax.keyword":"#7D3159","syntax.string":"#17604F"}),
            ),
            (
                "midnight",
                "Midnight",
                "dark",
                Some("default-dark"),
                json!({"ui.background":"#101725","ui.panel":"#161F31","ui.text":"#E5EBF8","ui.primary":"#A6B8FF","ui.primaryForeground":"#101725","syntax.keyword":"#F09ABA","syntax.string":"#99DDB0"}),
            ),
            (
                "alma-light",
                "Alma Dawn",
                "light",
                Some("default-light"),
                json!({"ui.background":"#FFFFFF","ui.editor":"#FFFFFF","ui.panel":"#F8FAFC","ui.chrome":"#EEF2F6","ui.popover":"#FFFFFF","ui.text":"#1A1A1A","ui.subtle":"#64748B","ui.line":"#E2E8F0","ui.border":"#E2E8F0","ui.input":"#CBD5E1","ui.hover":"#F1F5F9","ui.active":"#E8ECF1","ui.primary":"#7299A0","ui.primaryForeground":"#F8FAFC","ui.accent":"#7299A0","ui.success":"#3D9EA0","ui.warning":"#B07A2A","ui.deleted":"#C45C5C","editor.foreground":"#1A1A1A","editor.background":"#FFFFFF","terminal.background":"#FFFFFF","terminal.foreground":"#1A1A1A","syntax.keyword":"#2D5F6E","syntax.string":"#2F7F82","syntax.comment":"#64748B","syntax.number":"#B07A2A","syntax.functionDeclaration":"#4F7A83","syntax.type":"#A84747","syntax.boolean":"#C45C5C","syntax.property":"#2D5F6E","syntax.operator":"#64748B"}),
            ),
            (
                "motty-dark",
                "Motty Dark",
                "dark",
                Some("default-dark"),
                json!({"ui.background":"#282C34","ui.editor":"#282C34","ui.panel":"#21252B","ui.chrome":"#21252B","ui.popover":"#21252B","ui.text":"#DCDFE4","ui.subtle":"#8B92A4","ui.line":"#3E4451","ui.border":"#3E4451","ui.input":"#4B5263","ui.hover":"#3B404C","ui.active":"#3E4451","ui.primary":"#61AFEF","ui.primaryForeground":"#0C111A","ui.accent":"#61AFEF","ui.success":"#98C379","ui.warning":"#E5C07B","ui.deleted":"#E06C75","editor.foreground":"#DCDFE4","editor.background":"#282C34","terminal.background":"#21252B","terminal.foreground":"#DCDFE4","syntax.keyword":"#C678DD","syntax.string":"#98C379","syntax.comment":"#8B92A4","syntax.number":"#E5C07B","syntax.functionDeclaration":"#61AFEF","syntax.type":"#E5C07B","syntax.boolean":"#E06C75","syntax.property":"#E06C75","syntax.operator":"#56B6C2"}),
            ),
        ] {
            let doc: Document = decode(
                json!({"version":1,"id":id,"name":name,"type":kind,"extends":base,"colors":colors}),
            )
            .expect("built-in theme");
            out.docs.insert(id.to_string(), doc);
        }
        out
    }

    // Fully qualified keys always win. A shorthand from a second package
    // or a display name must not silently capture another theme's overrides.
    pub fn scopes(&self, key: &str) -> Vec<String> {
        let mut scopes = Vec::new();
        if let Some(doc) = self.docs.get(key) {
            let name = doc.name.as_str();
            let id = doc.id.as_str();
            if !self.docs.contains_key(name)
                && !self.docs.values().any(|d| d.id == name)
                && self.docs.values().filter(|d| d.name == name).count() == 1
            {
                scopes.push(format!("[{name}]"));
            }
            if !self.docs.contains_key(id) && self.docs.values().filter(|d| d.id == id).count() == 1
            {
                scopes.push(format!("[{id}]"));
            }
        }
        scopes.push(format!("[{key}]"));
        scopes
    }

    // A longer parent chain may exceed the depth limit only at a grandchild.
    // Compare complete paths, including those not currently visible.
    pub fn breaks_dependents(&self, next: &Self, config: &Config, edited: &str) -> bool {
        let broken = |id: &str, dark| next.chain(id, dark).is_err() && self.chain(id, dark).is_ok();
        config
            .selections()
            .iter()
            .any(|&(id, dark)| id == edited && broken(id, dark))
            || self.docs.iter().any(|(id, doc)| {
                id != edited && id.starts_with("custom:") && broken(id, doc.dark())
            })
    }

    pub fn chain<'a>(
        &'a self,
        id: &str,
        dark: bool,
    ) -> std::result::Result<Vec<(&'a str, &'a Document)>, Diagnostic> {
        let mut chain = Vec::new();
        let mut current = id;
        loop {
            if chain.len() >= MAX_DEPTH {
                return Err(Diagnostic::error("inheritance_depth", "extends"));
            }
            if let Some(error) = self.errors.get(current) {
                return Err(error.clone());
            }
            let Some((key, doc)) = self.docs.get_key_value(current) else {
                return Err(Diagnostic::error(
                    if chain.is_empty() {
                        "theme_missing"
                    } else {
                        "parent_missing"
                    },
                    "extends",
                ));
            };
            if dark != doc.dark() {
                return Err(Diagnostic::error("type_mismatch", "type"));
            }
            if chain.iter().any(|(name, _)| *name == current) {
                return Err(Diagnostic::error("inheritance_cycle", "extends"));
            }
            chain.push((key.as_str(), doc));
            match doc.extends.as_deref() {
                Some("default") | None => break,
                Some(next) => current = next,
            }
        }
        chain.reverse();
        Ok(chain)
    }
}

pub(crate) fn read_error(reason: &str) -> &'static str {
    match reason {
        "size" => "file_too_large",
        "encoding" => "invalid_utf8",
        _ => "read_failed",
    }
}
