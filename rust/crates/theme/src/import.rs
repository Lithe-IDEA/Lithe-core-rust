//! Data-only interchange for standalone color schemes. Never follow include
//! paths, grammar URLs, XML entity definitions or remote resources.

use super::*;
use quick_xml::{
    events::{BytesStart, Event},
    Reader, XmlVersion,
};

pub(crate) fn convert(source: &str, path: &str, doc: &mut Value, infer: bool) -> Result<()> {
    // A command-line slot wins over an authored type. Infer from the
    // background only when neither source specified an appearance.
    let fallback = if infer {
        doc["type"].take()
    } else {
        Value::Null
    };
    let path = path.to_ascii_lowercase();
    if path.ends_with(".icls") {
        idea(&parse_xml(source)?, doc, infer)?;
    } else if path.ends_with(".tmtheme") {
        textmate(&parse_xml(source)?, doc)?;
    } else {
        vscode(source, doc, infer)?;
    }
    if doc["colors"] == json!({})
        && doc["syntax"] == json!({})
        && doc["textMateRules"].as_array().is_none_or(Vec::is_empty)
        && doc["semanticTokenColors"]
            .as_object()
            .is_none_or(serde_json::Map::is_empty)
    {
        return Err("empty_import");
    }
    if doc["type"].is_null() && doc["colors"]["ui.editor"].is_string() {
        let bg = doc["colors"]["ui.editor"]
            .as_str()
            .and_then(normalize)
            .ok_or("invalid_color")?;
        doc["type"] = json!(appearance(
            color::contrast(&bg, "#FFFFFF") > color::contrast(&bg, "#000000")
        ));
    }
    if doc["type"].is_null() {
        doc["type"] = fallback;
    }
    Ok(())
}

fn vscode(source: &str, doc: &mut Value, infer: bool) -> Result<()> {
    let input: Value =
        serde_json::from_str(&without_comments(source)?).map_err(|_| "invalid_json")?;
    if input.get("include").is_some() || input["tokenColors"].is_string() {
        return Err("external_reference");
    }
    if infer && matches!(input["type"].as_str(), Some("light" | "dark")) {
        doc["type"] = input["type"].clone();
    }
    if let Some(entries) = input["colors"].as_object() {
        for (source, value) in entries {
            let key = match source.as_str() {
                "editor.background" => "ui.editor",
                "editor.foreground" => "editor.foreground",
                "foreground" => "ui.text",
                "sideBar.background" => "ui.panel",
                "titleBar.activeBackground" => "ui.chrome",
                "button.background" => "ui.primary",
                "button.foreground" => "ui.primaryForeground",
                "focusBorder" => "ui.ring",
                "panel.border" => "ui.line",
                "editorWidget.background" => "ui.popover",
                "editorCursor.foreground" => "editor.cursor",
                "editor.selectionBackground" => "editor.selection",
                "editor.lineHighlightBackground" => "editor.currentLine",
                "list.activeSelectionBackground" => "ui.selection",
                "list.inactiveSelectionBackground" => "ui.selectionIdle",
                "list.hoverBackground" => "ui.hover",
                "tab.activeBackground" => "ui.tab",
                "tab.inactiveBackground" => "ui.tabIdle",
                "gitDecoration.modifiedResourceForeground" => "git.modified",
                "gitDecoration.addedResourceForeground" => "git.added",
                "gitDecoration.deletedResourceForeground" => "git.fileDeleted",
                "gitDecoration.untrackedResourceForeground" => "git.untracked",
                "gitDecoration.ignoredResourceForeground" => "git.ignored",
                "terminal.background" => "terminal.background",
                "terminal.foreground" => "terminal.foreground",
                "terminalCursor.foreground" => "terminal.cursor",
                "terminal.selectionBackground" => "terminal.selection",
                _ => {
                    if let Some(index) = [
                        "Black",
                        "Red",
                        "Green",
                        "Yellow",
                        "Blue",
                        "Magenta",
                        "Cyan",
                        "White",
                        "BrightBlack",
                        "BrightRed",
                        "BrightGreen",
                        "BrightYellow",
                        "BrightBlue",
                        "BrightMagenta",
                        "BrightCyan",
                        "BrightWhite",
                    ]
                    .iter()
                    .position(|&name| source.strip_prefix("terminal.ansi") == Some(name))
                    {
                        doc["colors"][format!("terminal.ansi{index}")] = value.clone();
                    }
                    continue;
                }
            };
            doc["colors"][key] = value.clone();
        }
    }
    if let Some(rules) = input.get("tokenColors") {
        doc["textMateRules"] = rules.clone();
    }
    if let Some(rules) = input.get("semanticTokenColors") {
        doc["semanticTokenColors"] = rules.clone();
    }
    Ok(())
}

