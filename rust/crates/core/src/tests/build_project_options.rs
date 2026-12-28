//! Native Build document storage syntax shared by macOS and Windows.

use crate::build::project_options_command;
use lithe_plugin_manifest::DeclarativePluginManifest as Manifest;
use serde_json::{json, Value};

#[test]
fn local_option_edits_check_declarations_preserve_siblings_and_reset_to_team_values() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/build-project-options/local-edits.json"
    ))
    .unwrap();
    let mut manifest: Value = serde_json::from_str(include_str!(
        "../../../../../shared/plugins/contract/v1/fixtures/build-systems/build-instance-options.plugin.json"
    ))
    .unwrap();
    // Exercise a workspace option with model-owned choices as well as the
    // fixture's instance-scoped scalars; the storage rules do not depend on the tool.
    manifest["buildSystems"][0]["options"][1]["scope"] = json!("workspace");
    let edit = |local: &Value, root: &str, id: &str, value: Value, model: Value| {
        crate::build::build_edit_stored_option_command::<Manifest>(json!({"manifest":manifest,"buildSystemID":"cargo","request":{
            "document":fixture["team"],"local":local,"root":root,"optionID":id,"value":value,"modelValues":model
        }})).unwrap()
    };
    for case in fixture["cases"].as_array().unwrap() {
        let result = edit(
            &fixture["emptyLocal"],
            case["root"].as_str().unwrap(),
            case["optionID"].as_str().unwrap(),
            case["value"].clone(),
            case["modelValues"].clone(),
        );
        assert_eq!(
            result["status"] == "ok",
            case["valid"].as_bool().unwrap(),
            "{}: {result}",
            case["name"]
        );
        if result["status"] == "ok" {
            let local = &result["edit"]["local"];
            let merged = crate::build::resolve_stored_options_command(
                json!({"document":fixture["team"],"local":local}),
            )
            .unwrap();
            assert_eq!(
                merged["storage"]["document"]["systems"]["dormant"]["options"]["label"],
                "keep"
            );
            assert_eq!(
                merged["storage"]["document"]["systems"]["cargo"]["instances"]["other"]["label"],
                "team other"
            );
            assert_eq!(
                merged["storage"]["document"]["systems"]["cargo"]["savedChoices"]["features"],
                json!(["remembered"])
            );
        }
    }
    let empty = edit(
        &fixture["emptyLocal"],
        "app",
        "features",
        json!([]),
        json!({"features":["alpha"]}),
    );
    let local = &empty["edit"]["local"];
    assert_eq!(
        local["document"]["systems"]["cargo"]["options"]["features"],
        json!(["beta"])
    );
    assert_eq!(
        local["emptySelections"]["cargo"]["app"],
        json!(["features"])
    );
    assert_eq!(
        empty["edit"]["options"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == "features")
            .unwrap()["value"],
        json!([])
    );
    let reset = edit(
        local,
        "app",
        "features",
        Value::Null,
        json!({"features":["alpha"]}),
    );
    assert_eq!(reset["edit"]["local"]["emptySelections"], json!({}));
    assert!(
        reset["edit"]["local"]["document"]["systems"]["cargo"]["options"]
            .get("features")
            .is_none()
    );
    let selected = edit(
        &fixture["emptyLocal"],
        "app",
        "release",
        json!(false),
        json!({}),
    );
    let reset = edit(
        &selected["edit"]["local"],
        "app",
        "release",
        Value::Null,
        json!({}),
    );
    assert_eq!(
        reset["edit"]["options"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == "release")
            .unwrap()["value"],
        true
    );
    let unchanged = edit(
        &fixture["emptyLocal"],
        "app",
        "release",
        Value::Null,
        json!({}),
    );
    assert_eq!(unchanged["edit"]["local"], fixture["emptyLocal"]);
}

#[test]
fn native_build_options_validate_the_shared_cases_without_dropping_custom_values() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/build-project-options/validation.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let original = case["document"].clone();
        let result = project_options_command(json!({"document":original})).unwrap();
        assert_eq!(
            result["status"] == "ok",
            case["valid"].as_bool().unwrap(),
            "{}: {result}",
            case["name"]
        );
        if result["status"] == "ok" {
            assert_eq!(
                result["document"]["systems"],
                project_options_command(json!({"document":result["document"]})).unwrap()
                    ["document"]["systems"]
            );
        }
        assert_eq!(case["document"], original);
    }
    let defaults: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/build-project-options/shared-defaults.json"
    ))
    .unwrap();
    let result = project_options_command(json!({"document":defaults})).unwrap();
    assert_eq!(
        result["document"]["systems"]["make"]["savedChoices"]["profiles"],
        json!(["ci", "manual"])
    );
    assert_eq!(
        result["document"]["systems"]["make"]["instances"]["services/a"]["offline"],
        true
    );
}

