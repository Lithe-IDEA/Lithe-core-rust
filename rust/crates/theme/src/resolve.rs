//! Layering and diagnostics for one deterministic publication. Resolve
//! dependencies only after all explicit layers and per-theme resets.

use super::*;
use catalog::Catalog;
use syntax::Rules;

pub(crate) fn value_color(value: &Value, named: &Colors) -> Option<String> {
    let value = value.as_str()?;
    if let Some(name) = value.strip_prefix('@') {
        named.get(name).cloned()
    } else {
        normalize(value)
    }
}

pub(crate) fn extend_palette(
    named: &mut Colors,
    values: &BTreeMap<String, Value>,
    warnings: &mut Vec<Diagnostic>,
) {
    // Resolve against the completed parent palette. Forward references
    // within the current palette are independent of JSON key ordering.
    for (name, value) in values {
        let mut current = value;
        let mut resolved = None;
        for _ in 0..MAX_DEPTH {
            if let Some(next) = current
                .as_str()
                .and_then(|s| s.strip_prefix('@'))
                .and_then(|id| values.get(id))
            {
                current = next;
            } else {
                resolved = value_color(current, named);
                break;
            }
        }
        if let Some(color) = resolved.filter(|_| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        }) {
            named.insert(name.clone(), color);
        } else {
            Diagnostic::warn(warnings, "invalid_palette", format!("palette.{name}"));
        }
    }
}

struct Layer {
    colors: Colors,
    origins: Colors,
    named: Colors,
    warnings: Vec<Diagnostic>,
}

impl Layer {
    fn new(catalog: &Catalog, dark: bool) -> Self {
        let mut colors = Colors::new();
        let mut origins = Colors::new();
        for (id, entry) in &catalog.entries {
            colors.insert(
                id.clone(),
                if dark {
                    entry.dark.clone()
                } else {
                    entry.light.clone()
                },
            );
            origins.insert(id.clone(), "default".into());
        }
        Self {
            colors,
            origins,
            named: Colors::new(),
            warnings: Vec::new(),
        }
    }

    fn set(
        &mut self,
        id: &str,
        value: &Value,
        origin: &str,
        path: String,
        reset: Option<&(Colors, Colors)>,
    ) {
        if !self.colors.contains_key(id) {
            Diagnostic::warn(&mut self.warnings, "unknown_color", path);
            return;
        }
        if let Some((colors, origins)) = reset.filter(|_| value == "default") {
            self.colors.insert(id.to_string(), colors[id].clone());
            self.origins.insert(id.to_string(), origins[id].clone());
            return;
        }
        if let Some(color) = value_color(value, &self.named) {
            self.colors.insert(id.to_string(), color);
            self.origins.insert(id.to_string(), origin.to_string());
        } else {
            Diagnostic::warn(&mut self.warnings, "invalid_color", path);
        }
    }

    fn overrides(&mut self, doc: &Value, scopes: &[String]) {
        let reset = (self.colors.clone(), self.origins.clone());
        let mut apply = |value: &Value, origin: &str, prefix: &str| {
            let Some(entries) = value.as_object() else {
                Diagnostic::warn(&mut self.warnings, "invalid_scope", prefix);
                return;
            };
            for (field, color) in entries {
                if prefix.is_empty()
                    && (field.starts_with('[') && field.ends_with(']') || field == "$schema")
                {
                    continue;
                }
                self.set(
                    field,
                    color,
                    origin,
                    format!("{prefix}{field}"),
                    Some(&reset),
                );
            }
        };
        apply(doc, "global", "");
        for scope in scopes {
            if let Some(value) = doc.get(scope) {
                apply(value, "scoped", &format!("{scope}."));
            }
        }
    }

