//! Cross-host contract examples and failure paths. No native files or clocks.

use super::*;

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