#[test]
fn native_build_options_preserve_the_existing_document_bounds() {
    for document in [
        json!({"version":1,"systems":(0..33).map(|i|(format!("tool-{i}"),json!({}))).collect::<serde_json::Map<_,_>>()}),
        json!({"version":1,"systems":{"tool":{"options":(0..257).map(|i|(format!("option-{i}"),json!(true))).collect::<serde_json::Map<_,_>>()}}}),
        json!({"version":1,"systems":{"tool":{"instances":(0..257).map(|i|(format!("root-{i}"),json!({}))).collect::<serde_json::Map<_,_>>()}}}),
        json!({"version":1,"systems":{"tool":{"options":{"text":"x".repeat(2*1024*1024)}}}}),
    ] {
        let result = project_options_command(json!({"document":document})).unwrap();
        assert_eq!(
            result["error"]["code"],
            "plugin.build.invalidOptionsDocument"
        );
    }
}

/// Ignored paths for build detection layer like the other Build options: the
/// local list replaces the team's, and without either Core's default applies.
#[test]
fn ignored_paths_resolve_by_layer_and_local_edits_replace_or_remove_the_list() {
    let empty_local =
        json!({"version":1,"document":{"version":1,"systems":{}},"emptySelections":{}});
    let team = json!({"version":1,"systems":{},"ignoredPaths":[".*","!.config"]});
    let resolve = |team: &Value, local: &Value| {
        crate::build::resolve_stored_options_command(json!({"document":team,"local":local}))
            .unwrap()
    };
    let edit = |team: &Value, local: &Value, patterns: Value| {
        crate::build::edit_ignored_paths_command(
            json!({"document":team,"local":local,"patterns":patterns}),
        )
        .unwrap()
    };

    let plain = json!({"version":1,"systems":{}});
    assert_eq!(
        resolve(&plain, &empty_local)["storage"]["ignoredPaths"],
        json!({"patterns":[".*"],"source":"default"})
    );
    let teams = resolve(&team, &empty_local);
    assert_eq!(
        teams["storage"]["ignoredPaths"],
        json!({"patterns":[".*","!.config"],"source":"team"})
    );
    assert_eq!(
        teams["storage"]["document"]["ignoredPaths"],
        json!([".*", "!.config"])
    );

    let edited = edit(&team, &empty_local, json!(["build/", "\\#literal"]));
    assert_eq!(edited["status"], "ok", "{edited}");
    let local = &edited["edit"]["local"];
    assert_eq!(
        local["document"]["ignoredPaths"],
        json!(["build/", "\\#literal"])
    );
    assert_eq!(
        edited["edit"]["ignoredPaths"],
        json!({"patterns":["build/","\\#literal"],"source":"local"})
    );
    assert_eq!(
        resolve(&team, local)["storage"]["ignoredPaths"]["source"],
        "local"
    );
    // An empty local list is an explicit choice to ignore nothing.
    let nothing = edit(&team, &empty_local, json!([]));
    assert_eq!(
        nothing["edit"]["ignoredPaths"],
        json!({"patterns":[],"source":"local"})
    );

    let removed = edit(&team, local, Value::Null);
    assert_eq!(removed["edit"]["local"], empty_local);
    assert_eq!(removed["edit"]["ignoredPaths"]["source"], "team");

    for (patterns, field) in [
        (json!([".*", ""]), "ignoredPaths[1]"),
        (json!(["# comment"]), "ignoredPaths[0]"),
        (json!(["ok", "[z-a]"]), "ignoredPaths[1]"),
        (json!(["ok", "x".repeat(1025), "!"]), "ignoredPaths[1]"),
        (json!(vec!["a"; 257]), "ignoredPaths[256]"),
    ] {
        let rejected = edit(&team, &empty_local, patterns);
        assert_eq!(rejected["status"], "rejected", "{rejected}");
        assert_eq!(rejected["error"]["code"], "plugin.build.invalidIgnoredPath");
        assert_eq!(rejected["error"]["field"], field);
    }
    // `null` resets the list, so the field must be present rather than
    // defaulting to a reset.
    assert!(
        crate::build::edit_ignored_paths_command(json!({"document":team,"local":empty_local}))
            .is_err()
    );

    // A list Core cannot use makes a stored document invalid as a whole, like
    // any other malformed value, instead of silently falling back.
    let broken = json!({"version":1,"systems":{},"ignoredPaths":["!"]});
    assert_eq!(
        project_options_command(json!({"document":broken})).unwrap()["error"]["code"],
        "plugin.build.invalidOptionsDocument"
    );
    assert_eq!(
        resolve(&plain, &json!({"version":1,"document":broken}))["error"]["code"],
        "plugin.build.invalidOptionsDocument"
    );
}