/// Skip JSONC comments and trailing commas while retaining escaped quotes
/// and comment-shaped text inside strings.
fn without_comments(source: &str) -> Result<String> {
    let bytes = source.trim_start_matches('\u{feff}').as_bytes();
    let (mut quoted, mut escaped) = (false, false);
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    let mut comma = None;
    while index < bytes.len() {
        let ch = bytes[index];
        index += 1;
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == b'\\' {
                escaped = true;
            } else if ch == b'"' {
                quoted = false;
            }
        } else if ch == b'/' && bytes.get(index) == Some(&b'/') {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            out.push(b' ');
            continue;
        } else if ch == b'/' && bytes.get(index) == Some(&b'*') {
            index += 1;
            let end = bytes[index..]
                .windows(2)
                .position(|w| w == b"*/")
                .ok_or("invalid_json")?;
            index += end + 2;
            out.push(b' ');
            continue;
        } else if !ch.is_ascii_whitespace() {
            if matches!(ch, b'}' | b']') {
                if let Some(position) = comma {
                    out[position] = b' ';
                }
            }
            comma = (ch == b',').then_some(out.len());
            quoted = ch == b'"';
        }
        out.push(ch);
    }
    String::from_utf8(out).map_err(|_| "invalid_utf8")
}

#[derive(Default)]
struct Node {
    tag: String,
    attrs: Colors,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn read(start: &BytesStart<'_>) -> Result<Self> {
        let mut node = Self {
            tag: start.name().as_ref().to_string(),
            ..Self::default()
        };
        for attr in start.attributes() {
            let attr = attr.map_err(|_| "invalid_xml")?;
            let key = attr.key.as_ref();
            let value = attr
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|_| "invalid_xml")?;
            node.attrs.insert(key.to_string(), value.into_owned());
        }
        Ok(node)
    }
    fn attr(&self, key: &str) -> &str {
        self.attrs.get(key).map_or("", String::as_str)
    }
    fn field(&self, key: &str) -> Option<&Self> {
        self.children
            .as_chunks::<2>()
            .0
            .iter()
            .find(|pair| pair[0].tag == "key" && pair[0].text == key)
            .map(|pair| &pair[1])
    }
    fn string(&self, key: &str) -> Option<&str> {
        self.field(key)
            .filter(|n| n.tag == "string")
            .map(|n| n.text.trim())
    }
}

fn parse_xml(source: &str) -> Result<Node> {
    let mut reader = Reader::from_str(source);
    let mut stack = vec![Node::default()];
    let mut count = 0;
    loop {
        if stack.len() > 32 || count > 16384 {
            return Err("xml_limit");
        }
        match reader.read_event().map_err(|_| "invalid_xml")? {
            Event::Start(start) => {
                stack.push(Node::read(&start)?);
                count += 1;
            }
            Event::Empty(start) => {
                stack
                    .last_mut()
                    .ok_or("invalid_xml")?
                    .children
                    .push(Node::read(&start)?);
                count += 1;
            }
            Event::End(_) => {
                let node = stack.pop().ok_or("invalid_xml")?;
                stack.last_mut().ok_or("invalid_xml")?.children.push(node);
            }
            Event::Text(text) => stack
                .last_mut()
                .ok_or("invalid_xml")?
                .text
                .push_str(&text.xml_content(XmlVersion::Implicit1_0)),
            Event::GeneralRef(entity) => {
                let mut reference = String::from("&");
                reference.push_str(&entity);
                reference.push(';');
                let text = quick_xml::escape::unescape(&reference).map_err(|_| "invalid_xml")?;
                stack.last_mut().ok_or("invalid_xml")?.text.push_str(&text);
            }
            Event::DocType(doc)
                if doc.as_ref().starts_with("plist PUBLIC ") && !doc.as_ref().contains('[') => {}
            Event::Decl(_) | Event::Comment(_) => {}
            Event::Eof => break,
            _ => return Err("external_reference"),
        }
    }
    if stack.len() != 1 || stack[0].children.len() != 1 || !stack[0].text.trim().is_empty() {
        return Err("invalid_xml");
    }
    Ok(stack[0].children.remove(0))
}

