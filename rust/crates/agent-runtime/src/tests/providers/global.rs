//! Lithe's global model provider list (`aiProviders.*`).

use super::*;
use crate::library::icon_file_name_for_test;
use base64::Engine as _;
use lithe_diagnostics::core_events::capture;
use lithe_request_context::{trace, Source};

mod catalog;

const PNG_HEADER: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
const JPEG_HEADER: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
const ICO_HEADER: &[u8] = &[0x00, 0x00, 0x01, 0x00, 0x01, 0x00];
const WEBP_HEADER: &[u8] = b"RIFF\x10\x00\x00\x00WEBPVP8 ";
const GIF_HEADER: &[u8] = b"GIF89a\x01\x00\x01\x00";

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../fixtures/agents/ai-providers-v1.json"
    ))
    .unwrap()
}

fn global_harness(name: &str) -> Harness {
    let harness = Harness::new(name, ALL_GRANTS);
    let dir = harness.dir.path().to_path_buf();
    harness.run(
        "agentLibrary.configure",
        json!({
            "directory": path_text(&dir.join("library")),
            "userHome": path_text(&dir.join("home")),
        }),
    );
    harness
}

#[test]
fn global_providers_match_fixture_validation_and_round_trip() {
    let fixture = fixture();
    let harness = global_harness("ai providers fixture");

    assert_eq!(
        harness.run("aiProviders.list", json!({})),
        json!({ "providers": [] })
    );

    let ((), events) = capture::run(false, || {
        for provider in fixture["validProviders"].as_array().unwrap() {
            harness.run("aiProviders.save", json!({ "provider": provider }));
        }
    });
    let saved_events: Vec<_> = events
        .iter()
        .filter(|event| event.event == "agent.providers.list_updated")
        .collect();
    assert_eq!(saved_events.len(), 2);
    assert_eq!(saved_events[0].fields["added"], true);
    assert_eq!(saved_events[0].fields["renamed"], false);
    assert_eq!(saved_events[0].fields["providers"], 1);
    assert_eq!(saved_events[1].fields["providers"], 2);

    let listed = harness.run("aiProviders.list", json!({}));
    assert_eq!(listed["providers"].as_array().unwrap().len(), 2);
    assert_eq!(listed["providers"][0]["id"], "my-relay");
    assert_eq!(
        listed["providers"][0]["accounts"].as_array().unwrap().len(),
        2
    );
    assert_eq!(listed["providers"][1]["id"], "local-ollama");
    assert_eq!(listed["providers"][1]["enabled"], false);

    for case in fixture["refusedProviders"].as_array().unwrap() {
        let details = harness.refused("aiProviders.save", json!({ "provider": case["provider"] }));
        assert_eq!(
            details,
            case["details"].as_str().unwrap(),
            "{}",
            case["case"]
        );
    }
}