#[test]
fn effective_options_are_scoped_to_the_declared_system_and_instance() {
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../../../shared/plugins/contract/v1/fixtures/build-systems/build-instance-options.plugin.json"
    ))
    .unwrap();
    let resolve = |system, root, state| {
        crate::build::build_resolve_stored_instance_options_command::<Manifest>(json!({
            "manifest": manifest,
            "buildSystemID": system,
            "request": {
                "root": root, "instanceState":state,
                "document": {"version":1, "systems":{"cargo":{
                    "instanceDefaults":{"label":"team default"},
                    "instances":{"app":{"label":"team app","unknown":"private"}}
                }}},
                "local": {"version":1,"document":{"version":1,"systems":{"cargo":{
                    "instances":{"app":{"label":"local app"}}
                }}}}
            }
        }))
        .unwrap()
    };
    let app = resolve("cargo", "app", false);
    assert_eq!(app["options"]["label"], "local app");
    assert!(app["options"].get("unknown").is_none());
    assert_eq!(
        resolve("cargo", ".", false)["options"]["label"],
        "team default"
    );
    let state = resolve("cargo", "app", true);
    assert_eq!(state["options"]["droppedOptions"], json!(["unknown"]));
    assert_eq!(
        resolve("cargo", ".", true)["options"]["droppedOptions"],
        json!([])
    );
    assert_eq!(
        resolve("foreign", "app", false)["error"]["code"],
        "plugin.build.unavailable"
    );
    assert_eq!(
        resolve("cargo", "../app", false)["error"]["code"],
        "plugin.build.invalidRoot"
    );
}

#[test]
fn linked_roots_merge_across_layers_validate_inputs_and_prune_when_unlinked() {
    let empty_local =
        json!({"version":1,"document":{"version":1,"systems":{}},"emptySelections":{}});
    let team = json!({
        "version": 1,
        "systems": {},
        "linkedRoots": {"cargo": ["team/mod", "shared/mod"]}
    });
    let resolve = |team: &Value, local: &Value| {
        crate::build::resolve_stored_options_command(json!({"document":team,"local":local}))
            .unwrap()
    };
    let edit = |team: &Value, local: &Value, system: &str, root: &str, action: &str| {
        crate::build::edit_linked_roots_command(json!({
            "document": team,
            "local": local,
            "buildSystemID": system,
            "root": root,
            "action": action,
        }))
        .unwrap()
    };

    let initial = resolve(&team, &empty_local);
    assert_eq!(
        initial["storage"]["linkedRoots"],
        json!({"cargo": ["shared/mod", "team/mod"]})
    );
    assert_eq!(initial["storage"]["localLinkedRoots"], json!({}));

    let linked = edit(&team, &empty_local, "cargo", "nested/sub", "link");
    assert_eq!(linked["status"], "ok", "{linked}");
    let local = &linked["edit"]["local"];
    assert_eq!(
        linked["edit"]["linkedRoots"],
        json!({"cargo": ["nested/sub", "shared/mod", "team/mod"]})
    );
    assert_eq!(
        linked["edit"]["localLinkedRoots"],
        json!({"cargo": ["nested/sub"]})
    );
    assert_eq!(
        resolve(&team, local)["storage"]["document"]["linkedRoots"],
        json!({"cargo": ["nested/sub", "shared/mod", "team/mod"]})
    );

    // Linking the same root again is idempotent.
    let duplicate = edit(&team, local, "cargo", "nested/sub", "link");
    assert_eq!(duplicate["edit"]["local"], *local);

    // Unlinking a root restores empty_local when no other local preferences exist.
    let unlinked = edit(&team, local, "cargo", "nested/sub", "unlink");
    assert_eq!(unlinked["status"], "ok", "{unlinked}");
    assert_eq!(unlinked["edit"]["local"], empty_local);
    assert_eq!(
        unlinked["edit"]["linkedRoots"],
        json!({"cargo": ["shared/mod", "team/mod"]})
    );
    assert_eq!(unlinked["edit"]["localLinkedRoots"], json!({}));

    // Unlinking a team-only root leaves the team root intact.
    let team_unlink = edit(&team, &empty_local, "cargo", "team/mod", "unlink");
    assert_eq!(
        team_unlink["edit"]["linkedRoots"],
        json!({"cargo": ["shared/mod", "team/mod"]})
    );

    // Invalid inputs are rejected with stable codes.
    let bad_system = edit(&team, &empty_local, "cargo.plugin", "sub", "link");
    assert_eq!(bad_system["error"]["code"], "plugin.build.invalidSelection");
    let bad_root = edit(&team, &empty_local, "cargo", "../outside", "link");
    assert_eq!(bad_root["error"]["code"], "plugin.build.invalidRoot");
}

