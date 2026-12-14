//! Lithe's global model provider list (`aiProviders.*`).

use super::*;
use base64::Engine as _;
use lithe_diagnostics::core_events::capture;
use lithe_request_context::{trace, Source};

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
    harness.run(
        "aiProviders.setIcon",
        json!({ "id": "beta", "data": base64::engine::general_purpose::STANDARD.encode(PNG_HEADER) }),
    );
    let beta_icon = harness
        .dir
        .path()
        .join("library/ai-provider-icons/beta.png");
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