    fn finalize(&mut self, input: &Input, dark: bool) {
        color::derive(&mut self.colors, &mut self.origins);
        let c = &mut self.colors;
        let ground = if dark { "#191A1C" } else { "#FFFFFF" };
        for id in [
            "ui.background",
            "ui.ground",
            "editor.background",
            "terminal.background",
        ] {
            c.insert(id.into(), color::opaque(&c[id], ground));
        }
        // Native colors are observations. An explicit theme always wins.
        for i in 0..16 {
            let key = format!("terminal.ansi{i}");
            if self.origins[&key] == "default" {
                if let Some(rgb) = input
                    .native_ansi
                    .get(i)
                    .and_then(Option::as_deref)
                    .and_then(normalize)
                    .filter(|rgb| {
                        rgb.len() == 7 && color::contrast(rgb, &c["terminal.background"]) >= 4.5
                    })
                {
                    c.insert(key.clone(), rgb);
                    self.origins.insert(key, "native".into());
                }
            }
        }
        let editor = c["editor.background"].clone();
        let terminal = c["terminal.background"].clone();
        for (id, value) in c.iter_mut() {
            if id.starts_with("terminal.ansi") || id == "terminal.foreground" {
                *value = color::opaque(value, &terminal);
            }
            if id.starts_with("syntax.") || id == "editor.foreground" {
                *value = color::opaque(value, &editor);
            }
        }
        for (fg, bg, min) in [
            ("ui.text", "ui.editor", 4.5),
            ("ui.subtle", "ui.panel", 3.),
            ("editor.foreground", "editor.background", 4.5),
            ("ui.primaryForeground", "ui.primary", 4.5),
            ("terminal.foreground", "terminal.background", 4.5),
            ("settings.text", "settings.window", 4.5),
            ("ai.fg", "ai.bg", 4.5),
            ("log.tx", "log.bg", 4.5),
        ] {
            let surface = color::opaque(&c[bg], &c["ui.background"]);
            if color::contrast(&c[fg], &surface) < min {
                // The historical primary button is 4.28:1. Report it once
                // in the resolved data, never change it or block selection.
                let code = if self.origins[fg] == "default" && self.origins[bg] == "default" {
                    "default_contrast"
                } else {
                    "low_contrast"
                };
                Diagnostic::warn(&mut self.warnings, code, fg);
            }
        }
        for (id, value) in c.iter().filter(|(id, _)| id.starts_with("syntax.")) {
            if color::contrast(value, &editor) < 3. {
                Diagnostic::warn(&mut self.warnings, "low_contrast", id);
            }
        }
    }
}

/// Applies one resolved inheritance chain, parents first, so the leaf theme
/// wins. Only documents with token rules contribute palettes.
fn apply_chain<'a>(
    layer: &mut Layer,
    chain: &[(&'a str, &'a catalog::Document)],
    leaf: &str,
    palettes: &mut Vec<(&'a catalog::Document, Colors)>,
) {
    for (base, doc) in chain {
        let origin = if *base == leaf { "theme" } else { "inherited" };
        extend_palette(&mut layer.named, &doc.palette, &mut layer.warnings);
        for (name, value) in &doc.colors {
            layer.set(name, value, origin, format!("colors.{name}"), None);
        }
        for (name, value) in &doc.syntax {
            let path = format!("syntax.{name}");
            layer.set(&path, value, origin, path.clone(), None);
        }
        if !doc.lexical.is_empty() || !doc.semantic.is_empty() {
            palettes.push((*doc, layer.named.clone()));
        }
    }
}

/// The fixed set of colors a settings picker card renders.
const PREVIEW_IDS: [&str; 18] = [
    "ui.background",
    "ui.chrome",
    "ui.panel",
    "ui.editor",
    "ui.text",
    "ui.subtle",
    "ui.primary",
    "ui.primaryForeground",
    "ui.line",
    "ui.selection",
    "ui.accent",
    "syntax.keyword",
    "syntax.string",
    "syntax.comment",
    "syntax.number",
    "syntax.functionDeclaration",
    "syntax.type",
    "syntax.boolean",
];

/// Resolves one theme document on its own for its picker card. Global and
/// scoped overrides, editor syntax preferences and native ANSI are excluded:
/// the card describes the theme, not the current session.
fn preview(catalog: &Catalog, key: &str, doc: &catalog::Document) -> Value {
    let dark = doc.dark();
    let mut layer = Layer::new(catalog, dark);
    let mut palettes = Vec::new();
    // A chain that cannot resolve still gets a card. The built-in default of
    // the same appearance always resolves.
    let builtin = format!("default-{}", appearance(dark));
    let chain = catalog
        .chain(key, dark)
        .unwrap_or_else(|_| catalog.chain(&builtin, dark).expect("built-in theme"));
    let leaf = chain.last().map_or(key, |(id, _)| *id);
    apply_chain(&mut layer, &chain, leaf, &mut palettes);
    layer.finalize(&Input::default(), dark);
    let colors: Colors = PREVIEW_IDS
        .iter()
        .filter_map(|id| Some(((*id).to_string(), layer.colors.get(*id)?.clone())))
        .collect();
    json!(colors)
}