#[test]
fn relocate_linked_roots_rewrites_exact_and_descendant_roots_and_validates_paths() {
    let empty_local =
        json!({"version":1,"document":{"version":1,"systems":{}},"emptySelections":{}});
    let team = json!({
        "version": 1,
        "systems": {},
        "linkedRoots": {"alpha": ["services/team-only"]}
    });
    let edit = |local: &Value, system: &str, root: &str| {
        crate::build::edit_linked_roots_command(json!({
            "document": team,
            "local": local,
            "buildSystemID": system,
            "root": root,
            "action": "link",
        }))
        .unwrap()["edit"]["local"]
            .clone()
    };
    let relocate = |local: &Value, from: &str, to: &str| {
        crate::build::relocate_linked_roots_command(json!({
            "document": team,
            "local": local,
            "from": from,
            "to": to,
        }))
        .unwrap()
    };

    // Build local state with exact, nested, sibling-prefix, and unrelated roots across two systems.
    let mut local = edit(&empty_local, "alpha", "services");
    local = edit(&local, "alpha", "services/a");
    local = edit(&local, "alpha", "services/deep/b");
    local = edit(&local, "alpha", "services-extra/keep");
    local = edit(&local, "beta", "services/a");
    local = edit(&local, "beta", ".");

    // Relocating an unaffected path is a clean no-op.
    let noop = relocate(&local, "missing/folder", "other/folder");
    assert_eq!(noop["status"], "ok", "{noop}");
    assert_eq!(noop["relocation"]["changed"], false);
    assert_eq!(noop["relocation"]["local"], local);

    // Relocating "services" rewrites both exact "services" and descendants, without touching
    // "services-extra/keep", ".", or team-only entries.
    let moved = relocate(&local, "services", "apps/core");
    assert_eq!(moved["status"], "ok", "{moved}");
    assert_eq!(moved["relocation"]["changed"], true);
    assert_eq!(
        moved["relocation"]["localLinkedRoots"],
        json!({
            "alpha": ["apps/core", "apps/core/a", "apps/core/deep/b", "services-extra/keep"],
            "beta": [".", "apps/core/a"]
        })
    );
    assert_eq!(
        moved["relocation"]["linkedRoots"],
        json!({
            "alpha": ["apps/core", "apps/core/a", "apps/core/deep/b", "services-extra/keep", "services/team-only"],
            "beta": [".", "apps/core/a"]
        })
    );

    // Relocating into an existing root deduplicates cleanly.
    let dup = edit(&moved["relocation"]["local"], "beta", "merged/a");
    let merged = relocate(&dup, "apps/core/a", "merged/a");
    assert_eq!(merged["relocation"]["changed"], true);
    assert_eq!(
        merged["relocation"]["localLinkedRoots"]["beta"],
        json!([".", "merged/a"])
    );

    // Invalid paths reject with plugin.build.invalidRoot.
    for (from, to) in [
        (".", "sub"),
        ("sub", "."),
        ("../escape", "sub"),
        ("", "sub"),
    ] {
        let rejected = relocate(&local, from, to);
        assert_eq!(
            rejected["error"]["code"], "plugin.build.invalidRoot",
            "expected invalidRoot for ({from}, {to}), got {rejected}"
        );
    }
}