#[test]
fn global_providers_rename_reorder_remove_and_icons_stay_consistent() {
    let harness = global_harness("ai providers lifecycle");
    let first = json!({
        "id": "alpha",
        "name": "Alpha",
        "baseUrl": "https://alpha.example.com/v1",
        "protocol": "responses"
    });
    let second = json!({
        "id": "beta",
        "name": "Beta",
        "baseUrl": "https://beta.example.com/v1",
        "protocol": "chatCompletions"
    });
    harness.run("aiProviders.save", json!({ "provider": first }));
    harness.run("aiProviders.save", json!({ "provider": second }));

    // A new provider cannot claim an icon file without setIcon.
    let spoofed = json!({
        "id": "gamma",
        "name": "Gamma",
        "baseUrl": "https://gamma.example.com/v1",
        "protocol": "anthropicMessages",
        "icon": { "kind": "file", "format": "png" }
    });
    let after_spoof = harness.run("aiProviders.save", json!({ "provider": spoofed }));
    assert!(after_spoof["providers"][2].get("icon").is_none());
    assert!(after_spoof["providers"][2].get("iconPath").is_none());

    // Duplicate ID on rename is refused, as is an unknown previousId.
    assert_eq!(
        harness.refused(
            "aiProviders.save",
            json!({ "provider": second, "previousId": "alpha" })
        ),
        "aiProviders.duplicateId"
    );
    assert_eq!(
        harness.refused(
            "aiProviders.save",
            json!({ "provider": first, "previousId": "missing" })
        ),
        "aiProviders.unknownProvider"
    );

    // Every accepted image format is stored under ai-provider-icons/ and returned as iconPath.
    for (header, expected_format, expected_ext) in [
        (PNG_HEADER, "png", "png"),
        (JPEG_HEADER, "jpeg", "jpg"),
        (ICO_HEADER, "ico", "ico"),
        (WEBP_HEADER, "webp", "webp"),
        (GIF_HEADER, "gif", "gif"),
    ] {
        let encoded = base64::engine::general_purpose::STANDARD.encode(header);
        let listed = harness.run(
            "aiProviders.setIcon",
            json!({ "id": "alpha", "data": encoded }),
        );
        let alpha = &listed["providers"][0];
        assert_eq!(
            alpha["icon"],
            json!({ "kind": "file", "format": expected_format })
        );
        let path = PathBuf::from(alpha["iconPath"].as_str().unwrap());
        assert!(
            path.is_file(),
            "icon file should exist for {expected_format}"
        );
        assert_eq!(
            path.extension().and_then(|e| e.to_str()),
            Some(expected_ext)
        );
    }

    // SVG and oversized icons are refused.
    let svg = base64::engine::general_purpose::STANDARD.encode(b"<svg><script/></svg>");
    assert_eq!(
        harness.refused("aiProviders.setIcon", json!({ "id": "alpha", "data": svg })),
        "aiProviders.invalidIcon"
    );
    let too_large = base64::engine::general_purpose::STANDARD.encode(vec![0u8; 256 * 1024 + 1]);
    assert_eq!(
        harness.refused(
            "aiProviders.setIcon",
            json!({ "id": "alpha", "data": too_large })
        ),
        "aiProviders.invalidIcon"
    );

    // Set a PNG icon then rename alpha -> alpha-renamed; the icon file moves with it.
    let png = base64::engine::general_purpose::STANDARD.encode(PNG_HEADER);
    let with_png = harness.run("aiProviders.setIcon", json!({ "id": "alpha", "data": png }));
    let old_icon = PathBuf::from(with_png["providers"][0]["iconPath"].as_str().unwrap());
    assert!(old_icon.is_file());

    let renamed = json!({
        "id": "alpha-renamed",
        "name": "Alpha Renamed",
        "baseUrl": "https://alpha.example.com/v1",
        "protocol": "responses",
        "icon": { "kind": "file", "format": "png" }
    });
    let after_rename = harness.run(
        "aiProviders.save",
        json!({ "provider": renamed, "previousId": "alpha" }),
    );
    let new_icon = PathBuf::from(after_rename["providers"][0]["iconPath"].as_str().unwrap());
    assert!(!old_icon.exists());
    assert!(new_icon.is_file());

    // Reorder requires every ID once.
    assert_eq!(
        harness.refused("aiProviders.reorder", json!({ "ids": ["beta", "gamma"] })),
        "aiProviders.invalidOrder"
    );
    assert_eq!(
        harness.refused(
            "aiProviders.reorder",
            json!({ "ids": ["beta", "beta", "gamma"] })
        ),
        "aiProviders.invalidOrder"
    );
    let reordered = harness.run(
        "aiProviders.reorder",
        json!({ "ids": ["gamma", "alpha-renamed", "beta"] }),
    );
    let ids: Vec<&str> = reordered["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["gamma", "alpha-renamed", "beta"]);

    // Switching icon to builtin cleans up the old icon file; remove deletes the provider too.
    let builtin = json!({
        "id": "alpha-renamed",
        "name": "Alpha Renamed",
        "baseUrl": "https://alpha.example.com/v1",
        "protocol": "responses",
        "icon": { "kind": "builtin", "name": "globe" }
    });
    harness.run("aiProviders.save", json!({ "provider": builtin }));
    assert!(!new_icon.exists());

    // Clearing icon via setIcon with omitted data works, and remove deletes its icon file.
    let with_beta_icon = harness.run(
        "aiProviders.setIcon",
        json!({ "id": "beta", "data": base64::engine::general_purpose::STANDARD.encode(PNG_HEADER) }),
    );
    let beta_icon = PathBuf::from(
        with_beta_icon["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "beta")
            .unwrap()["iconPath"]
            .as_str()
            .unwrap(),
    );
    assert!(beta_icon.is_file());
    let after_remove = harness.run("aiProviders.remove", json!({ "id": "beta" }));
    assert!(!beta_icon.exists());
    assert_eq!(after_remove["providers"].as_array().unwrap().len(), 2);
    assert_eq!(
        harness.refused("aiProviders.remove", json!({ "id": "beta" })),
        "aiProviders.unknownProvider"
    );

    // Clearing icon with data: null removes it cleanly.
    harness.run(
        "aiProviders.setIcon",
        json!({ "id": "gamma", "data": base64::engine::general_purpose::STANDARD.encode(PNG_HEADER) }),
    );
    let cleared = harness.run("aiProviders.setIcon", json!({ "id": "gamma" }));
    assert!(cleared["providers"][0].get("icon").is_none());
}

/// Icon files are named after a readable prefix of the provider ID plus a digest of
/// the ID, so two IDs or two formats never share one file on a case-insensitive
/// volume, and every `aiProviders.*` command asks for the same file.
#[test]
fn global_provider_icons_keep_ids_that_differ_only_in_case_apart() {
    let fixture = fixture();
    for case in fixture["iconFiles"].as_array().unwrap() {
        assert_eq!(
            icon_file_name_for_test(
                case["id"].as_str().unwrap(),
                case["format"].as_str().unwrap()
            )
            .as_deref(),
            case["fileName"].as_str(),
            "{}",
            case["case"]
        );
    }
    assert_ne!(
        icon_file_name_for_test("Alpha", "png"),
        icon_file_name_for_test("alpha", "png"),
        "IDs that differ only in case are stored apart"
    );

    let harness = global_harness("ai providers icon names");
    let alpha = |id: &str, icon: bool| {
        let mut provider = json!({
            "id": id,
            "name": "Alpha",
            "baseUrl": "https://alpha.example.com/v1",
            "protocol": "responses"
        });
        if icon {
            provider["icon"] = json!({ "kind": "file", "format": "png" });
        }
        provider
    };
    harness.run(
        "aiProviders.save",
        json!({ "provider": alpha("Alpha", false) }),
    );
    let png = base64::engine::general_purpose::STANDARD.encode(PNG_HEADER);
    let with_icon = harness.run("aiProviders.setIcon", json!({ "id": "Alpha", "data": png }));
    let before = PathBuf::from(with_icon["providers"][0]["iconPath"].as_str().unwrap());
    assert_eq!(
        before.file_name().unwrap().to_str().unwrap(),
        icon_file_name_for_test("Alpha", "png").unwrap()
    );

    // Renaming to the same ID in another case moves the icon to the new ID's file.
    let renamed = harness.run(
        "aiProviders.save",
        json!({ "provider": alpha("alpha", true), "previousId": "Alpha" }),
    );
    let after = PathBuf::from(renamed["providers"][0]["iconPath"].as_str().unwrap());
    assert_eq!(
        after.file_name().unwrap().to_str().unwrap(),
        icon_file_name_for_test("alpha", "png").unwrap()
    );
    assert!(!before.exists(), "the icon is no longer under the old ID");
    assert_eq!(fs::read(&after).unwrap(), PNG_HEADER);

    // The other case of the same ID is another provider with an icon of its own.
    harness.run(
        "aiProviders.save",
        json!({ "provider": alpha("ALPHA", false) }),
    );
    let jpeg = base64::engine::general_purpose::STANDARD.encode(JPEG_HEADER);
    let other = harness.run(
        "aiProviders.setIcon",
        json!({ "id": "ALPHA", "data": jpeg }),
    );
    let other_icon = PathBuf::from(
        other["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "ALPHA")
            .unwrap()["iconPath"]
            .as_str()
            .unwrap(),
    );
    assert_ne!(other_icon, after);
    assert_eq!(
        fs::read(&after).unwrap(),
        PNG_HEADER,
        "the icon of the other case is untouched"
    );

    // Removing one of them removes only its own icon.
    let remaining = harness.run("aiProviders.remove", json!({ "id": "alpha" }));
    assert!(!after.exists());
    assert!(other_icon.is_file());
    assert_eq!(remaining["providers"][0]["id"], "ALPHA");
    assert_eq!(
        PathBuf::from(remaining["providers"][0]["iconPath"].as_str().unwrap()),
        other_icon
    );
}

/// A row `aiProviders.list` returned, `iconPath` included, goes back into
/// `aiProviders.save` as it came; the path is derived, never read from a request.
#[test]
fn global_providers_save_the_row_the_list_returned() {
    let fixture = fixture();
    let harness = global_harness("ai providers listed round trip");
    for case in fixture["listedRoundTrip"].as_array().unwrap() {
        let provider = case["provider"].clone();
        let id = provider["id"].as_str().unwrap().to_owned();
        let icon_format = case["iconFormat"].as_str().unwrap();
        let bytes = match icon_format {
            "png" => PNG_HEADER,
            other => panic!("the fixture names an icon format this test has no bytes for: {other}"),
        };
        harness.run("aiProviders.save", json!({ "provider": provider }));
        harness.run(
            "aiProviders.setIcon",
            json!({
                "id": id,
                "data": base64::engine::general_purpose::STANDARD.encode(bytes)
            }),
        );
        let listed = harness.run("aiProviders.list", json!({}));
        let row = |answer: &Value| {
            answer["providers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == id.as_str())
                .unwrap()
                .clone()
        };
        let mut listed_row = row(&listed);
        let icon_path = PathBuf::from(listed_row["iconPath"].as_str().unwrap());
        assert_eq!(
            icon_path.file_name().unwrap().to_str().unwrap(),
            case["iconFileName"].as_str().unwrap(),
            "{}",
            case["case"]
        );
        assert!(icon_path.is_file(), "{}", case["case"]);

        // Change the name only, and send the row back whole.
        listed_row["name"] = case["renamed"]["name"].clone();
        let saved = harness.run(
            "aiProviders.save",
            json!({ "provider": listed_row, "previousId": id }),
        );
        let saved_row = row(&saved);
        assert_eq!(
            saved_row["name"], case["renamed"]["name"],
            "{}",
            case["case"]
        );
        assert_eq!(
            saved_row["icon"],
            json!({ "kind": "file", "format": icon_format })
        );
        assert_eq!(
            PathBuf::from(saved_row["iconPath"].as_str().unwrap()),
            icon_path
        );
        assert_eq!(fs::read(&icon_path).unwrap(), bytes, "{}", case["case"]);

        // `iconPath` is derived on the way out, so the stored list never holds it.
        let stored =
            fs::read_to_string(harness.dir.path().join("library/ai-providers.json")).unwrap();
        assert!(!stored.contains("iconPath"), "{}", case["case"]);
    }

    // A path a client sends is never a way to a file: a new provider that names one
    // gets no icon, whichever file it names.
    let outside = harness.dir.path().join("outside.png");
    fs::write(&outside, PNG_HEADER).unwrap();
    let spoofed = json!({
        "id": "spoofed",
        "name": "Spoofed",
        "baseUrl": "https://spoofed.example.com/v1",
        "protocol": "responses",
        "iconPath": path_text(&outside)
    });
    let saved = harness.run("aiProviders.save", json!({ "provider": spoofed }));
    let spoofed_row = saved["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "spoofed")
        .unwrap();
    assert!(spoofed_row.get("icon").is_none());
    assert!(spoofed_row.get("iconPath").is_none());
}

#[test]
fn legacy_addresses_can_be_repaired_or_removed() {
    let h = global_harness("legacy endpoints");
    let valid = fixture()["validProviders"][0].clone();
    h.run("aiProviders.save", json!({"provider": valid}));
    let path = h.dir.path().join("library/ai-providers.json");
    let mut file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for field in ["/providers/0/baseUrl", "/providers/0/endpoints/0/baseUrl"] {
        *file.pointer_mut(field).unwrap() = json!("https://relay.example.com:844x/v1");
        fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        let listed = h.run("aiProviders.list", json!({}));
        assert_eq!(listed.pointer(field), file.pointer(field));
        assert_eq!(
            h.refused(
                "aiProviders.save",
                json!({"provider": listed["providers"][0]})
            ),
            "aiProviders.invalidProvider"
        );
        h.run("aiProviders.save", json!({"provider": valid}));
        fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        h.run("aiProviders.remove", json!({"id":"my-relay"}));
        *file.pointer_mut(field).unwrap() = json!("https://relay.example.com/v1");
    }
}

#[test]
fn legacy_icon_survives_failed_rename_and_follows_successful_rename() {
    let h = global_harness("legacy icon");
    h.run(
        "aiProviders.save",
        json!({"provider":fixture()["validProviders"][0]}),
    );
    let list = h.run("aiProviders.setIcon", json!({"id":"my-relay", "data":base64::engine::general_purpose::STANDARD.encode(PNG_HEADER)}));
    let mut row = list["providers"][0].clone();
    let path = PathBuf::from(row["iconPath"].as_str().unwrap());
    let legacy = path.with_file_name("my-relay.png");
    fs::rename(&path, &legacy).unwrap();
    let listed = h.run("aiProviders.list", json!({}));
    assert_eq!(
        fs::read(listed["providers"][0]["iconPath"].as_str().unwrap()).unwrap(),
        PNG_HEADER
    );
    row["id"] = json!("beta");
    let request = json!({"previousId":"my-relay", "provider":row});
    let target = path.with_file_name(icon_file_name_for_test("beta", "png").unwrap());
    fs::create_dir(&target).unwrap();
    assert_eq!(
        h.refused("aiProviders.save", request.clone()),
        "agentLibrary.writeFailed"
    );
    assert_eq!(h.run("aiProviders.list", json!({})), listed);
    assert_eq!(fs::read(&legacy).unwrap(), PNG_HEADER);
    fs::remove_dir(&target).unwrap();
    h.run("aiProviders.save", request);
    assert_eq!(fs::read(target).unwrap(), PNG_HEADER);
    assert!(!legacy.exists());
}

/// An icon that cannot be written leaves the icon the list names in place.
#[test]
fn an_icon_that_cannot_be_written_keeps_the_one_the_list_names() {
    let harness = global_harness("ai providers icon write failure");
    harness.run(
        "aiProviders.save",
        json!({ "provider": {
            "id": "alpha",
            "name": "Alpha",
            "baseUrl": "https://alpha.example.com/v1",
            "protocol": "responses"
        }}),
    );
    let with_png = harness.run(
        "aiProviders.setIcon",
        json!({
            "id": "alpha",
            "data": base64::engine::general_purpose::STANDARD.encode(PNG_HEADER)
        }),
    );
    let icon = PathBuf::from(with_png["providers"][0]["iconPath"].as_str().unwrap());

    // Something else takes the name the JPEG would have, so writing it fails the way
    // a full disk fails a fresh write.
    let blocked = icon
        .parent()
        .unwrap()
        .join(icon_file_name_for_test("alpha", "jpeg").unwrap());
    fs::create_dir(&blocked).unwrap();
    assert_eq!(
        harness.refused(
            "aiProviders.setIcon",
            json!({
                "id": "alpha",
                "data": base64::engine::general_purpose::STANDARD.encode(JPEG_HEADER)
            })
        ),
        "agentLibrary.writeFailed"
    );

    let listed = harness.run("aiProviders.list", json!({}));
    assert_eq!(
        listed["providers"][0]["icon"],
        json!({ "kind": "file", "format": "png" })
    );
    assert_eq!(
        PathBuf::from(listed["providers"][0]["iconPath"].as_str().unwrap()),
        icon
    );
    assert_eq!(fs::read(&icon).unwrap(), PNG_HEADER);
}

/// An icon file the list was never written to name is not left behind, and the icon
/// the list does name stays until the list changes.
#[cfg(unix)]
#[test]
fn an_icon_the_list_could_not_name_is_removed_again() {
    use std::os::unix::fs::PermissionsExt;
    let harness = global_harness("ai providers list write failure");
    let library = harness.dir.path().join("library");
    harness.run(
        "aiProviders.save",
        json!({ "provider": {
            "id": "alpha",
            "name": "Alpha",
            "baseUrl": "https://alpha.example.com/v1",
            "protocol": "responses"
        }}),
    );
    let with_png = harness.run(
        "aiProviders.setIcon",
        json!({
            "id": "alpha",
            "data": base64::engine::general_purpose::STANDARD.encode(PNG_HEADER)
        }),
    );
    let icon = PathBuf::from(with_png["providers"][0]["iconPath"].as_str().unwrap());
    let jpeg = library
        .join("ai-provider-icons")
        .join(icon_file_name_for_test("alpha", "jpeg").unwrap());

    // The icon directory stays writable; the list that would name the icon does not.
    let original = fs::metadata(&library).unwrap().permissions();
    fs::set_permissions(&library, fs::Permissions::from_mode(0o555)).unwrap();
    let replaced = harness.refused(
        "aiProviders.setIcon",
        json!({
            "id": "alpha",
            "data": base64::engine::general_purpose::STANDARD.encode(JPEG_HEADER)
        }),
    );
    let cleared = harness.refused("aiProviders.setIcon", json!({ "id": "alpha" }));
    let mut renamed = with_png["providers"][0].clone();
    renamed["id"] = json!("beta");
    let failed = harness.refused(
        "aiProviders.save",
        json!({"provider":renamed,"previousId":"alpha"}),
    );
    let target = icon.with_file_name(icon_file_name_for_test("beta", "png").unwrap());
    assert_eq!(fs::read(&icon).unwrap(), PNG_HEADER);
    let mut replacement = PNG_HEADER.to_vec();
    replacement.push(1);
    harness.run("aiProviders.setIcon", json!({"id":"alpha", "data":base64::engine::general_purpose::STANDARD.encode(&replacement)}));
    fs::set_permissions(&library, original).unwrap();
    assert_eq!(failed, "agentLibrary.writeFailed");
    assert!(!target.exists());

    assert_eq!(replaced, "agentLibrary.writeFailed");
    assert_eq!(cleared, "agentLibrary.writeFailed");
    assert!(
        !jpeg.exists(),
        "the icon the list never named is removed again"
    );
    let listed = harness.run("aiProviders.list", json!({}));
    assert_eq!(
        listed["providers"][0]["icon"],
        json!({ "kind": "file", "format": "png" })
    );
    assert_eq!(
        PathBuf::from(listed["providers"][0]["iconPath"].as_str().unwrap()),
        icon
    );
    assert_eq!(fs::read(&icon).unwrap(), replacement);
}

#[test]
fn global_providers_refuse_background_changes_and_corrupt_file() {
    let harness = global_harness("ai providers guards");
    let provider = json!({
        "id": "alpha",
        "name": "Alpha",
        "baseUrl": "https://alpha.example.com/v1",
        "protocol": "responses"
    });

    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    for (command, payload) in [
        ("aiProviders.save", json!({ "provider": provider })),
        ("aiProviders.remove", json!({ "id": "alpha" })),
        ("aiProviders.reorder", json!({ "ids": [] })),
        ("aiProviders.setIcon", json!({ "id": "alpha" })),
    ] {
        assert_eq!(
            harness.refused(command, payload),
            "aiProviders.userActionRequired",
            "{command}"
        );
    }
    trace::replace(previous);

    let list_path = harness.dir.path().join("library/ai-providers.json");
    fs::create_dir_all(list_path.parent().unwrap()).unwrap();
    fs::write(&list_path, "{ not valid json").unwrap();
    assert_eq!(
        harness.refused("aiProviders.list", json!({})),
        "aiProviders.invalidFile"
    );
}

#[test]
fn use_global_model_matches_preset_wire_and_writes_cli_config() {
    let mut operations = ALL_OPERATIONS.to_vec();
    operations.push("setProviderModels");
    let test = ProvidersTest::new("use global model", PROVIDER_GRANTS, &operations);
    test.write_config(sample_config());
    test.harness
        .link
        .set_answer(|function, params| match function {
            "providers.read" => providers_read(params).map(|mut answer| {
                answer["models"] = json!([
                    { "id": "builtin-default", "name": "Built-in Default" }
                ]);
                answer["presets"] = json!([
                    {
                        "id": "custom-responses",
                        "name": "OpenAI Responses",
                        "protocol": "openai-responses",
                        "wire": "responses",
                        "keyVariable": "RELAY_API_KEY"
                    }
                ]);
                answer
            }),
            "providers.edit" => providers_edit(params, Edit::Apply),
            other => sample_backend(other, params),
        });

    // Save two global providers: one supporting responses (compatible) and one supporting only gemini (incompatible).
    test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "my-relay",
                "name": "My Relay",
                "baseUrl": "https://chat.relay.example.com/v1",
                "protocol": "chatCompletions",
                "endpoints": [
                    { "protocol": "responses", "baseUrl": "https://responses.relay.example.com/v1" }
                ],
                "models": [
                    { "id": "deepseek-r1", "protocol": "responses", "selected": true }
                ]
            }
        }),
    );
    test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "gemini-only",
                "name": "Gemini Only",
                "baseUrl": "https://gemini.example.com/v1beta",
                "protocol": "geminiGenerateContent"
            }
        }),
    );
    test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "paused",
                "name": "Paused",
                "baseUrl": "https://paused.example.com/v1",
                "protocol": "responses",
                "enabled": false
            }
        }),
    );

    // Selecting a model on a compatible global provider writes addProvider + setProvider + setModel
    // (even though deepseek-r1 is not in the plugin's built-in models catalog).
    let applied = test.harness.run(
        "agentProviders.useGlobalModel",
        json!({
            "agent": AGENT_KEY,
            "providerId": "my-relay",
            "modelId": "deepseek-r1",
            "key": "sk-synthetic-test-key"
        }),
    );
    assert_eq!(applied["changed"], json!(true));
    assert_eq!(applied["wire"], json!("responses"));
    assert_eq!(applied["protocol"], json!("openai-responses"));
    assert_eq!(
        applied["baseUrl"],
        json!("https://responses.relay.example.com/v1")
    );

    let after = test.read();
    assert_eq!(after["provider"]["id"], json!("my-relay"));
    assert_eq!(after["model"]["id"], json!("deepseek-r1"));
    let written = after["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "my-relay")
        .expect("my-relay written to CLI config");
    assert_eq!(
        written["baseUrl"],
        json!("https://responses.relay.example.com/v1")
    );
    assert_eq!(written["protocol"], json!("openai-responses"));
    assert_eq!(written["keyVariable"], json!("RELAY_API_KEY"));
    assert_eq!(written["keySet"], json!(true));
    // The CLI's entry lists the model, which is activated for the agent.
    assert_eq!(written["models"], json!(["deepseek-r1"]));
    assert_eq!(after["activeGlobalModels"], json!(["my-relay/deepseek-r1"]));

    // Incompatible wire protocol is refused cleanly without touching CLI config.
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({
                "agent": AGENT_KEY,
                "providerId": "gemini-only",
                "modelId": "gemini-2.5-pro"
            })
        ),
        "agentProviders.incompatibleProtocol"
    );

    // Disabled global provider is refused.
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({
                "agent": AGENT_KEY,
                "providerId": "paused",
                "modelId": "gpt-5"
            })
        ),
        "agentProviders.invalidChange"
    );

    // Background requests are refused.
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({
                "agent": AGENT_KEY,
                "providerId": "my-relay",
                "modelId": "deepseek-r1"
            })
        ),
        "agentLibrary.userActionRequired"
    );
    trace::replace(previous);
}

