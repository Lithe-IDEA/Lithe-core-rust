//! The provider presets a plugin lists in its read answer: shown as the
//! plugin gives them, checked by Core, and added with an ordinary
//! `addProvider`. Core has none of its own.

use super::*;

fn presets() -> Value {
    json!([
        {
            "id": "vendor", "name": "Vendor", "description": "The models' own maker.",
            "kind": "vendor", "baseUrl": "https://api.vendor.example.test/v1",
            "protocol": "responses", "wire": "responses", "model": "vendor-large", "keyVariable": "VENDOR_API_KEY",
            "headerNames": ["X-Vendor-Project"], "keysUrl": "https://vendor.example.test/keys"
        },
        {
            "id": "on-device", "name": "On-device server", "kind": "local",
            "baseUrl": "http://127.0.0.1:11434/v1", "protocol": "chat", "wire": "chatCompletions", "keyOptional": true
        },
        { "id": "own", "name": "Your own endpoint", "protocol": "chat" }
    ])
}

/// [`providers_read`] with `presets` added to its answer.
fn listing(test: &ProvidersTest, presets: Value) {
    test.harness
        .link
        .set_answer(move |function, params| match function {
            "providers.read" => providers_read(params).map(|mut answer| {
                answer["presets"] = presets.clone();
                answer
            }),
            "providers.edit" => providers_edit(params, Edit::Apply),
            other => sample_backend(other, params),
        });
}

#[test]
fn presets_are_shown_as_listed_and_added_as_providers() {
    let test = ProvidersTest::new("providers presets", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    assert_eq!(
        test.read()["presets"],
        json!([]),
        "without a list from the plugin there is none"
    );

    listing(&test, presets());
    let agent = test.read();
    assert!(agent.get("readError").is_none(), "{agent}");
    assert_eq!(agent["presets"], presets());

    let vendor = json!({
        "id": "vendor", "name": "Vendor", "baseUrl": "https://api.vendor.example.test/v1",
        "protocol": "responses", "keyVariable": "VENDOR_API_KEY"
    });
    assert!(test.apply(json!({ "op": "addProvider", "provider": vendor })));
    let change = &test.harness.link.calls_of("providers.edit")[0]["change"];
    assert_eq!(
        change,
        &json!({ "op": "addProvider", "provider": vendor }),
        "a provider from a preset is an ordinary addProvider"
    );
    let providers = test.read()["providers"].clone();
    assert!(providers
        .as_array()
        .unwrap()
        .iter()
        .any(|provider| provider["id"] == "vendor"));
}

#[test]
fn presets_follow_the_limits() {
    let test = ProvidersTest::new("providers preset rules", PROVIDER_GRANTS, ALL_OPERATIONS);
    let invalid = json!("agentProviders.invalidSnapshot");
    let preset = |extra: Value| {
        let mut row = json!({ "id": "vendor", "name": "Vendor" });
        for (key, value) in extra.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        snapshot(json!({ "presets": [row] }))
    };
    for (case, answer) in [
        (
            "too many presets",
            snapshot(json!({ "presets": (0..129)
                .map(|i| json!({ "id": format!("p{i}"), "name": "P" }))
                .collect::<Vec<_>>() })),
        ),
        (
            "a repeated ID",
            snapshot(
                json!({ "presets": [{ "id": "vendor", "name": "A" }, { "id": "vendor", "name": "B" }] }),
            ),
        ),
        ("an ID with a space", preset(json!({ "id": "a vendor" }))),
        ("a long name", preset(json!({ "name": "a".repeat(129) }))),
        (
            "an endpoint with a query",
            preset(json!({ "baseUrl": "https://api.vendor.example.test/v1?key=secret" })),
        ),
        (
            "an endpoint of another scheme",
            preset(json!({ "baseUrl": "file:///etc/vendor" })),
        ),
        (
            "a keys page of another scheme",
            preset(json!({ "keysUrl": "javascript:alert(1)" })),
        ),
        (
            "a protocol of two words",
            preset(json!({ "protocol": "two words" })),
        ),
        ("an empty model", preset(json!({ "model": "" }))),
        (
            "a key value as a variable",
            preset(json!({ "keyVariable": "sk-vendor-secret" })),
        ),
        (
            "a header the HTTP client sets",
            preset(json!({ "headerNames": ["Host"] })),
        ),
        (
            "a header name twice, case ignored",
            preset(json!({ "headerNames": ["X-Team", "x-team"] })),
        ),
        (
            "too many header names",
            preset(
                json!({ "headerNames": (0..17).map(|i| format!("X-H{i}")).collect::<Vec<_>>() }),
            ),
        ),
        ("another kind", preset(json!({ "kind": "gateway" }))),
        (
            "an unsupported wire protocol",
            preset(json!({ "wire": "systemOne" })),
        ),
        ("a key value", preset(json!({ "apiKey": "vendor-secret" }))),
    ] {
        assert_eq!(test.read_error(answer), invalid, "{case}");
    }

    let mut manifest = providers_manifest(&["addProvider", "setProvider"]);
    manifest["agents"][0]["configuration"]["providers"]["listKeptBy"] = json!("lithe");
    let lithe = ProvidersTest::with_manifest("providers preset lithe", PROVIDER_GRANTS, manifest);
    assert_eq!(
        lithe.read_error(preset(json!({ "keyVariable": "VENDOR_API_KEY" }))),
        invalid,
        "where Lithe keeps the list, a preset names no key variable"
    );
    *lithe.answer.lock().unwrap() = Some(preset(
        json!({ "baseUrl": "https://api.vendor.example.test" }),
    ));
    let agent = lithe.read();
    assert!(agent.get("readError").is_none(), "{agent}");
    assert_eq!(agent["presets"][0]["id"], "vendor");
}