#[test]
fn linked_roots_fixture_and_merged_layer_limits_round_trip() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/build/linked-roots-v1.json"
    ))
    .unwrap();
    let resolve_initial = crate::build::resolve_stored_options_command(json!({
        "document": fixture["teamDocument"],
        "local": fixture["initialLocal"],
    }))
    .unwrap();
    assert_eq!(resolve_initial["status"], "ok", "{resolve_initial}");
    assert_eq!(
        resolve_initial["storage"]["linkedRoots"],
        fixture["expectedInitial"]["linkedRoots"]
    );
    assert_eq!(
        resolve_initial["storage"]["localLinkedRoots"],
        fixture["expectedInitial"]["localLinkedRoots"]
    );
    assert_eq!(
        resolve_initial["storage"]["teamLinkedRoots"],
        fixture["expectedInitial"]["teamLinkedRoots"]
    );

    let after_link = crate::build::edit_linked_roots_command(json!({
        "document": fixture["teamDocument"],
        "local": fixture["initialLocal"],
        "buildSystemID": "fixture-linked",
        "root": fixture["linkRoot"],
        "action": "link",
    }))
    .unwrap();
    assert_eq!(after_link["status"], "ok", "{after_link}");
    assert_eq!(
        after_link["edit"]["linkedRoots"],
        fixture["expectedAfterLink"]["linkedRoots"]
    );
    assert_eq!(
        after_link["edit"]["localLinkedRoots"],
        fixture["expectedAfterLink"]["localLinkedRoots"]
    );
    assert_eq!(
        after_link["edit"]["teamLinkedRoots"],
        fixture["expectedAfterLink"]["teamLinkedRoots"]
    );

    let after_relocate = crate::build::relocate_linked_roots_command(json!({
        "document": fixture["teamDocument"],
        "local": after_link["edit"]["local"],
        "from": fixture["relocate"]["from"],
        "to": fixture["relocate"]["to"],
    }))
    .unwrap();
    assert_eq!(after_relocate["status"], "ok", "{after_relocate}");
    assert_eq!(
        after_relocate["relocation"]["changed"],
        fixture["expectedAfterRelocate"]["changed"]
    );
    assert_eq!(
        after_relocate["relocation"]["linkedRoots"],
        fixture["expectedAfterRelocate"]["linkedRoots"]
    );
    assert_eq!(
        after_relocate["relocation"]["teamLinkedRoots"],
        fixture["expectedAfterRelocate"]["teamLinkedRoots"]
    );

    let workspace = super::support::temporary_root("linked-roots-fixture");
    std::fs::create_dir_all(&workspace).unwrap();
    for rel in fixture["files"].as_array().unwrap() {
        let rel = rel.as_str().unwrap();
        let target = workspace.join(if rel == "a/b/c/d/e/f/g/fixture.build" {
            "moved/b/c/d/e/f/g/fixture.build"
        } else {
            rel
        });
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, b"").unwrap();
    }
    let detected = crate::build::build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace,
        "plugins": [{ "manifest": fixture["manifest"] }],
        "linkedRoots": after_relocate["relocation"]["linkedRoots"],
    }))
    .unwrap();
    assert_eq!(detected["status"], "ok", "{detected}");
    let roots: Vec<&str> = detected["detection"]["instances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|inst| inst["root"].as_str().unwrap())
        .collect();
    assert_eq!(json!(roots), fixture["expectedDetectedInstanceRoots"]);

    // Combining two valid layers (200 team + 60 local = 260 > 256) resolves cleanly and passes
    // build.detect without hitting the single-layer storage cap.
    let team_roots: Vec<String> = (0..200).map(|i| format!("team/r{i}")).collect();
    let local_roots: Vec<String> = (0..60).map(|i| format!("local/r{i}")).collect();
    let team_doc = json!({"version":1,"systems":{},"linkedRoots":{"fixture-linked":team_roots}});
    let mut local_doc =
        json!({"version":1,"document":{"version":1,"systems":{}},"emptySelections":{}});
    for root in &local_roots {
        let edited = crate::build::edit_linked_roots_command(json!({
            "document": team_doc,
            "local": local_doc,
            "buildSystemID": "fixture-linked",
            "root": root,
            "action": "link",
        }))
        .unwrap();
        assert_eq!(edited["status"], "ok", "{edited}");
        local_doc = edited["edit"]["local"].clone();
    }
    let merged = crate::build::resolve_stored_options_command(json!({
        "document": team_doc,
        "local": local_doc,
    }))
    .unwrap();
    assert_eq!(
        merged["storage"]["linkedRoots"]["fixture-linked"]
            .as_array()
            .unwrap()
            .len(),
        260
    );
    let large_detect = crate::build::build_detect_command::<Manifest>(json!({
        "workspaceRoot": workspace,
        "plugins": [{ "manifest": fixture["manifest"] }],
        "linkedRoots": merged["storage"]["linkedRoots"],
    }))
    .unwrap();
    assert_eq!(large_detect["status"], "ok", "{large_detect}");
    let _ = std::fs::remove_dir_all(&workspace);
}
