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
            (
                "solarized-light",
                "Solarized Light",
                "light",
                Some("default-light"),
                json!({"ui.background":"#FDF6E3","ui.editor":"#FDF6E3","ui.panel":"#EEE8D5","ui.chrome":"#EEE8D5","ui.popover":"#EEE8D5","ui.text":"#586E75","ui.subtle":"#7A8B8D","ui.line":"#DDD6C1","ui.border":"#D3CBB7","ui.input":"#C9C1AA","ui.hover":"#EFE9D7","ui.active":"#E4DDC8","ui.selection":"#D7E7F2","ui.primary":"#1F6F9F","ui.primaryForeground":"#FDF6E3","ui.accent":"#268BD2","ui.success":"#859900","ui.warning":"#B58900","ui.deleted":"#DC322F","editor.foreground":"#586E75","editor.background":"#FDF6E3","terminal.background":"#FDF6E3","terminal.foreground":"#586E75","syntax.keyword":"#859900","syntax.string":"#2AA198","syntax.comment":"#6B7F82","syntax.number":"#D33682","syntax.functionDeclaration":"#268BD2","syntax.type":"#B58900","syntax.boolean":"#CB4B16","syntax.property":"#268BD2","syntax.operator":"#859900"}),
            ),
            (
                "solarized-dark",
                "Solarized Dark",
                "dark",
                Some("default-dark"),
                json!({"ui.background":"#002B36","ui.editor":"#002B36","ui.panel":"#073642","ui.chrome":"#073642","ui.popover":"#073642","ui.text":"#93A1A1","ui.subtle":"#7E9499","ui.line":"#0E4B58","ui.border":"#155565","ui.input":"#1A5F70","ui.hover":"#0A3F4C","ui.active":"#0D4755","ui.selection":"#0F5063","ui.primary":"#4FA8E8","ui.primaryForeground":"#002B36","ui.accent":"#2AA198","ui.success":"#859900","ui.warning":"#B58900","ui.deleted":"#DC322F","editor.foreground":"#93A1A1","editor.background":"#002B36","terminal.background":"#002B36","terminal.foreground":"#93A1A1","syntax.keyword":"#859900","syntax.string":"#2AA198","syntax.comment":"#6F8A91","syntax.number":"#D33682","syntax.functionDeclaration":"#4FA8E8","syntax.type":"#B58900","syntax.boolean":"#CB4B16","syntax.property":"#4FA8E8","syntax.operator":"#859900"}),
            ),
            (
                "gruvbox-light",
                "Gruvbox Light",
                "light",
                Some("default-light"),
                json!({"ui.background":"#FBF1C7","ui.editor":"#FBF1C7","ui.panel":"#EBDBB2","ui.chrome":"#EBDBB2","ui.popover":"#EBDBB2","ui.text":"#3C3836","ui.subtle":"#7C6F64","ui.line":"#D5C4A1","ui.border":"#D5C4A1","ui.input":"#C7B68E","ui.hover":"#F2E6BC","ui.active":"#E8D9A8","ui.selection":"#D5C4A1","ui.primary":"#076678","ui.primaryForeground":"#FBF1C7","ui.accent":"#AF3A03","ui.success":"#79740E","ui.warning":"#B57614","ui.deleted":"#9D0006","editor.foreground":"#3C3836","editor.background":"#FBF1C7","terminal.background":"#FBF1C7","terminal.foreground":"#3C3836","syntax.keyword":"#9D0006","syntax.string":"#79740E","syntax.comment":"#928374","syntax.number":"#8F3F71","syntax.functionDeclaration":"#076678","syntax.type":"#B57614","syntax.boolean":"#9D0006","syntax.property":"#076678","syntax.operator":"#AF3A03"}),
            ),
            (
                "gruvbox-dark",
                "Gruvbox Dark",
                "dark",
                Some("default-dark"),
                json!({"ui.background":"#282828","ui.editor":"#282828","ui.panel":"#1D2021","ui.chrome":"#1D2021","ui.popover":"#32302F","ui.text":"#EBDBB2","ui.subtle":"#928374","ui.line":"#3C3836","ui.border":"#3C3836","ui.input":"#504945","ui.hover":"#32302F","ui.active":"#3C3836","ui.selection":"#504945","ui.primary":"#FABD2F","ui.primaryForeground":"#282828","ui.accent":"#FE8019","ui.success":"#B8BB26","ui.warning":"#FABD2F","ui.deleted":"#FB4934","editor.foreground":"#EBDBB2","editor.background":"#282828","terminal.background":"#1D2021","terminal.foreground":"#EBDBB2","syntax.keyword":"#FB4934","syntax.string":"#B8BB26","syntax.comment":"#928374","syntax.number":"#D3869B","syntax.functionDeclaration":"#83A598","syntax.type":"#FABD2F","syntax.boolean":"#FE8019","syntax.property":"#83A598","syntax.operator":"#FE8019"}),
            ),
            (
                "catppuccin-latte",
                "Catppuccin Latte",
                "light",
                Some("default-light"),
                json!({"ui.background":"#EFF1F5","ui.editor":"#EFF1F5","ui.panel":"#DCE0E8","ui.chrome":"#DCE0E8","ui.popover":"#E6E9EF","ui.text":"#4C4F69","ui.subtle":"#7C7F93","ui.line":"#CCD0DA","ui.border":"#BCC0CC","ui.input":"#BCC0CC","ui.hover":"#E6E9EF","ui.active":"#DCE0E8","ui.selection":"#CCD0DA","ui.primary":"#1E66F5","ui.primaryForeground":"#FFFFFF","ui.accent":"#8839EF","ui.success":"#40A02B","ui.warning":"#DF8E1D","ui.deleted":"#D20F39","editor.foreground":"#4C4F69","editor.background":"#EFF1F5","terminal.background":"#EFF1F5","terminal.foreground":"#4C4F69","syntax.keyword":"#8839EF","syntax.string":"#40A02B","syntax.comment":"#7C7F93","syntax.number":"#FE640B","syntax.functionDeclaration":"#1E66F5","syntax.type":"#DF8E1D","syntax.boolean":"#D20F39","syntax.property":"#1E66F5","syntax.operator":"#8839EF"}),
            ),
            (
                "catppuccin-mocha",
                "Catppuccin Mocha",
                "dark",
                Some("default-dark"),
                json!({"ui.background":"#1E1E2E","ui.editor":"#1E1E2E","ui.panel":"#181825","ui.chrome":"#181825","ui.popover":"#313244","ui.text":"#CDD6F4","ui.subtle":"#7F849C","ui.line":"#313244","ui.border":"#45475A","ui.input":"#45475A","ui.hover":"#313244","ui.active":"#45475A","ui.selection":"#45475A","ui.primary":"#89B4FA","ui.primaryForeground":"#1E1E2E","ui.accent":"#CBA6F7","ui.success":"#A6E3A1","ui.warning":"#F9E2AF","ui.deleted":"#F38BA8","editor.foreground":"#CDD6F4","editor.background":"#1E1E2E","terminal.background":"#181825","terminal.foreground":"#CDD6F4","syntax.keyword":"#CBA6F7","syntax.string":"#A6E3A1","syntax.comment":"#6C7086","syntax.number":"#FAB387","syntax.functionDeclaration":"#89B4FA","syntax.type":"#F9E2AF","syntax.boolean":"#F38BA8","syntax.property":"#89B4FA","syntax.operator":"#89DCEB"}),
            ),
            (
                "rose-pine-dawn",
                "Rosé Pine Dawn",
                "light",
                Some("default-light"),
                json!({"ui.background":"#FAF4ED","ui.editor":"#FAF4ED","ui.panel":"#F2E9E1","ui.chrome":"#F2E9E1","ui.popover":"#F2E9E1","ui.text":"#575279","ui.subtle":"#9893A5","ui.line":"#DFDAD9","ui.border":"#DFDAD9","ui.input":"#CECACD","ui.hover":"#F4EDE4","ui.active":"#EFE5DA","ui.selection":"#DFDAD9","ui.primary":"#286983","ui.primaryForeground":"#FAF4ED","ui.accent":"#907AA9","ui.success":"#56949F","ui.warning":"#EA9D34","ui.deleted":"#B4637A","editor.foreground":"#575279","editor.background":"#FAF4ED","terminal.background":"#FAF4ED","terminal.foreground":"#575279","syntax.keyword":"#286983","syntax.string":"#EA9D34","syntax.comment":"#7F7A93","syntax.number":"#D7827E","syntax.functionDeclaration":"#56949F","syntax.type":"#907AA9","syntax.boolean":"#D7827E","syntax.property":"#56949F","syntax.operator":"#286983"}),
            ),
            (
                "dracula",
                "Dracula",
                "dark",
                Some("default-dark"),
                json!({"ui.background":"#282A36","ui.editor":"#282A36","ui.panel":"#21222C","ui.chrome":"#21222C","ui.popover":"#21222C","ui.text":"#F8F8F2","ui.subtle":"#6272A4","ui.line":"#44475A","ui.border":"#44475A","ui.input":"#44475A","ui.hover":"#343746","ui.active":"#44475A","ui.selection":"#44475A","ui.primary":"#BD93F9","ui.primaryForeground":"#21222C","ui.accent":"#FF79C6","ui.success":"#50FA7B","ui.warning":"#F1FA8C","ui.deleted":"#FF5555","editor.foreground":"#F8F8F2","editor.background":"#282A36","terminal.background":"#21222C","terminal.foreground":"#F8F8F2","syntax.keyword":"#FF79C6","syntax.string":"#F1FA8C","syntax.comment":"#6272A4","syntax.number":"#BD93F9","syntax.functionDeclaration":"#50FA7B","syntax.type":"#8BE9FD","syntax.boolean":"#BD93F9","syntax.property":"#8BE9FD","syntax.operator":"#FF79C6"}),
            ),
            (
                "tokyo-night",
                "Tokyo Night",
                "dark",
                Some("default-dark"),
                json!({"ui.background":"#1A1B26","ui.editor":"#1A1B26","ui.panel":"#16161E","ui.chrome":"#16161E","ui.popover":"#1F2335","ui.text":"#C0CAF5","ui.subtle":"#6C79A3","ui.line":"#292E42","ui.border":"#292E42","ui.input":"#292E42","ui.hover":"#24283B","ui.active":"#292E42","ui.selection":"#33467C","ui.primary":"#7AA2F7","ui.primaryForeground":"#1A1B26","ui.accent":"#BB9AF7","ui.success":"#9ECE6A","ui.warning":"#E0AF68","ui.deleted":"#F7768E","editor.foreground":"#C0CAF5","editor.background":"#1A1B26","terminal.background":"#16161E","terminal.foreground":"#C0CAF5","syntax.keyword":"#BB9AF7","syntax.string":"#9ECE6A","syntax.comment":"#6C79A3","syntax.number":"#FF9E64","syntax.functionDeclaration":"#7AA2F7","syntax.type":"#2AC3DE","syntax.boolean":"#FF9E64","syntax.property":"#7AA2F7","syntax.operator":"#89DDFF"}),
            ),
            (
                "github-light",
                "GitHub Light",
                "light",
                Some("default-light"),
                json!({"ui.background":"#FFFFFF","ui.editor":"#FFFFFF","ui.panel":"#F6F8FA","ui.chrome":"#F6F8FA","ui.popover":"#FFFFFF","ui.text":"#1F2328","ui.subtle":"#656D76","ui.line":"#D0D7DE","ui.border":"#D0D7DE","ui.input":"#D0D7DE","ui.hover":"#F3F4F6","ui.active":"#EBECF0","ui.selection":"#B6E3FF","ui.primary":"#0969DA","ui.primaryForeground":"#FFFFFF","ui.accent":"#0969DA","ui.success":"#1A7F37","ui.warning":"#9A6700","ui.deleted":"#CF222E","editor.foreground":"#1F2328","editor.background":"#FFFFFF","terminal.background":"#FFFFFF","terminal.foreground":"#1F2328","syntax.keyword":"#CF222E","syntax.string":"#0A3069","syntax.comment":"#6E7781","syntax.number":"#0550AE","syntax.functionDeclaration":"#8250DF","syntax.type":"#953800","syntax.boolean":"#0550AE","syntax.property":"#0550AE","syntax.operator":"#CF222E"}),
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