fn idea(root: &Node, doc: &mut Value, infer: bool) -> Result<()> {
    if root.tag != "scheme" {
        return Err("invalid_xml");
    }
    if infer
        && root
            .attr("parent_scheme")
            .to_ascii_lowercase()
            .contains("darcula")
    {
        doc["type"] = json!("dark");
    }
    for section in &root.children {
        for option in &section.children {
            let name = option.attr("name");
            let put = |doc: &mut Value, target: &str, key: &str, raw: &str| {
                let hex = raw.trim_start_matches('#');
                if !hex.is_empty() && hex.len() <= 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    doc[target][key] = json!(format!("#{hex:0>6}"));
                }
            };
            match section.tag.as_str() {
                "colors" => {
                    let key = match name {
                        "CARET_COLOR" => "editor.cursor",
                        "CARET_ROW_COLOR" => "editor.currentLine",
                        "SELECTION_BACKGROUND" => "editor.selection",
                        "GUTTER_BACKGROUND" => "ui.panel",
                        "ADDED_LINES_COLOR" => "gutter.added",
                        "MODIFIED_LINES_COLOR" => "gutter.modified",
                        "DELETED_LINES_COLOR" => "gutter.deleted",
                        _ => continue,
                    };
                    put(doc, "colors", key, option.attr("value"));
                }
                "attributes" => {
                    for item in option.children.iter().flat_map(|value| &value.children) {
                        let value = item.attr("value");
                        if name == "TEXT" && item.attr("name") == "BACKGROUND" {
                            put(doc, "colors", "ui.editor", value);
                        }
                        if item.attr("name") != "FOREGROUND" {
                            continue;
                        }
                        let key = match name.trim_start_matches("DEFAULT_") {
                            "TEXT" => {
                                put(doc, "colors", "editor.foreground", value);
                                "text"
                            }
                            "KEYWORD" => "keyword",
                            "STRING" => "string",
                            "NUMBER" => "number",
                            "LINE_COMMENT" | "BLOCK_COMMENT" => "comment",
                            "DOC_COMMENT" => "documentationComment",
                            "FUNCTION_DECLARATION" | "METHOD_DECLARATION" => "functionDeclaration",
                            "FUNCTION_CALL" | "METHOD_CALL" => "functionCall",
                            "CLASS_NAME" | "INTERFACE_NAME" => "type",
                            "INSTANCE_FIELD" => "field",
                            "CONSTANT" => "constant",
                            "PARAMETER" => "parameter",
                            "LOCAL_VARIABLE" | "IDENTIFIER" => "variable",
                            "METADATA" => "annotation",
                            "OPERATION_SIGN" => "operator",
                            _ => continue,
                        };
                        put(doc, "syntax", key, value);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn textmate(root: &Node, doc: &mut Value) -> Result<()> {
    if root.tag != "plist" {
        return Err("invalid_xml");
    }
    let list = root
        .children
        .first()
        .and_then(|n| n.field("settings"))
        .filter(|n| n.tag == "array")
        .ok_or("invalid_xml")?;
    let mut rules = vec![];
    for rule in &list.children {
        let Some(opts) = rule.field("settings") else {
            continue;
        };
        if let Some(scope) = rule.string("scope") {
            let mut style = json!({});
            for key in ["foreground", "fontStyle"] {
                if let Some(value) = opts.string(key) {
                    style[key] = json!(value);
                }
            }
            rules.push(json!({"scope":scope,"settings":style}));
        } else {
            for (key, target) in [
                ("background", "ui.editor"),
                ("foreground", "editor.foreground"),
                ("caret", "editor.cursor"),
                ("selection", "editor.selection"),
                ("lineHighlight", "editor.currentLine"),
            ] {
                if let Some(value) = opts.string(key) {
                    doc["colors"][target] = json!(value);
                }
            }
        }
    }
    doc["textMateRules"] = json!(rules);
    Ok(())
}