pub(crate) fn override_document(input: &Input) -> std::result::Result<Value, Diagnostic> {
    if let Some(reason) = input.read_errors.get("overrides.json") {
        return Err(Diagnostic::error(
            catalog::read_error(reason),
            "theme.overrides.json",
        ));
    }
    let Some(text) = input.overrides.as_deref() else {
        return Ok(json!({}));
    };
    if text.len() > MAX_BYTES {
        return Err(Diagnostic::error("file_too_large", "theme.overrides.json"));
    }
    let doc: Value = serde_json::from_str(text).map_err(|e| {
        Diagnostic::error(
            "invalid_json",
            format!("theme.overrides.json:{}:{}", e.line(), e.column()),
        )
    })?;
    if !doc.as_object().is_some_and(|o| o.len() <= MAX_RULES) {
        return Err(Diagnostic::error(
            "invalid_overrides",
            "theme.overrides.json",
        ));
    }
    Ok(doc)
}

pub(crate) fn slot(input: &Input, catalog: &Catalog, id: &str, dark: bool) -> Value {
    let mut layer = Layer::new(catalog, dark);
    let mut rules = Rules::default();
    let mut issues = Vec::new();
    let chain = catalog
        .chain(id, dark)
        .and_then(|chain| Ok((chain, override_document(input)?)));
    let (chain, overrides) = match chain {
        Ok(pair) => pair,
        Err(error) => {
            issues.push(error);
            let fallback = format!(
                "{}-{}",
                if input.config.high_contrast {
                    "contrast"
                } else {
                    "default"
                },
                appearance(dark)
            );
            (
                catalog.chain(&fallback, dark).expect("built-in theme"),
                json!({}),
            )
        }
    };
    let (key, selected) = *chain.last().expect("selected document");
    let mut palettes = Vec::new();
    apply_chain(&mut layer, &chain, key, &mut palettes);
    layer.overrides(&overrides, &catalog.scopes(key));
    for (name, value) in &input.syntax_overrides {
        let path = format!("syntax.{name}");
        layer.set(
            &path,
            &Value::String(value.clone()),
            "editor",
            path.clone(),
            None,
        );
    }
    // The editor's default ink uses its own foreground until a syntax text
    // override exists. Explicit syntax text also controls unclassified text.
    let text_origin = layer.origins["syntax.text"].clone();
    if text_origin != "default"
        && (layer.origins["editor.foreground"] == "default" || text_origin == "editor")
    {
        layer.colors.insert(
            "editor.foreground".into(),
            layer.colors["syntax.text"].clone(),
        );
        layer
            .origins
            .insert("editor.foreground".into(), text_origin);
    }
    layer.finalize(input, dark);
    for (doc, named) in palettes {
        rules.append(
            doc,
            &named,
            &layer.colors["editor.background"],
            &mut layer.warnings,
        );
    }
    let variables: BTreeMap<_, _> = catalog
        .variables
        .iter()
        .map(|(owner, names)| {
            let values: Colors = names
                .iter()
                .map(|(name, key)| (name.clone(), layer.colors[key].clone()))
                .collect();
            (owner, values)
        })
        .collect();
    let selectable: Vec<_> = catalog
        .docs
        .iter()
        .filter(|(_, doc)| doc.dark() == dark)
        .map(|(id, _)| id.as_str())
        .collect();
    let valid = issues.is_empty();
    issues.extend(layer.warnings);
    json!({"selectable":selectable,"id":key,"requested":id,"name":selected.name,"dark":dark,"valid":valid,
        "colors":layer.colors,"origins":layer.origins,"diagnostics":issues,
        "tokens":rules.lexical,"semantic":rules.semantic,"variables":variables})
}

pub(crate) fn resolve(input: &Input) -> Value {
    let catalog = Catalog::build(input);
    let choices:Vec<_>=catalog.docs.iter().map(|(key,doc)|json!({
        "id":key,"name":doc.name,"dark":doc.dark(),"highContrast":key.starts_with("contrast-"),
        "preview":preview(&catalog,key,doc)
    })).collect();
    let (syntax_ids, color_ids): (Vec<_>, Vec<_>) = catalog
        .entries
        .keys()
        .partition(|key| key.starts_with("syntax."));
    let light = slot(
        input,
        &catalog,
        &input.config.selection(&catalog, false),
        false,
    );
    let dark = slot(
        input,
        &catalog,
        &input.config.selection(&catalog, true),
        true,
    );
    json!({"mode":input.mode,"config":input.config,"active":appearance(input.dark()),"choices":choices,
        "light":light,"dark":dark,"errors":catalog.errors,"colorIDs":color_ids,"syntaxIDs":syntax_ids})
}
