//! Parses explicit subcommands and produces plans for the native adapter.
//! Only Core creates relative targets. An external input file is never a target.

use super::*;
use catalog::{Catalog, Document};

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Command {
    operation: String,
    id: String,
    slot: String,
    high_contrast: Option<bool>,
    path: String,
    name: String,
    seed: String,
    json: bool,
    resolved: bool,
    key: String,
    value: String,
}

/// Parses the arguments following the reserved "theme" subcommand. The
/// application launcher handles the literal path marker before calling us.
pub fn plan_cli(args: &[String]) -> std::result::Result<Value, &'static str> {
    if args.is_empty()
        || args.len() > 12
        || args.iter().any(|v| v.len() > 32768 || v.contains('\0'))
    {
        return Err("Invalid theme command");
    }
    let mut cmd = Command {
        operation: args[0].clone(),
        ..Command::default()
    };
    let mut words = vec![];
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dark" | "--light" if cmd.slot.is_empty() => cmd.slot = arg[2..].to_string(),
            "--json" if !cmd.json => cmd.json = true,
            "--resolved" if !cmd.resolved => cmd.resolved = true,
            "--high-contrast" | "--normal" if cmd.high_contrast.is_none() => {
                cmd.high_contrast = Some(arg == "--high-contrast")
            }
            "--name" if cmd.name.is_empty() => {
                cmd.name = iter
                    .next()
                    .filter(|name| name_valid(name))
                    .ok_or("Invalid theme name")?
                    .clone()
            }
            "--" => {
                words.extend(iter.map(String::as_str));
                break;
            }
            option if option.starts_with('-') => return Err("Unexpected theme option"),
            word => words.push(word),
        }
    }
    match (cmd.operation.as_str(), words.as_slice()) {
        ("list" | "current" | "show" | "schema" | "export", []) => {}
        ("show" | "set" | "export" | "delete" | "create", [id]) => cmd.id = (*id).into(),
        ("validate", [path]) => cmd.path = (*path).into(),
        ("generate", [id, seed]) => {
            cmd.id = (*id).into();
            cmd.seed = (*seed).into();
        }
        ("import", [path, id]) | ("update", [id, path]) => {
            cmd.id = (*id).into();
            cmd.path = (*path).into();
        }
        _ => return Err("Invalid theme command arguments"),
    }
    if cmd.id.len() > 200
        || cmd.id.chars().any(char::is_control)
        || matches!(cmd.operation.as_str(), "update" | "validate" | "import") && cmd.path.is_empty()
        || matches!(
            cmd.operation.as_str(),
            "create" | "update" | "delete" | "import" | "generate"
        ) && !identifier(cmd.id.strip_prefix("custom:").unwrap_or(&cmd.id))
        || cmd.operation == "set" && cmd.id.is_empty()
        || !matches!(cmd.operation.as_str(), "create" | "generate" | "import")
            && !cmd.name.is_empty()
        || cmd.resolved && cmd.operation != "show"
    {
        return Err("Invalid theme selector or argument");
    }
    Ok(json!(cmd))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    input: Input,
    command: Command,
    source: Option<String>,
}

fn reject(error: Diagnostic) -> Value {
    json!({"ok":false,"diagnostics":[error]})
}

