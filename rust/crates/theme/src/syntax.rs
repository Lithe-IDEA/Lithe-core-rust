//! Converts a bounded subset of TextMate selectors and semantic selectors to
//! Lithe's named tokens. No grammar or regular expression is loaded by a theme.

use super::*;
use catalog::Document;
use resolve::value_color;

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Style {
    foreground: String,
    font_style: String,
    sets_font_style: bool,
}

#[derive(Default)]
pub(crate) struct Rules {
    pub lexical: BTreeMap<String, Style>,
    pub semantic: BTreeMap<String, Style>,
}

fn token_name(scope: &str) -> Option<&str> {
    // Match the scope families the editor currently classifies. More
    // specific families precede their parents, as in syntax.DefaultRules.
    for (prefix, token) in [
        ("comment.block.documentation", "comment.documentation"),
        ("comment.block.javadoc", "comment.documentation"),
        ("comment.line.documentation", "comment.documentation.line"),
        ("punctuation.definition.comment", "comment"),
        ("constant.character.escape", "string.escape"),
        ("string.regexp", "string.regexp"),
        ("storage.type.annotation", "annotation"),
        ("constant.numeric", "number"),
        ("constant.language", "keyword"),
        ("entity.name.function", "function"),
        ("support.function", "function"),
        ("entity.name.type", "type.identifier"),
        ("entity.name.class", "type.identifier"),
        ("entity.name.namespace", "type.identifier"),
        ("support.class", "type.identifier"),
        ("support.type", "type.identifier"),
        ("variable.parameter", "parameter"),
        ("entity.name.tag", "tag"),
        ("keyword.operator", "operator"),
        ("keyword.control", "keyword"),
        ("punctuation", "delimiter"),
        ("comment", "comment"),
        ("keyword", "keyword"),
        ("storage", "keyword"),
        ("variable", "variable"),
        ("string", "string"),
        ("constant", "constant"),
    ] {
        if prefix == scope
            || scope
                .strip_prefix(prefix)
                .is_some_and(|s| s.starts_with('.'))
        {
            return Some(token);
        }
    }
    None
}

fn style(value: &Value, named: &Colors, background: &str) -> Option<Style> {
    let mut result = Style::default();
    let foreground = if value.is_string() {
        Some(value)
    } else {
        value.get("foreground")
    };
    if let Some(fg) = foreground {
        result.foreground = color::opaque(&value_color(fg, named)?, background);
    }
    if let Some(font) = value.get("fontStyle") {
        let font = font.as_str()?;
        if !font
            .split_whitespace()
            .all(|s| matches!(s, "bold" | "italic" | "underline" | "strikethrough"))
        {
            return None;
        }
        result.font_style = font.to_string();
        result.sets_font_style = true;
    } else {
        let mut fonts = vec![];
        for key in ["bold", "italic", "underline", "strikethrough"] {
            if let Some(flag) = value.get(key) {
                if flag.as_bool()? {
                    fonts.push(key);
                }
                result.sets_font_style = true;
            }
        }
        result.font_style = fonts.join(" ");
    }
    (!result.foreground.is_empty() || result.sets_font_style).then_some(result)
}

impl Rules {
    pub fn append(&mut self, doc: &Document, named: &Colors, bg: &str, diag: &mut Vec<Diagnostic>) {
        for (index, rule) in doc.lexical.iter().enumerate() {
            let path = format!("textMateRules[{index}]");
            let Some(style) = style(&rule["settings"], named, bg) else {
                Diagnostic::warn(diag, "invalid_style", path);
                continue;
            };
            let scopes = match &rule["scope"] {
                Value::String(s) => s.split(',').map(str::trim).collect::<Vec<_>>(),
                Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            if scopes.is_empty() || scopes.len() > 64 {
                Diagnostic::warn(diag, "invalid_scope", path);
                continue;
            }
            for scope in scopes {
                if let Some(name) = token_name(scope) {
                    self.lexical.insert(name.to_string(), style.clone());
                } else {
                    Diagnostic::warn(diag, "unsupported_scope", &path);
                }
            }
        }
        for (selector, value) in &doc.semantic {
            let path = format!("semanticTokenColors.{selector}");
            if !selector.is_empty()
                && selector.len() <= 96
                && selector.split('.').all(|part| {
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
            {
                if let Some(style) = style(value, named, bg) {
                    if self.semantic.len() < MAX_RULES || self.semantic.contains_key(selector) {
                        self.semantic.insert(selector.clone(), style);
                        continue;
                    }
                }
            }
            Diagnostic::warn(diag, "invalid_style", path);
        }
    }
}