#[test]
fn agent_specific_settings_are_checked_and_edited_through_set_setting() {
    let mut ops = ALL_OPERATIONS.to_vec();
    ops.push("setSetting");
    let test = ProvidersTest::new("agent settings", PROVIDER_GRANTS, &ops);
    test.write_config(json!({
        "model": "alpha-default",
        "settings": {
            "sandboxMode": "workspace-write",
            "autoApprove": "false",
            "customPrefix": "lithe"
        }
    }));
    test.harness
        .link
        .set_answer(|function, params| match function {
            "providers.read" => providers_read(params).map(|mut answer| {
                let config_path = PathBuf::from(params["files"][0]["path"].as_str().unwrap());
                let cfg = read_json(&config_path);
                let user = json!({ "layer": "user", "file": "main" });
                answer["settings"] = json!([
                    {
                        "id": "sandboxMode",
                        "label": "Sandbox mode",
                        "description": "Controls filesystem isolation.",
                        "kind": "select",
                        "value": cfg["settings"]["sandboxMode"].as_str().unwrap_or("workspace-write"),
                        "options": [
                            { "id": "read-only", "name": "Read only" },
                            { "id": "workspace-write", "name": "Workspace write" }
                        ],
                        "source": user
                    },
                    {
                        "id": "autoApprove",
                        "label": "Auto approve",
                        "kind": "toggle",
                        "value": cfg["settings"]["autoApprove"].as_str().unwrap_or("false"),
                        "source": user
                    },
                    {
                        "id": "envLocked",
                        "label": "Env locked",
                        "kind": "text",
                        "value": "from-env",
                        "source": { "layer": "environment", "variable": "ALPHA_LOCKED" }
                    }
                ]);
                answer["targets"]["settings"] = json!("main");
                answer
            }),
            "providers.edit" => {
                let change = &params["change"];
                if change["op"] == "setSetting" {
                    let staging = PathBuf::from(params["file"]["staging"].as_str().unwrap());
                    let mut cfg = read_json(&staging);
                    let id = change["id"].as_str().unwrap();
                    let val = change["value"].as_str().unwrap();
                    cfg["settings"][id] = json!(val);
                    fs::write(&staging, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
                    Ok(json!({
                        "format": "litheAgentProvidersEdit",
                        "version": 0,
                        "changed": true
                    }))
                } else {
                    providers_edit(params, Edit::Apply)
                }
            }
            other => sample_backend(other, params),
        });

    let before = test.read();
    assert_eq!(before["settings"].as_array().unwrap().len(), 3);

    // Valid select and toggle edits succeed and reflect in re-read.
    assert!(test.apply(json!({
        "op": "setSetting",
        "id": "sandboxMode",
        "value": "read-only"
    })));
    assert!(test.apply(json!({
        "op": "setSetting",
        "id": "autoApprove",
        "value": "true"
    })));
    let after = test.read();
    assert_eq!(after["settings"][0]["value"], json!("read-only"));
    assert_eq!(after["settings"][1]["value"], json!("true"));

    // Invalid option, unknown setting, and environment-overridden setting are refused cleanly.
    assert_eq!(
        test.refused(json!({ "op": "setSetting", "id": "sandboxMode", "value": "unknown" })),
        "agentProviders.invalidChange"
    );
    assert_eq!(
        test.refused(json!({ "op": "setSetting", "id": "autoApprove", "value": "maybe" })),
        "agentProviders.invalidChange"
    );
    assert_eq!(
        test.refused(json!({ "op": "setSetting", "id": "missing", "value": "x" })),
        "agentProviders.unknownSetting"
    );
    assert_eq!(
        test.refused(json!({ "op": "setSetting", "id": "envLocked", "value": "new" })),
        "agentProviders.overridden"
    );
}

/// A plugin that keeps models per provider, with presets for two wires.
fn activation_test(name: &str, operations: &[&str]) -> ProvidersTest {
    activation_test_with(name, operations, false)
}

/// The same test for a plugin where Lithe keeps the list of providers and the
/// plugin writes the active provider's models into the CLI's own menu.
fn activation_lithe_test(name: &str, operations: &[&str]) -> ProvidersTest {
    activation_test_with(name, operations, true)
}

fn activation_test_with(name: &str, operations: &[&str], lithe: bool) -> ProvidersTest {
    let test = if lithe {
        let mut manifest = providers_manifest(operations);
        manifest["agents"][0]["configuration"]["providers"]["listKeptBy"] = json!("lithe");
        ProvidersTest::with_manifest(name, PROVIDER_GRANTS, manifest)
    } else {
        ProvidersTest::new(name, PROVIDER_GRANTS, operations)
    };
    test.write_config(sample_config());
    let edit = test.edit.clone();
    let credentials = saved::Credentials::default();
    let read = if lithe {
        saved::lithe_read
    } else {
        providers_read
    };
    test.harness
        .link
        .set_answer(move |function, params| match function {
            "providers.read" => read(params).map(|mut answer| {
                answer["models"] = json!([
                    { "id": "builtin-a", "name": "Built-in A" },
                    { "id": "builtin-b", "name": "Built-in B" }
                ]);
                answer["presets"] = json!([
                    {
                        "id": "custom-chat",
                        "name": "Chat Completions",
                        "protocol": "openai-completions",
                        "wire": "chatCompletions",
                        "keyVariable": "RELAY_API_KEY"
                    },
                    {
                        "id": "custom-responses",
                        "name": "Responses",
                        "protocol": "openai-responses",
                        "wire": "responses",
                        "keyVariable": "RELAY_API_KEY"
                    }
                ]);
                if lithe {
                    for preset in answer["presets"].as_array_mut().unwrap() {
                        preset.as_object_mut().unwrap().remove("keyVariable");
                    }
                }
                answer
            }),
            "providers.edit" if lithe => {
                let mut params = params.clone();
                if matches!(*edit.lock().unwrap(), Edit::Wrong)
                    && params["change"]["provider"].is_object()
                {
                    params["change"]["provider"]["models"] = json!(["wrong"]);
                }
                saved::lithe_edit(&params, &credentials)
            }
            "providers.edit" => providers_edit(params, *edit.lock().unwrap()),
            other => sample_backend(other, params),
        });
    test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "relay",
                "name": "Relay",
                "baseUrl": "https://chat.relay.example.com/v1",
                "protocol": "chatCompletions",
                "endpoints": [
                    { "protocol": "responses", "baseUrl": "https://responses.relay.example.com/v1" }
                ],
                "models": [
                    { "id": "model-a", "name": "Model A", "contextWindow": 128000 },
                    { "id": "model-b" },
                    { "id": "model-c", "protocol": "responses" }
                ]
            }
        }),
    );
    test.harness.run(
        "aiProviders.save",
        json!({
            "provider": {
                "id": "paused",
                "name": "Paused",
                "baseUrl": "https://paused.example.com/v1",
                "protocol": "chatCompletions",
                "enabled": false,
                "models": [{ "id": "model-p" }]
            }
        }),
    );
    test
}