pub(crate) fn edit(payload: Value) -> Result<Value> {
    let Edit {
        mut input,
        command: cmd,
        source,
    } = decode(payload)?;
    input.check()?;
    if source.as_ref().is_some_and(|s| s.len() > MAX_BYTES) {
        return Ok(reject(Diagnostic::error("file_too_large", "$")));
    }
    if let Some(on) = cmd.high_contrast {
        input.config.high_contrast = on;
    }
    let catalog = Catalog::build(&input);
    let mut dark = match cmd.slot.as_str() {
        "" => input.dark(),
        "light" => false,
        "dark" => true,
        _ => return Err("Invalid theme slot"),
    };
    let id = cmd.id.strip_prefix("custom:").unwrap_or(&cmd.id);
    let key = format!("custom:{id}");
    match cmd.operation.as_str() {
        "resetSelection" => return Ok(json!({"ok":true,"config":Config::default()})),
        "list" => {
            return Ok(
                json!({"ok":true,"choices":resolve::resolve(&input)["choices"],"errors":catalog.errors}),
            )
        }
        "validate" => {
            let Some(text) = source else {
                return Err("Missing theme source");
            };
            if cmd.path.rsplit(['/', '\\']).next() == Some("theme.overrides.json") {
                input.overrides = Some(text);
                input.read_errors.remove("overrides.json");
                if let Err(error) = resolve::override_document(&input) {
                    return Ok(reject(error));
                }
                let result = resolve::resolve(&input);
                let slot = &result[appearance(dark)];
                return Ok(
                    json!({"ok":slot["valid"],"theme":slot,"diagnostics":slot["diagnostics"]}),
                );
            }
            // An installed candidate must match its filename. Portable
            // copies outside that directory can have arbitrary names.
            let stem = (!cmd.id.is_empty()).then_some(cmd.id.as_str());
            return Ok(check_document(&mut input, &text, stem, None));
        }
        "create" | "generate" | "update" | "import" | "delete" => {
            if !identifier(id) {
                return Ok(reject(Diagnostic::error("invalid_id", "id")));
            }
            let exists = input.files.contains_key(id) || input.read_errors.contains_key(id);
            if matches!(cmd.operation.as_str(), "create" | "generate" | "import") && exists {
                return Ok(reject(Diagnostic::error("already_exists", "id")));
            }
            if matches!(cmd.operation.as_str(), "delete" | "update") && !exists {
                return Ok(reject(Diagnostic::error("theme_missing", "id")));
            }
            if cmd.operation == "delete" {
                if input.config.selections().iter().any(|&(id, _)| id == key)
                    || catalog
                        .docs
                        .values()
                        .any(|doc| doc.extends.as_ref() == Some(&key))
                {
                    return Ok(reject(Diagnostic::error("theme_in_use", "id")));
                }
                return Ok(json!({"ok":true,"remove":true,"target":format!("themes/{id}.json")}));
            }
            let name = if cmd.name.is_empty() { id } else { &cmd.name };
            let mut doc = json!({"version":1,"id":id,"type":appearance(dark),"name":name,"colors":{},"syntax":{}});
            match cmd.operation.as_str() {
                "update" => {
                    return Ok(check_document(
                        &mut input,
                        &source.ok_or("Missing theme source")?,
                        Some(id),
                        Some(&catalog),
                    ))
                }
                "generate" => {
                    let Some(seed) = normalize(&cmd.seed).filter(|v| v.len() == 7) else {
                        return Ok(reject(Diagnostic::error("invalid_color", "seed")));
                    };
                    let (base, fg) = if dark {
                        ("#101010", "#FFFFFF")
                    } else {
                        ("#FFFFFF", "#101010")
                    };
                    let ink = if color::contrast(&seed, "#FFFFFF") >= 4.5 {
                        "#FFFFFF"
                    } else {
                        "#000000"
                    };
                    doc["colors"] = json!({"ui.primary":seed,"ui.primaryForeground":ink,
                        "ui.background":color::mix(base,&seed,0.08),"ui.text":color::mix(fg,&seed,0.08),
                        "ui.panel":color::mix(base,&seed,0.13)});
                    doc["syntax"] = json!({"keyword":color::mix(&seed,fg,0.45),"string":color::mix(&seed,fg,0.62)});
                }
                "import" => {
                    let source = source.as_deref().ok_or("Missing import source")?;
                    if let Err(code) =
                        import::convert(source, &cmd.path, &mut doc, cmd.slot.is_empty())
                    {
                        return Ok(reject(Diagnostic::error(code, "$")));
                    }
                }
                "create" => {
                    // Start from the colors the slot shows now so the new file is a complete,
                    // immediately editable document instead of an empty shell.
                    let selected = input.config.selection(&catalog, dark);
                    let resolved = resolve::slot(&input, &catalog, &selected, dark);
                    if resolved["valid"] == true {
                        let mut colors = serde_json::Map::new();
                        let mut syntax = serde_json::Map::new();
                        for (key, value) in resolved["colors"].as_object().expect("color map") {
                            match key.strip_prefix("syntax.") {
                                Some(role) => syntax.insert(role.to_owned(), value.clone()),
                                None => colors.insert(key.clone(), value.clone()),
                            };
                        }
                        doc["colors"] = json!(colors);
                        doc["syntax"] = json!(syntax);
                    }
                }
                _ => {}
            }
            return Ok(check_document(
                &mut input,
                &doc.to_string(),
                Some(id),
                Some(&catalog),
            ));
        }
        "set" | "preview" | "show" | "export" | "current" | "override" | "reset" => {}
        _ => return Err("Unsupported theme command"),
    }
    if !cmd.id.is_empty() {
        let selector =
            if catalog.docs.contains_key(&cmd.id) || cmd.id == "default" || cmd.id.contains(':') {
                cmd.id.clone()
            } else {
                key
            };
        if cmd.slot.is_empty() {
            if let Some(doc) = catalog.docs.get(&selector) {
                dark = doc.dark();
            }
        }
        *input.config.slot_mut(dark) = selector;
    }
    let selected = input.config.selection(&catalog, dark);
    if matches!(cmd.operation.as_str(), "override" | "reset") {
        if !catalog.entries.contains_key(&cmd.key) {
            return Ok(reject(Diagnostic::error("unknown_color", "key")));
        }
        // An explicit editor preference outranks the override file. Editing
        // that lower layer would report success without changing the ink.
        if let Some(role) = cmd
            .key
            .strip_prefix("syntax.")
            .filter(|role| input.syntax_overrides.contains_key(*role))
        {
            if cmd.operation == "reset" {
                input.syntax_overrides.remove(role);
            } else if let Some(color) = normalize(&cmd.value) {
                input.syntax_overrides.insert(role.to_owned(), color);
            } else {
                return Ok(reject(Diagnostic::error("invalid_color", "value")));
            }
            let slot = resolve::slot(&input, &catalog, &selected, dark);
            return Ok(json!({"ok":slot["valid"],"diagnostics":slot["diagnostics"],
                "theme":slot,"syntaxOverrides":input.syntax_overrides}));
        }
        let mut value = match resolve::override_document(&input) {
            Ok(doc) => doc,
            Err(error) => return Ok(reject(error)),
        };
        let scope = format!("[{selected}]");
        // Reset masks a global or shorthand value without editing that other
        // scope. Otherwise remove only the selected theme's own property.
        let inherited = value.get(&cmd.key).is_some()
            || catalog
                .scopes(&selected)
                .iter()
                .filter(|key| **key != scope)
                .any(|key| value.get(key).and_then(|v| v.get(&cmd.key)).is_some());
        let Some(entry) = value
            .as_object_mut()
            .expect("object")
            .entry(&scope)
            .or_insert(json!({}))
            .as_object_mut()
        else {
            return Ok(reject(Diagnostic::error("invalid_scope", scope)));
        };
        if cmd.operation == "reset" {
            if inherited {
                entry.insert(cmd.key.clone(), json!("default"));
            } else {
                entry.remove(&cmd.key);
            }
            if entry.is_empty() {
                value.as_object_mut().expect("object").remove(&scope);
            }
        } else if let Some(color) = normalize(&cmd.value) {
            entry.insert(cmd.key.clone(), json!(color));
        } else {
            return Ok(reject(Diagnostic::error("invalid_color", "value")));
        }
        let content = pretty(&value);
        if content.len() > MAX_BYTES {
            return Ok(reject(Diagnostic::error(
                "file_too_large",
                "theme.overrides.json",
            )));
        }
        input.overrides = Some(content);
        if input.check().is_err() {
            return Ok(reject(Diagnostic::error("catalog_limit", "$")));
        }
        let slot = resolve::slot(&input, &catalog, &selected, dark);
        let mut reply = json!({"ok":slot["valid"],"diagnostics":slot["diagnostics"],"theme":slot});
        if slot["valid"] == true {
            reply["target"] = json!("theme.overrides.json");
            reply["content"] = json!(input.overrides);
        }
        return Ok(reply);
    }
    let slot = resolve::slot(&input, &catalog, &selected, dark);
    let mut response = json!({"ok":slot["valid"],"diagnostics":slot["diagnostics"],"config":input.config,
        "active":appearance(input.dark()),"slot":appearance(dark),"theme":slot});
    if cmd.operation == "export" && slot["valid"] == true {
        let mut doc = json!({"version":1,"id":catalog.docs[&selected].id,"name":slot["name"],"type":appearance(dark),"colors":{},"syntax":{}});
        for (k, v) in slot["colors"].as_object().expect("color map") {
            if let Some(role) = k.strip_prefix("syntax.") {
                doc["syntax"][role] = v.clone();
            } else {
                doc["colors"][k] = v.clone();
            }
        }
        if let Ok(chain) = catalog.chain(&selected, dark) {
            let mut named = Colors::new();
            let mut lexical = vec![];
            for (_, parent) in chain {
                // Resolution has already reported invalid aliases. Use the same
                // ordering and forward-reference rules when flattening a chain.
                resolve::extend_palette(&mut named, &parent.palette, &mut Vec::new());
                for rule in &parent.lexical {
                    let mut rule = rule.clone();
                    if let Some(rgb) = resolve::value_color(&rule["settings"], &named) {
                        rule["settings"] = json!({"foreground":rgb});
                    } else if let Some(rgb) =
                        resolve::value_color(&rule["settings"]["foreground"], &named)
                    {
                        rule["settings"]["foreground"] = json!(rgb);
                    }
                    lexical.push(rule);
                }
            }
            if !lexical.is_empty() {
                doc["textMateRules"] = json!(lexical);
            }
        }
        // A malformed child rule is ignored by the resolver. Replaying raw
        // declarations here would overwrite its valid inherited style.
        for (selector, style) in slot["semantic"].as_object().expect("semantic styles") {
            let mut portable = json!({});
            if style["foreground"] != "" {
                portable["foreground"] = style["foreground"].clone();
            }
            if style["setsFontStyle"] == true {
                portable["fontStyle"] = style["fontStyle"].clone();
            }
            doc["semanticTokenColors"][selector] = portable;
        }
        // A flattened chain can be larger than any individual input. Never
        // report success for an export the importer itself would reject.
        if let Err(error) = Document::read(&pretty(&doc), None) {
            return Ok(reject(error));
        }
        response["document"] = doc;
    }
    Ok(response)
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).expect("JSON value") + "\n"
}

