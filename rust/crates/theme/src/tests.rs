//! Cross-host contract examples and failure paths. No native files or clocks.

use super::*;

/// The preview colors a settings picker card expects from `theme.resolve`.
const PREVIEW: [&str; 18] = [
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

fn resolve(payload: Value) -> Value {
    execute(RESOLVE, payload).unwrap()
}
fn command(args: &[&str], input: Value, source: Option<&str>) -> Value {
    let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
    execute(
        PLAN_EDIT,
        json!({"command":plan_cli(&args).unwrap(),"input":input,"source":source}),
    )
    .unwrap()
}

#[test]
fn shared_resolution_fixture_keeps_layers_and_diagnostics() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../fixtures/application/theme-v1.json")).unwrap();
    let result = resolve(fixture["request"].clone());
    assert_eq!(result["active"], "dark");
    let dark = &result["dark"];
    assert_eq!(dark["valid"], true);
    for (key, value) in fixture["expected"].as_object().unwrap() {
        assert_eq!(&dark["colors"][key], value, "{key}");
    }
    for (key, origin) in [
        ("ui.primary", "global"),
        ("settings.accent", "derived"),
        ("log.tx", "inherited"),
        ("syntax.keyword", "scoped"),
        ("ai.accent", "theme"),
        ("ui.text", "default"),
    ] {
        assert_eq!(dark["origins"][key], origin, "{key}");
    }
    assert_eq!(dark["diagnostics"][0]["code"], "unknown_color");
    assert_eq!(result["light"]["colors"]["ui.primary"], "#57AFFF");
}