fn activate(test: &ProvidersTest, payload: Value) -> Value {
    let mut request = json!({ "agent": AGENT_KEY, "providerId": "relay" });
    for (key, value) in payload.as_object().unwrap() {
        request[key.as_str()] = value.clone();
    }
    test.harness
        .run("agentProviders.activateGlobalModels", request)
}

fn relay_entry(read: &Value) -> Option<Value> {
    read["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|provider| provider["id"] == "relay")
        .cloned()
}

#[test]
fn activate_global_models_saves_per_agent_and_writes_the_cli_entry() {
    let mut operations = ALL_OPERATIONS.to_vec();
    operations.push("setProviderModels");
    let test = activation_test("activate global models", &operations);

    let initial = test.read();
    assert_eq!(initial["activeGlobalModels"], json!([]));
    assert!(relay_entry(&initial).is_none());

    // Activating adds the CLI's entry over the first wire with a preset and
    // lists the models in it.
    let activated = activate(
        &test,
        json!({ "activate": ["model-a", "model-b"], "key": "sk-synthetic-test-key" }),
    );
    assert_eq!(activated, json!({ "changed": true }));
    let after = test.read();
    assert_eq!(
        after["activeGlobalModels"],
        json!(["relay/model-a", "relay/model-b"])
    );
    let entry = relay_entry(&after).expect("relay written to the CLI's configuration");
    assert_eq!(entry["baseUrl"], json!("https://chat.relay.example.com/v1"));
    assert_eq!(entry["protocol"], json!("openai-completions"));
    assert_eq!(entry["keySet"], json!(true));
    assert_eq!(entry["models"], json!(["model-a", "model-b"]));
    // The CLI keeps using its own provider and model.
    assert_eq!(after["provider"]["id"], json!("alpha"));
    assert_eq!(after["model"]["id"], json!("alpha-large"));

    // A model pinned to another wire is activated in Lithe only.
    assert_eq!(
        activate(&test, json!({ "activate": ["model-c"] }))["changed"],
        json!(true)
    );
    let after = test.read();
    assert_eq!(
        after["activeGlobalModels"],
        json!(["relay/model-a", "relay/model-b", "relay/model-c"])
    );
    assert_eq!(
        relay_entry(&after).unwrap()["models"],
        json!(["model-a", "model-b"])
    );

    // Activating again changes nothing.
    assert_eq!(
        activate(&test, json!({ "activate": ["model-a"] }))["changed"],
        json!(false)
    );

    // A change the plugin does not make puts the activation back.
    *test.edit.lock().unwrap() = Edit::Ignore;
    assert_eq!(
        test.harness.refused(
            "agentProviders.activateGlobalModels",
            json!({ "agent": AGENT_KEY, "providerId": "relay", "deactivate": ["model-a"] })
        ),
        "agentProviders.editNotApplied"
    );
    *test.edit.lock().unwrap() = Edit::Apply;
    let after = test.read();
    assert_eq!(
        after["activeGlobalModels"],
        json!(["relay/model-a", "relay/model-b", "relay/model-c"])
    );

    // Deactivating every model empties the entry's list and keeps the entry.
    assert_eq!(
        activate(
            &test,
            json!({ "deactivate": ["model-a", "model-b", "model-c"] })
        )["changed"],
        json!(true)
    );
    let after = test.read();
    assert_eq!(after["activeGlobalModels"], json!([]));
    assert_eq!(relay_entry(&after).unwrap()["models"], json!([]));

    // Only Core lists models under a provider.
    assert_eq!(
        test.refused(json!({ "op": "setProviderModels", "id": "relay", "models": [] })),
        "agentProviders.invalidChange"
    );

    // Bad requests are refused without a change.
    for (payload, code) in [
        (
            json!({ "activate": ["missing"] }),
            "agentProviders.unknownModel",
        ),
        (json!({}), "agentProviders.invalidChange"),
        (
            json!({ "activate": ["model-a"], "deactivate": ["model-a"] }),
            "agentProviders.invalidChange",
        ),
        (
            json!({ "activate": ["bad id"] }),
            "agentProviders.invalidChange",
        ),
        (
            json!({ "providerId": "paused", "activate": ["model-p"] }),
            "agentProviders.invalidChange",
        ),
    ] {
        let mut request = json!({ "agent": AGENT_KEY, "providerId": "relay" });
        for (key, value) in payload.as_object().unwrap() {
            request[key.as_str()] = value.clone();
        }
        assert_eq!(
            test.harness
                .refused("agentProviders.activateGlobalModels", request),
            code,
            "{payload}"
        );
    }
    assert_eq!(test.read()["activeGlobalModels"], json!([]));

    // Background requests are refused.
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    assert_eq!(
        test.harness.refused(
            "agentProviders.activateGlobalModels",
            json!({ "agent": AGENT_KEY, "providerId": "relay", "activate": ["model-a"] })
        ),
        "agentLibrary.userActionRequired"
    );
    trace::replace(previous);
}

#[test]
fn activate_global_models_without_provider_models_keeps_the_cli_configuration() {
    let test = activation_test("activate in Lithe only", ALL_OPERATIONS);
    let config_before = fs::read(test.config_file()).unwrap();

    let activated = activate(&test, json!({ "activate": ["model-b", "model-a"] }));
    assert_eq!(activated, json!({ "changed": true }));
    let after = test.read();
    assert_eq!(
        after["activeGlobalModels"],
        json!(["relay/model-b", "relay/model-a"])
    );
    assert!(relay_entry(&after).is_none());
    assert_eq!(fs::read(test.config_file()).unwrap(), config_before);

    // Hiding the agent's own models as a whole keeps the activation.
    let hidden = test.harness.run(
        "agentProviders.showModels",
        json!({ "agent": AGENT_KEY, "hideBuiltin": true }),
    );
    assert_eq!(hidden["changed"], json!(true));
    let after = test.read();
    assert_eq!(after["hideBuiltinModels"], json!(true));
    assert_eq!(
        after["activeGlobalModels"],
        json!(["relay/model-b", "relay/model-a"])
    );

    // A provider the list no longer has can still be deactivated.
    test.harness
        .run("aiProviders.remove", json!({ "id": "relay" }));
    assert_eq!(
        activate(&test, json!({ "deactivate": ["model-a", "model-b"] }))["changed"],
        json!(true)
    );
    assert_eq!(test.read()["activeGlobalModels"], json!([]));

    // The global switches the pickers used to keep are gone.
    assert_eq!(
        test.harness.refused(
            "agentProviders.showModels",
            json!({ "agent": AGENT_KEY, "hideGlobal": ["relay/model-a"] })
        ),
        "agents.invalidPayload"
    );
}

/// `agentProviders.useGlobalModel` for the `relay` provider of
/// [`activation_test`].
fn use_global_model(test: &ProvidersTest, payload: Value) -> Value {
    let mut request = json!({ "agent": AGENT_KEY, "providerId": "relay" });
    for (key, value) in payload.as_object().unwrap() {
        request[key.as_str()] = value.clone();
    }
    test.harness.run("agentProviders.useGlobalModel", request)
}

#[test]
fn a_global_model_the_environment_pins_refuses_before_the_provider_is_written() {
    let mut operations = ALL_OPERATIONS.to_vec();
    operations.push("setProviderModels");
    let test = activation_test("global model pinned", &operations);

    // The CLI's model is one an environment variable sets, so no file Core
    // writes decides it: the selection is refused before the provider is
    // written, which would leave the CLI on the relay with the old model.
    let mut config = sample_config();
    config["env"]["ALPHA_MODEL"] = json!("alpha-default");
    test.write_config(config);
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({ "agent": AGENT_KEY, "providerId": "relay", "modelId": "model-a" })
        ),
        "agentProviders.overridden"
    );
    let after = test.read();
    assert_eq!(after["provider"]["id"], "alpha");
    assert_eq!(after["model"]["id"], "alpha-default");
    assert!(relay_entry(&after).is_none(), "no entry was added");
    assert_eq!(after["activeGlobalModels"], json!([]));

    // The provider in use is one an environment variable sets: the same.
    test.write_config(sample_config());
    let edit = test.edit.clone();
    test.harness
        .link
        .set_answer(move |function, params| match function {
            "providers.read" => providers_read(params).map(|mut answer| {
                answer["models"] = json!([{ "id": "builtin-a", "name": "Built-in A" }]);
                answer["presets"] = json!([{
                    "id": "custom-chat",
                    "name": "Chat Completions",
                    "protocol": "openai-completions",
                    "wire": "chatCompletions",
                    "keyVariable": "RELAY_API_KEY"
                }]);
                answer["provider"] =
                    json!({ "id": "alpha", "source": { "layer": "environment", "variable": "ALPHA_PROVIDER" } });
                answer
            }),
            "providers.edit" => providers_edit(params, *edit.lock().unwrap()),
            other => sample_backend(other, params),
        });
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({ "agent": AGENT_KEY, "providerId": "relay", "modelId": "model-a" })
        ),
        "agentProviders.overridden"
    );
    let after = test.read();
    assert_eq!(after["provider"]["id"], "alpha");
    assert_eq!(after["model"]["id"], "alpha-large");
    assert!(relay_entry(&after).is_none(), "no entry was added");
}