// Validate a portable candidate in isolation. For publication, the original
// catalog also lets us check the effect on already working selections and
// descendants, without blocking repairs to unrelated broken documents.
fn check_document(
    input: &mut Input,
    text: &str,
    expected: Option<&str>,
    before: Option<&Catalog>,
) -> Value {
    let doc = match Document::read(text, expected) {
        Ok(doc) => doc,
        Err(error) => return reject(error),
    };
    let key = format!("custom:{}", doc.id);
    let content = if before.is_some() {
        pretty(&serde_json::from_str(text).expect("validated theme"))
    } else {
        text.to_owned()
    };
    if content.len() > MAX_BYTES {
        return reject(Diagnostic::error("file_too_large", "$"));
    }
    input.files.insert(doc.id.clone(), content);
    input.read_errors.remove(&doc.id);
    // Account for the exact bytes to be published, including the existing
    // override file. Read-only validation does not consume a directory slot.
    if before.is_some() && input.check().is_err() {
        return reject(Diagnostic::error("catalog_limit", "$"));
    }
    // A broken local override must not mask a broken candidate or invalidate
    // a portable document on another machine.
    input.overrides = None;
    input.read_errors.remove("overrides.json");
    input.syntax_overrides.clear();
    input.native_ansi.clear();
    let catalog = Catalog::build(input);
    let theme = resolve::slot(input, &catalog, &key, doc.dark());
    let mut reply = json!({"ok":theme["valid"],"theme":theme,"diagnostics":theme["diagnostics"]});
    if let Some(previous) = before.filter(|_| theme["valid"] == true) {
        if previous.docs.contains_key(&key)
            && previous.breaks_dependents(&catalog, &input.config, &key)
        {
            return reject(Diagnostic::error("theme_in_use", "id"));
        }
        reply["target"] = json!(format!("themes/{}.json", doc.id));
        reply["content"] = json!(input.files[&doc.id]);
    }
    reply
}