#[test]
fn registry_is_total_and_original_syntax_roles_match_the_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/editor-themes/lithe-v1.json"
    ))
    .unwrap();
    let result = resolve(json!({}));
    for appearance in ["light", "dark"] {
        let slot = &result[appearance];
        for (id, entry) in REGISTRY.iter() {
            let color = slot["colors"][id].as_str().unwrap();
            assert_eq!(normalize(color).as_deref(), Some(color), "{id}");
            assert_eq!(slot["origins"][id], "default");
            assert!(!entry.description.is_empty());
            if let Some(name) = id.strip_prefix("syntax.") {
                let role = fixture["fallbacks"][name].as_str().unwrap_or(name);
                assert_eq!(
                    color,
                    fixture["appearances"][appearance][role]
                        .as_str()
                        .unwrap()
                        .to_ascii_uppercase()
                );
            }
        }
        assert_eq!(slot["diagnostics"][0]["code"], "default_contrast");
    }
    let changed = resolve(
        json!({"overrides":r##"{"ui.background":"#000","ui.text":"#fff","ui.primary":"#0f0","ui.hover":"#4688"}"##}),
    );
    assert_eq!(changed["dark"]["colors"]["ui.selection"], "#003800");
    assert_eq!(changed["dark"]["colors"]["editor.currentLine"], "#44668852");
}

#[test]
fn file_errors_are_fatal_only_for_the_affected_slot_and_item_errors_are_warnings() {
    for (text, code) in [
        ("{", "invalid_json"),
        (r#"{"version":2}"#, "invalid_version"),
        (
            r#"{"version":1,"id":"y","name":"Y","type":"dark"}"#,
            "invalid_id",
        ),
        (
            r#"{"version":1,"id":"x","name":"X","type":"light"}"#,
            "type_mismatch",
        ),
        (
            r#"{"version":1,"id":"x","name":"X","type":"dark","extends":"custom:x"}"#,
            "inheritance_cycle",
        ),
        (
            r#"{"version":1,"id":"x","name":"X","type":"dark","extends":"custom:y"}"#,
            "parent_missing",
        ),
    ] {
        let out = resolve(json!({"files":{"x":text},"config":{"darkTheme":"custom:x"}}));
        assert_eq!(out["dark"]["valid"], false);
        assert_eq!(out["dark"]["id"], "default-dark");
        assert_eq!(out["dark"]["diagnostics"][0]["code"], code);
        assert_eq!(out["light"]["valid"], true);
    }
    let out = resolve(
        json!({"overrides":r##"{"ui.text":"red","ui.primary":"#F01","syntax.keyword":"#FFFF"}"##}),
    );
    assert_eq!(out["light"]["valid"], true);
    assert_eq!(out["light"]["colors"]["ui.primary"], "#FF0011");
    assert_eq!(out["light"]["diagnostics"][0]["code"], "invalid_color");
    assert!(out["light"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "low_contrast"));
}

#[test]
fn portable_stems_total_budgets_and_chains_are_bounded() {
    let plan=execute(PLAN_READ,json!({"entries":["ok.json","../x.json","nul.json","a.tmp","A.json","x.json~","com1.json",".hidden.json"]})).unwrap();
    assert_eq!(plan["files"], json!([{"id":"ok","name":"themes/ok.json"}]));
    assert!(execute(PLAN_READ, json!({"entries":vec!["x";MAX_ENTRIES+1]})).is_err());
    let mut files = json!({});
    for i in 0..=MAX_DEPTH {
        let key = format!("a{i}");
        files[&key]=json!(json!({"version":1,"name":"A","id":key,"type":"light","extends":format!("custom:a{}",i+1)}).to_string());
    }
    let out = resolve(json!({"files":files,"config":{"lightTheme":"custom:a0"}}));
    assert_eq!(out["light"]["diagnostics"][0]["code"], "inheritance_depth");
    let invalid = command(
        &["validate", "candidate"],
        json!({}),
        Some(&" ".repeat(MAX_BYTES + 1)),
    );
    assert_eq!(invalid["diagnostics"][0]["code"], "file_too_large");
}

#[test]
fn native_ansi_is_a_fallback_and_alpha_is_composited_for_opaque_consumers() {
    let out = resolve(
        json!({"nativeAnsi":["#FFFFFF","#FFFFFF","#111111"],"overrides":r##"{"terminal.ansi0":"#f00","editor.background":"#000","syntax.keyword":"#f008"}"##}),
    );
    assert_eq!(out["dark"]["colors"]["terminal.ansi0"], "#FF0000");
    assert_eq!(out["dark"]["origins"]["terminal.ansi1"], "native");
    assert_eq!(out["dark"]["origins"]["terminal.ansi2"], "default");
    assert_eq!(out["dark"]["colors"]["syntax.keyword"], "#880000");
}

#[test]
fn plugin_ownership_high_contrast_and_custom_slots_are_independent() {
    let plugin = json!({"pluginID":"dev.lithe.test.sample","contributes":{
        "colors":[{"id":"badge","light":"#f00","dark":"#0f0","description":"Plugin badge"}],
        "themes":[{"version":1,"type":"dark","id":"night","name":"Night","colors":{"ui.primary":"#123"}}]}});
    let mut input = json!({"systemDark":true,"config":{"darkTheme":"plugin:dev.lithe.test.sample:night"},"plugins":[plugin]});
    let out = resolve(input.clone());
    assert_eq!(out["dark"]["colors"]["ui.primary"], "#112233");
    assert_eq!(
        out["dark"]["variables"]["dev.lithe.test.sample"]["--lithe-plugin-badge"],
        "#00FF00"
    );
    input["config"]["highContrast"] = json!(true);
    let high = resolve(input.clone());
    assert_eq!(high["dark"]["colors"]["ui.background"], "#000000");
    assert_eq!(high["light"]["colors"]["ui.background"], "#FFFFFF");
    input["config"]["highContrast"] = json!(false);
    input["plugins"] = json!([]);
    let gone = resolve(input);
    assert_eq!(gone["dark"]["valid"], false);
    assert_eq!(gone["dark"]["variables"], json!({}));
}

#[test]
fn create_seeds_a_complete_theme_document_from_the_slot() {
    let input = json!({"config":{"darkTheme":"midnight"}});
    let created = command(&["create", "ocean", "--dark"], input.clone(), None);
    assert_eq!(created["ok"], true);
    let document: Value = serde_json::from_str(created["content"].as_str().unwrap()).unwrap();
    assert_eq!(document["id"], "ocean");
    assert_eq!(document["type"], "dark");
    assert_eq!(document["name"], "ocean");
    let resolved = resolve(input);
    assert_eq!(
        document["colors"]["ui.background"],
        resolved["dark"]["colors"]["ui.background"]
    );
    assert_eq!(
        document["syntax"]["keyword"],
        resolved["dark"]["colors"]["syntax.keyword"]
    );
    assert!(document["colors"].as_object().unwrap().len() > 100);
    assert!(document["syntax"].as_object().unwrap().len() >= 20);
}

#[test]
fn edit_plans_never_mutate_unrelated_slots_or_overwrite_an_existing_file() {
    let created = command(&["generate", "ocean", "#08F", "--dark"], json!({}), None);
    assert_eq!(created["ok"], true);
    assert_eq!(created["target"], "themes/ocean.json");
    let mut input = json!({"files":{"ocean":created["content"]},"config":{"lightTheme":"mist"}});
    let change = command(&["set", "custom:ocean", "--dark"], input.clone(), None);
    assert_eq!(change["ok"], true);
    assert_eq!(change["config"]["lightTheme"], "mist");
    assert_eq!(change["config"]["darkTheme"], "custom:ocean");
    input["config"] = change["config"].clone();
    assert_eq!(
        command(&["delete", "ocean"], input.clone(), None)["ok"],
        false
    );
    assert_eq!(
        command(&["create", "ocean"], input.clone(), None)["ok"],
        false
    );
    assert_eq!(
        command(&["set", "custom:ocean", "--light"], input.clone(), None)["ok"],
        false
    );
    let exported = command(&["export", "--dark"], input.clone(), None);
    let checked = command(
        &["validate", "candidate.json", "--json"],
        json!({}),
        Some(&exported["document"].to_string()),
    );
    assert_eq!(checked["theme"]["colors"], change["theme"]["colors"]);
    assert!(plan_cli(&["create".into(), "../x".into()]).is_err());
    assert!(plan_cli(&["set".into(), "x".into(), "--dark".into(), "--light".into()]).is_err());
    let schema = execute(SCHEMA, json!({})).unwrap();
    assert!(schema["theme"]["properties"]["syntax"]["properties"]["keyword"].is_object());
}

#[test]
fn import_portable_schemes_including_styles_and_reject_external_references() {
    let bright = r##"{"type":"light","colors":{"editor.background":"#122"}}"##;
    for (args, expected) in [
        (vec!["import", "bright.json", "sample"], false),
        (vec!["import", "bright.json", "sample", "--dark"], true),
    ] {
        let choice = command(&args, json!({}), Some(bright));
        assert_eq!(choice["theme"]["dark"], expected);
    }
    let vs = command(
        &["import", "theme.json", "sample"],
        json!({}),
        Some(
            r##"{
       // colors
       "colors":{"editor.background":"#123","terminal.ansiBrightGreen":"#ABC",},
       "tokenColors":[{"scope":"entity.name.function","settings":{"foreground":"#F60","fontStyle":"italic"}}],
       "semanticTokenColors":{"method.declaration":{"foreground":"#AA1","bold":true}},
    }"##,
        ),
    );
    assert_eq!(vs["theme"]["dark"], true);
    assert_eq!(vs["theme"]["colors"]["terminal.ansi10"], "#AABBCC");
    assert_eq!(vs["theme"]["tokens"]["function"]["foreground"], "#FF6600");
    assert_eq!(
        vs["theme"]["semantic"]["method.declaration"]["fontStyle"],
        "bold"
    );
    let idea = command(
        &["import", "x.icls", "idea"],
        json!({}),
        Some(
            r#"<scheme parent_scheme="Darcula"><attributes><option name="DEFAULT_KEYWORD"><value><option name="FOREGROUND" value="AABBCC"/></value></option></attributes></scheme>"#,
        ),
    );
    assert_eq!(idea["theme"]["colors"]["syntax.keyword"], "#AABBCC");
    let tm = command(
        &["import", "x.tmTheme", "tm"],
        json!({}),
        Some(
            r#"<plist><dict><key>settings</key><array><dict><key>settings</key><dict><key>background</key><string>#102033</string></dict></dict></array></dict></plist>"#,
        ),
    );
    assert_eq!(tm["theme"]["colors"]["ui.editor"], "#102033");
    for (path, text) in [
        ("x.json", r#"{"include":"../../some.json"}"#),
        ("x.icls", "<!DOCTYPE scheme [<!ENTITY a 'b'>]><scheme/>"),
    ] {
        assert_eq!(
            command(&["import", path, "x"], json!({}), Some(text))["diagnostics"][0]["code"],
            "external_reference"
        );
    }
}

#[test]
fn editing_an_explicit_editor_role_uses_its_real_source_and_reset_exposes_the_theme() {
    let input = json!({"syntaxOverrides":{"keyword":"#fff","comment":"#aaa"},
        "overrides":r##"{"syntax.keyword":"#789"}"##});
    for operation in ["override", "reset"] {
        let plan = execute(
            PLAN_EDIT,
            json!({"input":input,"command":{
                "operation":operation,"id":"default-dark","key":"syntax.keyword","value":"#456"
            }}),
        )
        .unwrap();
        assert_eq!(plan["ok"], true);
        assert_eq!(plan["syntaxOverrides"]["comment"], "#aaa");
        assert!(plan.get("target").is_none());
        let (value, origin) = if operation == "reset" {
            ("#778899", "global")
        } else {
            ("#445566", "editor")
        };
        assert_eq!(plan["theme"]["colors"]["syntax.keyword"], value);
        assert_eq!(plan["theme"]["origins"]["syntax.keyword"], origin);
    }
}

#[test]
fn qualified_scopes_cannot_be_shadowed_by_display_names_and_reset_masks_short_names() {
    let files = json!({
        "a": r#"{"version":1,"id":"a","name":"default-dark","type":"dark"}"#,
        "b": r#"{"version":1,"id":"b","name":"Aqua","type":"dark"}"#
    });
    let input = json!({"mode":"dark","config":{"darkTheme":"custom:a"},"files":files,
        "overrides":r##"{"[default-dark]":{"ui.primary":"#fff"},"[Aqua]":{"ui.primary":"#abc"}}"##});
    assert_eq!(
        resolve(input.clone())["dark"]["origins"]["ui.primary"],
        "default"
    );
    let result = execute(
        PLAN_EDIT,
        json!({"input":input,"command":{"operation":"reset","id":"custom:b","key":"ui.primary"}}),
    )
    .unwrap();
    assert_eq!(result["ok"], true);
    let out: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
    assert_eq!(out["[custom:b]"]["ui.primary"], "default");
    assert_eq!(out["[Aqua]"]["ui.primary"], "#abc");
    assert_eq!(result["theme"]["origins"]["ui.primary"], "default");
}

#[test]
fn validate_checks_local_stems_without_constraining_portable_export_names() {
    let text = r#"{"version":1,"id":"one","type":"light","name":"One"}"#;
    let bad=execute(PLAN_EDIT,json!({"input":{},"command":{"operation":"validate","id":"two","path":"themes/two.json"},"source":text})).unwrap();
    assert_eq!(bad["diagnostics"][0]["code"], "invalid_id");
    let ok = command(&["validate", "backup.json"], json!({}), Some(text));
    assert_eq!(ok["ok"], true);
}

#[test]
fn invalid_overrides_can_be_checked_separately_and_exports_keep_token_rules() {
    let bad = command(
        &["validate", "dir/theme.overrides.json", "--json"],
        json!({}),
        Some("{"),
    );
    assert_eq!(bad["ok"], false);
    let good = command(
        &["validate", "dir/theme.overrides.json"],
        json!({"overrides":"{"}),
        Some(r##"{"ui.primary":"#fee"}"##),
    );
    assert_eq!(good["theme"]["colors"]["ui.primary"], "#FFEEEE");
    let child = json!({"version":1,"type":"dark","name":"Ocean","id":"ocean","palette":{"ink":"@next","next":"#123"},
        "textMateRules":[{"scope":"keyword","settings":{"foreground":"@ink","fontStyle":"italic"}}],
        "semanticTokenColors":{"function.declaration":{"foreground":"@ink","bold":true}}});
    let exported = command(
        &["export", "custom:ocean"],
        json!({"files":{"ocean":child.to_string()}}),
        None,
    );
    let imported = command(
        &["validate", "example.json"],
        json!({}),
        Some(&exported["document"].to_string()),
    );
    assert_eq!(imported["ok"], true, "{imported}");
    for field in ["colors", "tokens", "semantic"] {
        assert_eq!(
            exported["theme"][field], imported["theme"][field],
            "{field}"
        );
    }
}

fn assert_rejected_write(plan: &Value, code: &str) {
    assert_eq!(plan["ok"], false, "unexpected write to {}", plan["target"]);
    assert_eq!(plan["diagnostics"][0]["code"], code);
    assert!(plan.get("target").is_none() && plan.get("content").is_none());
}

// Fill the read budget with valid padded documents, leaving room for a
// candidate whose serialized size can differ from its input size.
fn filled_catalog(remaining: usize) -> Value {
    let mut files = json!({});
    let mut bytes = MAX_TOTAL - remaining;
    for i in 0.. {
        let id = format!("t{i}");
        let text = json!({"version":1,"type":"dark","name":"T","id":id}).to_string();
        let width = bytes.min(MAX_BYTES);
        assert!(width >= text.len());
        files[id] = json!(text.clone() + &" ".repeat(width - text.len()));
        bytes -= width;
        if bytes == 0 {
            break;
        }
    }
    json!({"files":files})
}

#[test]
fn edits_count_retained_overrides_and_replacements_once() {
    let mut input = filled_catalog(MAX_BYTES);
    input["overrides"] = json!("{}".to_owned() + &" ".repeat(MAX_BYTES - 2));
    let create = command(&["create", "next"], input.clone(), None);
    assert_rejected_write(&create, "catalog_limit");
    let replacement = input["files"]["t0"].as_str().unwrap().to_string();
    let update = command(&["update", "t0", "copy.json"], input, Some(&replacement));
    assert_eq!(update["ok"], true);
}

#[test]
fn edits_budget_the_serialized_document_including_its_final_newline() {
    let create = |input| command(&["create", "next"], input, None);
    let size = create(json!({}))["content"].as_str().unwrap().len();
    assert_rejected_write(&create(filled_catalog(size - 1)), "catalog_limit");
    let mut input = filled_catalog(size);
    input["files"]["next"] = create(input.clone())["content"].clone();
    input["config"] = json!({"lightTheme":"custom:next"});
    assert_eq!(resolve(input)["light"]["valid"], true);
}

#[test]
fn override_plans_require_a_reloadable_catalog_and_selection() {
    let edit = |input| {
        execute(PLAN_EDIT, json!({"command":{"operation":"override","key":"ui.primary","value":"#123"},"input":input})).unwrap()
    };
    assert_rejected_write(&edit(filled_catalog(0)), "catalog_limit");
    assert_rejected_write(
        &edit(json!({"config":{"lightTheme":"custom:missing"}})),
        "theme_missing",
    );
}

#[test]
fn unreadable_files_still_occupy_directory_slots() {
    let mut input = json!({"files":{},"readErrors":{"blocked":"read","overrides.json":"read"}});
    for i in 0..MAX_THEMES - 1 {
        let id = format!("t{i}");
        input["files"][&id] =
            json!(json!({"version":1,"type":"light","name":"T","id":id}).to_string());
    }
    assert_rejected_write(
        &command(&["create", "extra"], input.clone(), None),
        "catalog_limit",
    );
    input["readErrors"]
        .as_object_mut()
        .unwrap()
        .remove("blocked");
    assert_eq!(command(&["create", "extra"], input, None)["ok"], true);
}

#[test]
fn updates_protect_inactive_selections_and_dependent_themes() {
    let parent = json!({"version":1,"type":"dark","name":"Parent","id":"parent"});
    let mut replacement = parent.clone();
    replacement["type"] = json!("light");
    let update = |input| {
        command(
            &["update", "parent", "replacement.json"],
            input,
            Some(&replacement.to_string()),
        )
    };
    let mut input = json!({"files":{"parent":parent.to_string()}});
    assert_eq!(update(input.clone())["ok"], true);
    for slot in ["darkTheme", "highContrastDarkTheme"] {
        let mut selected = input.clone();
        selected["config"] = json!({(slot):"custom:parent"});
        assert_rejected_write(&update(selected), "theme_in_use");
    }
    input["files"]["child"] = json!(
        json!({"version":1,"type":"dark","name":"Child","id":"child","extends":"custom:parent"})
            .to_string()
    );
    assert_rejected_write(&update(input.clone()), "theme_in_use");
    assert_eq!(
        command(
            &["update", "parent", "replacement.json"],
            input,
            Some(&parent.to_string())
        )["ok"],
        true
    );
}

#[test]
fn updates_cannot_overflow_a_descendants_inheritance_chain() {
    let mut files = json!({});
    for i in 0..MAX_DEPTH {
        let mut doc = json!({"version":1,"type":"dark","name":"T","id":format!("t{i}")});
        if i != 0 {
            doc["extends"] = json!(format!("custom:t{}", i - 1));
        }
        files[format!("t{i}")] = json!(doc.to_string());
    }
    let source =
        json!({"version":1,"type":"dark","name":"T","id":"t0","extends":"midnight"}).to_string();
    let update = command(
        &["update", "t0", "new.json"],
        json!({"files":files}),
        Some(&source),
    );
    assert_rejected_write(&update, "theme_in_use");
}

#[test]
fn choices_include_the_alma_themes_with_resolved_preview_colors() {
    let out = resolve(json!({}));
    let choices = out["choices"].as_array().unwrap();
    let find = |id: &str| {
        choices
            .iter()
            .find(|choice| choice["id"] == id)
            .unwrap_or_else(|| panic!("missing choice {id}"))
    };
    for (id, name, dark, high) in [
        ("default-light", "Lithe Light", false, false),
        ("default-dark", "Lithe Dark", true, false),
        ("contrast-light", "High Contrast Light", false, true),
        ("contrast-dark", "High Contrast Dark", true, true),
        ("mist", "Mist", false, false),
        ("midnight", "Midnight", true, false),
        ("alma-light", "Alma Dawn", false, false),
        ("motty-dark", "Motty Dark", true, false),
        ("solarized-light", "Solarized Light", false, false),
        ("solarized-dark", "Solarized Dark", true, false),
        ("gruvbox-light", "Gruvbox Light", false, false),
        ("gruvbox-dark", "Gruvbox Dark", true, false),
        ("catppuccin-latte", "Catppuccin Latte", false, false),
        ("catppuccin-mocha", "Catppuccin Mocha", true, false),
        ("rose-pine-dawn", "Rosé Pine Dawn", false, false),
        ("dracula", "Dracula", true, false),
        ("tokyo-night", "Tokyo Night", true, false),
        ("github-light", "GitHub Light", false, false),
    ] {
        let choice = find(id);
        assert_eq!(choice["name"], name, "{id}");
        assert_eq!(choice["dark"], dark, "{id}");
        assert_eq!(choice["highContrast"], high, "{id}");
    }
    assert_eq!(find("default-light")["preview"]["ui.chrome"], "#E8EBEF");
    assert_eq!(find("default-dark")["preview"]["ui.chrome"], "#28292C");
    assert_eq!(find("dracula")["preview"]["ui.chrome"], "#21222C");
    for (id, background) in [
        ("alma-light", "#FFFFFF"),
        ("motty-dark", "#282C34"),
        ("solarized-light", "#FDF6E3"),
        ("solarized-dark", "#002B36"),
        ("gruvbox-light", "#FBF1C7"),
        ("gruvbox-dark", "#282828"),
        ("catppuccin-latte", "#EFF1F5"),
        ("catppuccin-mocha", "#1E1E2E"),
        ("rose-pine-dawn", "#FAF4ED"),
        ("dracula", "#282A36"),
        ("tokyo-night", "#1A1B26"),
        ("github-light", "#FFFFFF"),
    ] {
        let preview = &find(id)["preview"];
        assert_eq!(preview["ui.background"], background, "{id}");
        for &key in PREVIEW.iter() {
            let color = preview[key]
                .as_str()
                .unwrap_or_else(|| panic!("{id} {key}"));
            assert_eq!(normalize(color).as_deref(), Some(color), "{id} {key}");
        }
    }
}

#[test]
fn every_choice_including_custom_and_plugin_themes_carries_a_preview() {
    let plugin = json!({"pluginID":"dev.lithe.test.sample","contributes":{
        "themes":[{"version":1,"type":"dark","id":"night","name":"Night","colors":{"ui.primary":"#123"}}]}});
    let out = resolve(json!({
        "files":{
            "dusk":r##"{"version":1,"id":"dusk","name":"Dusk","type":"dark","extends":"midnight",
                "palette":{"iris":"#B6ACFF"},"colors":{"ui.primary":"@iris"}}"##,
            "broken":r#"{"version":1,"id":"broken","name":"Broken","type":"light","extends":"custom:missing"}"#
        },
        "plugins":[plugin]}));
    let choices = out["choices"].as_array().unwrap();
    for choice in choices {
        let preview = &choice["preview"];
        for &key in PREVIEW.iter() {
            let color = preview[key]
                .as_str()
                .unwrap_or_else(|| panic!("{} {key}", choice["id"]));
            assert_eq!(
                normalize(color).as_deref(),
                Some(color),
                "{} {key}",
                choice["id"]
            );
        }
    }
    let find = |id: &str| {
        choices
            .iter()
            .find(|choice| choice["id"] == id)
            .unwrap_or_else(|| panic!("missing choice {id}"))
    };
    assert_eq!(find("custom:dusk")["preview"]["ui.primary"], "#B6ACFF");
    assert_eq!(find("custom:dusk")["preview"]["ui.background"], "#101725");
    assert_eq!(
        find("plugin:dev.lithe.test.sample:night")["preview"]["ui.primary"],
        "#112233"
    );
    // An unresolvable chain still gets a card from its built-in default.
    assert_eq!(find("custom:broken")["preview"]["ui.background"], "#FFFFFF");
}

#[test]
fn exports_preserve_effective_inherited_styles_after_warnings() {
    let parent = json!({"version":1,"type":"dark","name":"P","id":"p","palette":{"ink":"#abc"},
        "textMateRules":[{"scope":"string","settings":"@ink"}],
        "semanticTokenColors":{"method":"@ink","class":{"bold":false}}});
    let child = json!({"version":1,"type":"dark","name":"C","id":"c","extends":"custom:p",
        "palette":{"ink":"#fff"},"semanticTokenColors":{"method":"bad"}});
    let export = command(
        &["export", "custom:c"],
        json!({"files":{"p":parent.to_string(),"c":child.to_string()}}),
        None,
    );
    assert_eq!(
        export["theme"]["semantic"]["method"]["foreground"],
        "#AABBCC"
    );
    let check = command(
        &["validate", "copy.json"],
        json!({}),
        Some(&export["document"].to_string()),
    );
    assert_eq!(check["ok"], true);
    for field in ["semantic", "tokens"] {
        assert_eq!(check["theme"][field], export["theme"][field], "{field}");
    }
}