#[test]
fn a_global_model_the_plugin_cannot_reach_is_refused_before_anything_is_written() {
    // A plugin that adds and switches providers but cannot change the model.
    let operations = [
        "addProvider",
        "updateProvider",
        "removeProvider",
        "setProvider",
    ];
    let test = activation_test("global model no setModel", &operations);
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({ "agent": AGENT_KEY, "providerId": "relay", "modelId": "model-a" })
        ),
        "agentProviders.unsupportedOperation"
    );
    let after = test.read();
    assert_eq!(
        after["provider"]["id"], "alpha",
        "the provider did not change"
    );
    assert_eq!(after["model"]["id"], "alpha-large");
    assert!(relay_entry(&after).is_none(), "no entry was added");
    assert_eq!(after["activeGlobalModels"], json!([]));

    // A plugin that changes the model but not the provider in use.
    let operations = [
        "addProvider",
        "updateProvider",
        "removeProvider",
        "setModel",
    ];
    let test = activation_test("global model no setProvider", &operations);
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({ "agent": AGENT_KEY, "providerId": "relay", "modelId": "model-a" })
        ),
        "agentProviders.unsupportedOperation"
    );
    let after = test.read();
    assert_eq!(after["provider"]["id"], "alpha");
    assert_eq!(
        after["model"]["id"], "alpha-large",
        "the model did not change"
    );
    assert!(relay_entry(&after).is_none(), "no entry was added");
    assert_eq!(after["activeGlobalModels"], json!([]));
}