/// The public schema is strict for authoring even where loading a document
/// accepts a bad individual item with a warning for forward compatibility.
pub(crate) fn schema(payload: Value) -> Result<Value> {
    if payload != json!({}) {
        return Err("Invalid theme schema request");
    }
    let color = json!({"type":"string","pattern":"^(#[a-fA-F0-9]{3,4}|#[a-fA-F0-9]{6}([a-fA-F0-9]{2})?|@[a-zA-Z0-9_.-]{1,64})$"});
    let mut colors = json!({});
    let mut syntax = json!({});
    let mut overrides = json!({});
    let custom = json!({"anyOf":[color,{"const":"default"}]});
    for (id, entry) in REGISTRY.iter() {
        let mut item = color.clone();
        item["description"] = json!(entry.description);
        if let Some(role) = id.strip_prefix("syntax.") {
            syntax[role] = item;
        } else {
            colors[id] = item;
        }
        overrides[id] = custom.clone();
    }
    let plugin_pattern = r"^plugin\.[a-z0-9._-]+\.[a-z][a-z0-9-]*$";
    let scope = json!({"type":"object","properties":overrides,"additionalProperties":false,
        "patternProperties":{(plugin_pattern):custom}});
    let mut global = scope.clone();
    global["$schema"] = json!("https://json-schema.org/draft/2020-12/schema");
    global["properties"]["$schema"] = json!({"type":"string"});
    global["patternProperties"][r"^\[[^\[\]]+\]$"] = scope;
    let style = json!({"type":"object","properties":{"foreground":color,"fontStyle":{"type":"string"},
        "bold":{"type":"boolean"},"italic":{"type":"boolean"},"underline":{"type":"boolean"},"strikethrough":{"type":"boolean"}}});
    let doc = json!({
        "$schema":"https://json-schema.org/draft/2020-12/schema",
        "type":"object","required":["version","id","name","type"],"additionalProperties":false,
        "properties":{
            "$schema":{"type":"string"},"version":{"const":1},
            "id":{"type":"string","pattern":"^[a-z][a-z0-9_-]{0,63}$"},
            "name":{"type":"string","minLength":1,"maxLength":128},
            "type":{"enum":["light","dark"]},"extends":{"type":"string"},
            "palette":{"type":"object","additionalProperties":color},
            "syntax":{"type":"object","properties":syntax,"additionalProperties":false},
            "colors":{"type":"object","properties":colors,"additionalProperties":false,"patternProperties":{(plugin_pattern):color}},
            "textMateRules":{"type":"array","maxItems":MAX_RULES,"items":{"type":"object","required":["scope","settings"],
                "properties":{"scope":{"oneOf":[{"type":"string"},{"type":"array","items":{"type":"string"}}]},"settings":style}}},
            "semanticTokenColors":{"type":"object","additionalProperties":{"anyOf":[color,style]}}
        }
    });
    Ok(json!({"theme":doc,"overrides":global}))
}