#[test]
fn legacy_global_ids_remain_readable_but_cannot_be_activated() {
    let test = activation_test("legacy global ids", ALL_OPERATIONS);
    let path = test.library.join("ai-providers.json");
    let mut file = read_json(&path);
    let long = "a".repeat(256);
    file["providers"][0]["trialModel"] = json!("t".repeat(129));
    file["providers"][0]["models"][0]["id"] = json!(long);
    fs::write(path, serde_json::to_vec(&file).unwrap()).unwrap();
    let list = test.harness.run("aiProviders.list", json!({}));
    assert_eq!(list["providers"], file["providers"]);
    assert_eq!(
        test.harness.refused(
            "agentProviders.activateGlobalModels",
            json!({"agent": AGENT_KEY, "providerId": "relay", "activate": [long]})
        ),
        "agentProviders.invalidChange"
    );
    test.harness
        .run("aiProviders.remove", json!({"id": "paused"}));
    let mut repaired = list["providers"][0].clone();
    repaired["trialModel"] = json!("short");
    repaired["models"][0]["id"] = json!("short");
    test.harness
        .run("aiProviders.save", json!({"provider": repaired}));
}

#[test]
fn legacy_hidden_globals_do_not_activate_or_erase_builtin_switches() {
    let test = activation_test("legacy switches", ALL_OPERATIONS);
    let path = test.library.join("models.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({"version": 0, "agents": {AGENT_KEY: {
            "hiddenGlobal": ["relay/model-b"], "hidden": ["builtin-a"], "hideBuiltin": true
        }}}))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(test.read()["activeGlobalModels"], json!([]));
    activate(&test, json!({"activate": ["model-a"]}));
    let read = test.read();
    assert_eq!(read["hideBuiltinModels"], true);
    assert_eq!(read["models"][0]["shown"], false);
    assert_eq!(read["activeGlobalModels"], json!(["relay/model-a"]));
    assert!(read_json(&path)["agents"][AGENT_KEY]
        .get("hiddenGlobal")
        .is_none());
}

#[test]
fn shared_endpoints_do_not_merge_cli_entries_but_renames_keep_their_entry() {
    let mut operations = ALL_OPERATIONS.to_vec();
    operations.push("setProviderModels");
    let test = activation_test("distinct global entries", &operations);
    let mut other = test.harness.run("aiProviders.list", json!({}))["providers"][0].clone();
    other["id"] = json!("other");
    test.harness
        .run("aiProviders.save", json!({"provider": other}));
    activate(&test, json!({"activate": ["model-a"], "key": "test-first"}));
    activate(
        &test,
        json!({"providerId": "other", "activate": ["model-b"], "key": "test-second"}),
    );
    let entries = &read_json(&test.config_file())["providers"];
    assert_eq!(entries["relay"]["models"], json!(["model-a"]));
    assert_eq!(entries["relay"]["key"], "test-first");
    assert_eq!(entries["other"]["models"], json!(["model-b"]));
    other["id"] = json!("renamed");
    test.harness.run(
        "aiProviders.save",
        json!({"previousId": "other", "provider": other}),
    );
    use_global_model(
        &test,
        json!({"providerId": "renamed", "modelId": "model-b"}),
    );
    let read = test.read();
    assert_eq!(read["provider"]["id"], "other");
    assert_eq!(read["globalEntries"]["renamed"], "other");
    assert_eq!(
        read["activeGlobalModels"],
        json!(["relay/model-a", "renamed/model-b"])
    );
}

#[test]
fn full_activation_lists_refuse_selection_before_any_write() {
    let mut operations = ALL_OPERATIONS.to_vec();
    operations.push("setProviderModels");
    let test = activation_test("activation capacity", &operations);
    let mut relay = test.harness.run("aiProviders.list", json!({}))["providers"][0].clone();
    let ids: Vec<_> = (0..513).map(|n| format!("model-{n}")).collect();
    relay["models"] = ids.iter().map(|id| json!({"id": id})).collect();
    test.harness
        .run("aiProviders.save", json!({"provider": relay}));
    activate(&test, json!({"activate": &ids[..512]}));
    let path = test.library.join("models.json");
    // An already active selection needs no additional slot.
    use_global_model(&test, json!({"modelId":ids[511]}));
    let before = fs::read(test.config_file()).unwrap();
    let mut state = read_json(&path);
    // Replacing the active switch does not remove the current CLI model.
    assert_eq!(test.harness.refused("agentProviders.activateGlobalModels", json!({
        "agent":AGENT_KEY, "providerId":"relay", "deactivate":[ids[511]], "activate":[ids[512]]
    })), "agentProviders.invalidChange");
    assert_eq!(read_json(&path), state);
    for count in [512, 1024] {
        if count == 1024 {
            state["agents"][AGENT_KEY]["activeGlobal"] =
                (0..1024).map(|n| json!(format!("missing/{n}"))).collect();
            fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();
        }
        for (op, change) in [
            (
                "agentProviders.activateGlobalModels",
                json!({"activate": [ids[512]]}),
            ),
            (
                "agentProviders.useGlobalModel",
                json!({"modelId": ids[512]}),
            ),
        ] {
            let mut request = change;
            request["agent"] = json!(AGENT_KEY);
            request["providerId"] = json!("relay");
            assert_eq!(
                test.harness.refused(op, request),
                "agentProviders.invalidChange"
            );
            assert_eq!(fs::read(test.config_file()).unwrap(), before);
            assert_eq!(read_json(&path), state);
        }
    }
}

#[test]
fn failed_activation_cannot_undo_a_concurrent_selection() {
    use std::sync::mpsc;
    const LIMIT: Duration = Duration::from_secs(5);
    let mut operations = ALL_OPERATIONS.to_vec();
    operations.push("setProviderModels");
    let test = activation_test("activation rollback gate", &operations);
    let (entered, waiting) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let held = Mutex::new(held);
    let first = AtomicBool::new(true);
    test.harness.link.set_answer(move |function, params| match function {
        "providers.read" => providers_read(params).map(|mut answer| {
            answer["presets"] = json!([{"id":"custom-chat", "name":"Chat", "wire":"chatCompletions", "protocol":"chat"}]);
            answer
        }),
        "providers.edit" if first.swap(false, Ordering::SeqCst) => {
            entered.send(()).unwrap();
            held.lock().unwrap().recv_timeout(LIMIT).map_err(|_| failure("plugin.timeout"))?;
            Err(failure("plugin.failed"))
        }
        "providers.edit" => providers_edit(params, Edit::Apply),
        other => sample_backend(other, params),
    });
    let runtime = &test.harness.runtime;
    let gate = runtime.library.activation_lock(AGENT_KEY);
    let run = |command: &'static str, payload: Value| {
        let runtime = runtime.clone();
        let (send, receive) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            trace::replace(trace::Context {
                op: None,
                source: Source::User,
            });
            send.send(runtime.execute(command, payload)).unwrap();
        });
        (worker, receive)
    };
    let (a, failed) = run(
        "agentProviders.activateGlobalModels",
        json!({"agent":AGENT_KEY,"providerId":"relay","activate":["model-a"]}),
    );
    waiting.recv_timeout(LIMIT).unwrap();
    let (b, selected) = run(
        "agentProviders.useGlobalModel",
        json!({"agent":AGENT_KEY,"providerId":"relay","modelId":"model-b"}),
    );
    let deadline = Instant::now() + LIMIT;
    while Arc::strong_count(&gate) < 3 && Instant::now() < deadline {
        std::thread::yield_now();
    }
    let queued = Arc::strong_count(&gate) == 3 && gate.try_lock().is_err();
    release.send(()).unwrap();
    let failure = failed.recv_timeout(LIMIT).unwrap().unwrap_err();
    selected.recv_timeout(LIMIT).unwrap().unwrap();
    a.join().unwrap();
    b.join().unwrap();
    assert!(queued, "selection did not queue behind activation");
    assert_eq!(
        failure.details.as_deref(),
        Some("agentProviders.editFailed")
    );
    let after = test.read();
    assert_eq!(after["activeGlobalModels"], json!(["relay/model-b"]));
    assert_eq!(relay_entry(&after).unwrap()["models"], json!(["model-b"]));
}

#[test]
fn provider_and_model_share_one_checked_staging_file() {
    let test = activation_test("combined selection", ALL_OPERATIONS);
    let request = json!({"op": "setModel", "providerId": "local", "model": "builtin-a"});
    let before = fs::read(test.config_file()).unwrap();
    test.harness
        .link
        .set_answer(|function, params| match function {
            "providers.read" => providers_read(params),
            "providers.edit" if params["change"]["op"] == "setModel" => {
                Err(failure("plugin.failed"))
            }
            "providers.edit" => providers_edit(params, Edit::Apply),
            other => sample_backend(other, params),
        });
    assert_eq!(test.refused(request.clone()), "agentProviders.editFailed");
    assert_eq!(fs::read(test.config_file()).unwrap(), before);
    let test = activation_test("combined selection success", ALL_OPERATIONS);
    assert!(test.apply(request));
    assert_eq!(test.read()["provider"]["id"], "local");
    assert_eq!(test.read()["model"]["id"], "builtin-a");
}

#[test]
fn a_global_model_id_of_128_characters_round_trips() {
    let mut operations = ALL_OPERATIONS.to_vec();
    operations.push("setProviderModels");
    let test = activation_test("global model id length", &operations);
    let longest = "m".repeat(128);
    let provider = json!({
        "id": "relay",
        "name": "Relay",
        "baseUrl": "https://chat.relay.example.com/v1",
        "protocol": "chatCompletions",
        "models": [{ "id": longest }]
    });
    test.harness.run(
        "aiProviders.save",
        json!({ "provider": provider, "previousId": "relay" }),
    );

    // One character more is not a model the agent's configuration holds, so
    // the list refuses it too, before the user can pick it.
    let mut too_long = provider.clone();
    too_long["models"] = json!([{ "id": format!("{longest}m") }]);
    assert_eq!(
        test.harness.refused(
            "aiProviders.save",
            json!({ "provider": too_long, "previousId": "relay" })
        ),
        "aiProviders.invalidProvider"
    );

    // The longest model ID the agent's own configuration holds is selected,
    // written and read back.
    let answer = use_global_model(&test, json!({ "modelId": longest }));
    assert_eq!(answer["changed"], json!(true));
    assert_eq!(answer["modelId"], json!(longest));
    let after = test.read();
    assert_eq!(after["model"]["id"], json!(longest));
    assert_eq!(after["provider"]["id"], json!("relay"));
    assert_eq!(
        after["activeGlobalModels"],
        json!([format!("relay/{longest}")])
    );
    let entry = relay_entry(&after).unwrap();
    assert_eq!(entry["models"], json!([longest]));
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({ "agent": AGENT_KEY, "providerId": "relay", "modelId": format!("{longest}m") })
        ),
        "agentProviders.invalidChange",
        "one character more than the agent holds"
    );
    assert_eq!(test.read()["model"]["id"], json!(longest));
}

#[test]
fn activating_models_updates_a_lithe_kept_providers_switch_list() {
    let mut operations = ALL_OPERATIONS.to_vec();
    operations.push("setProviderModels");
    let test = activation_lithe_test("lithe provider models", &operations);
    use_global_model(&test, json!({"modelId":"model-a"}));
    let read = test.read();
    assert_eq!(read["provider"]["id"], "relay");
    assert_eq!(relay_entry(&read).unwrap()["models"], json!(["model-a"]));
    test.apply(json!({"op":"setModel", "model":"builtin-b"}));
    activate(&test, json!({ "activate": ["model-b"] }));
    let read = test.read();
    assert_eq!(read["model"]["id"], "builtin-b");
    assert_eq!(
        relay_entry(&read).unwrap()["models"],
        json!(["model-a", "model-b"])
    );
    let file = test.library.join("saved-providers.json");
    assert!(read_json(&file)["agents"][AGENT_KEY][0]
        .get("models")
        .is_none());
    let provider = json!({"id":"relay", "name":"Renamed", "baseUrl":"https://chat.relay.example.com/v1", "protocol":"openai-completions"});
    test.apply(json!({"op":"updateProvider", "provider":provider}));
    let edits = test.harness.link.calls_of("providers.edit");
    let updated = &edits.last().unwrap()["change"]["provider"];
    assert_eq!(updated["models"], json!(["model-a", "model-b"]));
    assert_eq!(test.read()["model"]["id"], "builtin-b");
    let mut forged = provider;
    forged["models"] = json!(["injected"]);
    assert_eq!(
        test.refused(json!({"op":"updateProvider", "provider":forged})),
        "agentProviders.invalidChange"
    );
    test.apply(json!({"op":"setProvider", "id":"official"}));
    let before = fs::read(&file).unwrap();
    activate(&test, json!({"deactivate":["model-a"]}));
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(
        relay_entry(&test.read()).unwrap()["models"],
        json!(["model-b"])
    );
    test.apply(json!({"op":"setProvider", "id":"relay"}));
    assert_eq!(
        relay_entry(&test.read()).unwrap()["models"],
        json!(["model-b"])
    );
}

#[test]
fn lithe_switch_list_must_be_confirmed_by_the_active_endpoint() {
    let mut ops = ALL_OPERATIONS.to_vec();
    ops.push("setProviderModels");
    let test = activation_lithe_test("lithe projection failure", &ops);
    *test.edit.lock().unwrap() = Edit::Wrong;
    let before = fs::read(test.config_file()).unwrap();
    assert_eq!(
        test.harness.refused(
            "agentProviders.useGlobalModel",
            json!({"agent":AGENT_KEY,"providerId":"relay","modelId":"model-a"})
        ),
        "agentProviders.editNotApplied"
    );
    assert_eq!(fs::read(test.config_file()).unwrap(), before);
    assert!(relay_entry(&test.read()).is_none());
    *test.edit.lock().unwrap() = Edit::Apply;
    use_global_model(&test, json!({"modelId":"model-a"}));
    *test.edit.lock().unwrap() = Edit::Wrong;
    let before = fs::read(test.config_file()).unwrap();
    assert_eq!(
        test.harness.refused(
            "agentProviders.activateGlobalModels",
            json!({"agent":AGENT_KEY,"providerId":"relay","activate":["model-b"]})
        ),
        "agentProviders.editNotApplied"
    );
    assert_eq!(fs::read(test.config_file()).unwrap(), before);
    assert_eq!(test.read()["activeGlobalModels"], json!(["relay/model-a"]));
}

#[test]
fn lithe_projection_ignores_legacy_cache_and_follows_wire_and_rename() {
    let mut ops = ALL_OPERATIONS.to_vec();
    ops.push("setProviderModels");
    let test = activation_lithe_test("lithe derived projection", &ops);
    use_global_model(&test, json!({"modelId":"model-c"}));
    test.apply(json!({"op":"setProvider", "id":"official"}));
    let file = test.library.join("saved-providers.json");
    let mut legacy = read_json(&file);
    legacy["agents"][AGENT_KEY][0]["models"] = json!(["stale"]);
    fs::write(&file, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let mut renamed = test.harness.run("aiProviders.list", json!({}))["providers"][0].clone();
    renamed["id"] = json!("renamed");
    test.harness.run(
        "aiProviders.save",
        json!({"previousId":"relay","provider":renamed}),
    );
    activate(
        &test,
        json!({"providerId":"renamed","activate":["model-a"]}),
    );
    assert_eq!(
        relay_entry(&test.read()).unwrap()["models"],
        json!(["model-c", "model-a"])
    );
    test.apply(json!({"op":"setModel","providerId":"relay","model":"builtin-a"}));
    let read = test.read();
    assert_eq!(read["model"]["id"], "builtin-a");
    assert_eq!(
        relay_entry(&read).unwrap()["models"],
        json!(["model-c", "model-a"])
    );
    assert_eq!(
        read["activeGlobalModels"],
        json!(["renamed/model-c", "renamed/model-a"])
    );
    assert_eq!(read_json(&file), legacy);
    activate(
        &test,
        json!({"providerId":"renamed","deactivate":["model-c","model-a"]}),
    );
    assert_eq!(relay_entry(&test.read()).unwrap()["models"], json!([]));
    assert_eq!(test.read()["model"]["id"], "builtin-a");
}
