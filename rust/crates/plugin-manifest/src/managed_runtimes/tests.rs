//! Deterministic contract checks for runtime selection and resolver answers.
//! Native download, archive and filesystem evidence belong to host tests.

use super::*;

fn fixture() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/managed-runtimes.json"
    )))
    .unwrap()
}

fn downloads() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../shared/plugins/contract/v1/fixtures/toolchains/tool-downloads.plugin.json"
    )))
    .unwrap()
}

#[test]
fn tool_downloads_are_optional_isolated_and_bound_to_review() {
    let manifest = downloads();
    let result = plan(manifest.clone());
    let offers = result["plan"]["toolDownloads"].as_array().unwrap();
    assert_eq!(offers.len(), 2);
    assert_ne!(offers[0]["cacheKey"], offers[1]["cacheKey"]);
    assert_eq!(result["plan"]["dependencies"].as_array().unwrap().len(), 1);
    let mut request = json!({"manifest":manifest,"platform":fixture()["platform"],"confirmedDownload":offers[1]["approval"]});
    let check = |request: &Value| managed_runtime_plan_command(request.clone()).unwrap();
    assert_eq!(
        check(&request)["plan"],
        json!({"dependencies":[], "download":offers[1]})
    );
    request["observedVersion"] = json!("1.0");
    assert_eq!(
        check(&request)["error"]["code"],
        "plugin.managedRuntime.invalidResolution"
    );
    request["observedVersion"] = json!("2.0");
    assert_eq!(check(&request)["status"], "ok");
    request["manifest"]["version"] = json!("1.0.1");
    assert_eq!(
        check(&request)["error"]["code"],
        "plugin.managedRuntime.unavailable"
    );
    request["platform"]["os"] = json!("windows");
    assert_eq!(check(&request)["status"], "rejected");
    let other =
        managed_runtime_plan_command(json!({"manifest":manifest,"platform":request["platform"]}))
            .unwrap();
    assert_eq!(other["status"], "ok");
    assert!(other["plan"].get("toolDownloads").is_none());
    let answer = managed_runtime_resolution_command(json!({"manifest":manifest,"platform":fixture()["platform"],"result":{"runtimes":[],"missing":["server"]}})).unwrap();
    assert_eq!(answer["status"], "ok");
}

#[test]
fn same_version_distributions_have_independent_approvals_and_caches() {
    let mut manifest = downloads();
    manifest["managedRuntimes"]["toolDownloads"][0]["version"] = json!("2.0");
    let result = plan(manifest.clone());
    let offers = result["plan"]["toolDownloads"].as_array().unwrap();
    assert_eq!(offers.len(), 2);
    assert_ne!(offers[0]["approval"], offers[1]["approval"]);
    assert_ne!(offers[0]["cacheKey"], offers[1]["cacheKey"]);
    for offer in offers {
        let checked = managed_runtime_plan_command(json!({
            "manifest": manifest, "platform": fixture()["platform"],
            "confirmedDownload": offer["approval"], "observedVersion": "2.0"
        }))
        .unwrap();
        assert_eq!(&checked["plan"]["download"], offer);
    }
    manifest["managedRuntimes"]["toolDownloads"][0]["artifacts"][0]["sha256"] =
        offers[1]["sha256"].clone();
    assert_eq!(plan(manifest)["status"], "rejected");
}

#[test]
fn download_labels_group_choices_without_changing_cache_identity() {
    let unlabeled = plan(downloads());
    let mut manifest = downloads();
    let offers = manifest["managedRuntimes"]["toolDownloads"]
        .as_array_mut()
        .unwrap();
    let template = offers[0].clone();
    offers.clear();
    for (id, vendor, release, version, digest) in [
        ("beta-8", Some("beta"), Some("8"), "8.0", "a"),
        ("alpha-25", Some("Alpha"), Some("25"), "25.0.1", "b"),
        ("beta-25", Some("beta"), Some("25"), "25.0.2", "c"),
        ("plain", None, None, "11.0", "d"),
    ] {
        let mut offer = template.clone();
        offer["id"] = json!(id);
        offer["version"] = json!(version);
        offer["artifacts"][0]["sha256"] = json!(digest.repeat(64));
        if let (Some(vendor), Some(release)) = (vendor, release) {
            offer["vendor"] = json!(vendor);
            offer["release"] = json!(release);
        }
        offers.push(offer);
    }
    let result = plan(manifest.clone());
    assert_eq!(
        result["plan"]["toolDownloadReleases"],
        json!([
            {"tool":"fixture-runtime","release":"25","downloads":["alpha-25","beta-25"]},
            {"tool":"fixture-runtime","release":"11.0","downloads":["plain"]},
            {"tool":"fixture-runtime","release":"8","downloads":["beta-8"]},
        ])
    );
    let plain = result["plan"]["toolDownloads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|offer| offer["id"] == "plain")
        .unwrap();
    assert_eq!(
        (&plain["vendor"], &plain["release"]),
        (&json!("plain"), &json!("11.0"))
    );

    // Naming a distribution must not orphan a home installed before the label existed.
    let first = &unlabeled["plan"]["toolDownloads"][0];
    let mut named = downloads();
    named["managedRuntimes"]["toolDownloads"][0]["vendor"] = json!("Example");
    named["managedRuntimes"]["toolDownloads"][0]["release"] = json!("1");
    let relabeled = plan(named.clone());
    assert_eq!(
        relabeled["plan"]["toolDownloads"][0]["cacheKey"],
        first["cacheKey"]
    );
    let checked = managed_runtime_plan_command(json!({
        "manifest": named, "platform": fixture()["platform"],
        "confirmedDownload": relabeled["plan"]["toolDownloads"][0]["approval"]
    }))
    .unwrap();
    assert_eq!(checked["plan"]["download"]["vendor"], "Example");
}

#[test]
fn refuses_labels_outside_tool_downloads_and_unbounded_labels() {
    let mut manifest = downloads();
    manifest["managedRuntimes"]["dependencies"][0]["vendor"] = json!("Example");
    assert_eq!(plan(manifest)["status"], "rejected");
    for (field, value) in [
        ("vendor", json!("")),
        ("release", json!(" 25")),
        ("vendor", json!("x".repeat(65))),
    ] {
        let mut manifest = downloads();
        manifest["managedRuntimes"]["toolDownloads"][0][field] = value;
        assert_eq!(plan(manifest)["status"], "rejected", "{field}");
    }
}

/// A label the plugin leaves out is simply absent, so the offer keeps the ID
/// and version defaults. A written `null` is a manifest error, as in the
/// schema: reading it as an absent label would let a label pass on a required
/// dependency and let a download fall back to the version silently.
#[test]
fn omitted_labels_default_while_written_nulls_are_refused() {
    let offered = plan(downloads());
    assert_eq!(offered["status"], "ok", "{offered}");
    for offer in offered["plan"]["toolDownloads"].as_array().unwrap() {
        let (id, version) = (&offer["id"], &offer["version"]);
        assert_eq!((&offer["vendor"], &offer["release"]), (id, version));
    }
    for group in ["dependencies", "toolDownloads"] {
        for field in ["vendor", "release"] {
            let mut manifest = downloads();
            manifest["managedRuntimes"][group][0][field] = json!(null);
            let refused = plan(manifest);
            assert_eq!(refused["status"], "rejected", "{group}.{field}: {refused}");
            assert_eq!(
                refused["error"]["code"], "plugin.manifest.invalid",
                "{group}.{field}: {refused}"
            );
        }
    }
}

#[test]
fn release_lines_compare_in_natural_order() {
    use std::cmp::Ordering::*;
    for (left, right, order) in [
        ("8", "11", Less),
        ("25", "11", Greater),
        ("017", "17", Equal),
        ("1.10", "1.9", Greater),
        ("21-ea", "21", Greater),
        ("", "1", Less),
    ] {
        assert_eq!(compare_release(left, right), order, "{left} {right}");
    }
}

#[test]
fn refuses_ambiguous_unbound_and_unsafe_downloads() {
    for (path, value) in [
        ("/id", json!("server")),
        ("/id", json!("release-2")),
        ("/tool", json!(null)),
        ("/tool", json!("unknown")),
        ("/artifacts/0/executable", json!("../escape")),
        ("/artifacts/0/sha256", json!("bad")),
        ("/artifacts/0/url", json!("http://example.invalid/archive")),
    ] {
        let mut manifest = downloads();
        *manifest["managedRuntimes"]["toolDownloads"][0]
            .pointer_mut(path)
            .unwrap() = value;
        assert_eq!(plan(manifest)["status"], "rejected", "{path}");
    }
    let mut manifest = downloads();
    manifest["managedRuntimes"]["dependencies"][0] =
        fixture()["manifest"]["managedRuntimes"]["dependencies"][0].clone();
    assert_eq!(plan(manifest)["status"], "rejected");
}

fn plan(manifest: Value) -> Value {
    managed_runtime_plan_command(json!({"manifest": manifest, "platform": fixture()["platform"]}))
        .unwrap()
}

fn resolution(result: Value, os: &str) -> Value {
    managed_runtime_resolution_command(json!({
        "manifest": fixture()["manifest"],
        "platform": {"os": os, "arch": "x86_64"},
        "result": result
    }))
    .unwrap()
}

#[test]
fn selects_exact_artifacts_and_normalizes_defaults() {
    let result = plan(fixture()["manifest"].clone());
    assert_eq!(result["status"], "ok", "{result}");
    let dependencies = result["plan"]["dependencies"].as_array().unwrap();
    assert_eq!(dependencies.len(), 2);
    assert_eq!(dependencies[0]["os"], "linux");
    assert_eq!(dependencies[0]["sha256"], "a".repeat(64));
    assert_eq!(dependencies[0]["home"], "");
    assert_eq!(dependencies[0]["tool"], "fixture-runtime");
    assert_eq!(dependencies[1]["id"], "server");
    assert_eq!(dependencies[1]["executable"], "");
    assert_eq!(result["plan"]["resolve"]["timeoutMilliseconds"], 30_000);
    assert!(dependencies[0]["cacheKey"]
        .as_str()
        .unwrap()
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(dependencies[0]["cacheKey"].as_str().unwrap().len(), 64);
}

#[test]
fn plugin_updates_and_declaration_order_preserve_cache_identity() {
    let mut manifest = fixture()["manifest"].clone();
    let original = plan(manifest.clone());
    manifest["version"] = json!("2.0.0");
    manifest["managedRuntimes"]["dependencies"]
        .as_array_mut()
        .unwrap()
        .reverse();
    for dependency in manifest["managedRuntimes"]["dependencies"]
        .as_array_mut()
        .unwrap()
    {
        dependency["artifacts"].as_array_mut().unwrap().reverse();
    }
    assert_eq!(plan(manifest)["plan"], original["plan"]);
}

#[test]
fn upstream_identity_digest_target_and_layout_change_cache_identity() {
    let manifest = fixture()["manifest"].clone();
    let original = plan(manifest.clone())["plan"]["dependencies"][0]["cacheKey"].clone();
    for (pointer, value) in [
        ("/managedRuntimes/dependencies/0/version", json!("26.0.0")),
        (
            "/managedRuntimes/dependencies/0/artifacts/1/sha256",
            json!("d".repeat(64)),
        ),
        (
            "/managedRuntimes/dependencies/0/artifacts/1/home",
            json!("Contents/Home"),
        ),
        (
            "/managedRuntimes/dependencies/0/artifacts/1/url",
            json!("https://example.invalid/rebuilt.tar.gz"),
        ),
    ] {
        let mut changed = manifest.clone();
        if pointer.ends_with("/home") {
            changed["managedRuntimes"]["dependencies"][0]["artifacts"][1]["home"] = value;
        } else {
            *changed.pointer_mut(pointer).unwrap() = value;
        }
        let result = plan(changed);
        assert_eq!(result["status"], "ok", "{pointer}: {result}");
        assert_ne!(result["plan"]["dependencies"][0]["cacheKey"], original);
    }
    let windows = managed_runtime_plan_command(json!({
        "manifest": manifest, "platform": {"os": "windows", "arch": "x86_64"}
    }))
    .unwrap();
    assert_ne!(windows["plan"]["dependencies"][0]["cacheKey"], original);
}

#[test]
fn absent_capability_preserves_old_manifests_and_old_hosts_refuse_new_ones() {
    let mut manifest = fixture()["manifest"].clone();
    let rejected = validate_command(json!({
        "manifest": manifest,
        "hostCapabilities": {"backend": [0], "toolDefinitions": [0]}
    }))
    .unwrap();
    assert_eq!(rejected["error"]["code"], "plugin.api.unsupported");
    assert_eq!(rejected["error"]["field"], "requires.managedRuntimes");
    manifest.as_object_mut().unwrap().remove("managedRuntimes");
    manifest["requires"]
        .as_object_mut()
        .unwrap()
        .remove("managedRuntimes");
    manifest["permissions"] = json!(["backend.launch"]);
    manifest["activationEvents"] = json!(["onWorkspaceOpen"]);
    assert_eq!(plan(manifest)["plan"], json!({"dependencies": []}));
}

#[test]
fn declarations_require_approval_and_self_contained_resolver() {
    for (pointer, value) in [
        ("/permissions", json!(["backend.launch"])),
        (
            "/backend/launch",
            json!({"kind":"systemCommand", "commands":["resolver"]}),
        ),
        ("/managedRuntimes/resolve/function", json!("")),
        ("/managedRuntimes/resolve/timeoutMilliseconds", json!(0)),
    ] {
        let mut manifest = fixture()["manifest"].clone();
        if pointer.ends_with("timeoutMilliseconds") {
            manifest["managedRuntimes"]["resolve"]["timeoutMilliseconds"] = value;
        } else {
            *manifest.pointer_mut(pointer).unwrap() = value;
        }
        assert_eq!(plan(manifest)["status"], "rejected", "{pointer}");
    }
}

#[test]
fn rejects_unsafe_archives_and_ambiguous_dependency_bindings() {
    for (field, value) in [
        ("url", json!("http://example.invalid/runtime.zip")),
        (
            "url",
            json!("https://user:password@example.invalid/runtime.zip"),
        ),
        ("url", json!("https://example.invalid/runtime.zip#fragment")),
        ("sha256", json!("abc")),
        ("archive", json!("exe")),
        ("stripPrefix", json!("../root")),
        ("home", json!("C:/outside")),
        ("home", json!("/outside")),
        ("executable", json!("bin\\runtime")),
        ("executable", json!("")),
    ] {
        let mut manifest = fixture()["manifest"].clone();
        manifest["managedRuntimes"]["dependencies"][0]["artifacts"][1][field] = value;
        assert_eq!(
            plan(manifest)["error"]["code"],
            "plugin.manifest.invalid",
            "{field}"
        );
    }
    let mut manifest = fixture()["manifest"].clone();
    manifest["managedRuntimes"]["dependencies"][1]["id"] = json!("engine");
    assert_eq!(plan(manifest)["status"], "rejected");
    let mut manifest = fixture()["manifest"].clone();
    manifest["managedRuntimes"]["dependencies"][0]["tool"] = json!("undeclared");
    assert_eq!(plan(manifest)["status"], "rejected");
}

#[test]
fn unsupported_platform_is_an_explicit_unavailable_outcome() {
    for platform in [
        json!({"os":"linux", "arch":"arm64"}),
        json!({"os":"freebsd", "arch":"x86_64"}),
    ] {
        let result = managed_runtime_plan_command(
            json!({"manifest":fixture()["manifest"], "platform":platform}),
        )
        .unwrap();
        assert_eq!(result["error"]["code"], "plugin.managedRuntime.unavailable");
    }
}

#[test]
fn resolver_partitions_are_complete_and_use_native_absolute_homes() {
    let fixture = fixture();
    for (key, os) in [("resolution", "linux"), ("windowsResolution", "windows")] {
        let result = resolution(fixture[key].clone(), os);
        assert_eq!(result["status"], "ok", "{result}");
        assert_eq!(result["resolution"], fixture[key]);
    }
    for result in [
        json!({"runtimes":[], "missing":["engine"]}),
        json!({"runtimes":[], "missing":["engine", "engine"]}),
        json!({"runtimes":[], "missing":["engine", "other"]}),
        json!({"runtimes":[{"id":"engine", "home":"relative", "version":"25"}], "missing":["server"]}),
        json!({"runtimes":[{"id":"engine", "home":"/opt/../runtime", "version":"25"}], "missing":["server"]}),
        json!({"runtimes":[{"id":"engine", "home":"/opt/runtime", "version":""}], "missing":["server"]}),
        json!({"runtimes":[], "missing":["engine", "server"], "executable":"/arbitrary"}),
    ] {
        assert_eq!(
            resolution(result, "linux")["error"]["code"],
            "plugin.managedRuntime.invalidResolution"
        );
    }
    assert_eq!(
        resolution(fixture["windowsResolution"].clone(), "linux")["status"],
        "rejected"
    );
    assert_eq!(
        resolution(fixture["resolution"].clone(), "windows")["status"],
        "rejected"
    );
}

#[test]
fn review_programs_include_every_origin_digest_and_resolver() {
    let manifest = fixture()["manifest"].clone();
    let programs = validate_manifest_value(manifest.clone())
        .unwrap()
        .programs();
    let runtimes: Vec<&Value> = programs
        .iter()
        .filter(|program| program["kind"] == "managedRuntime")
        .collect();
    assert_eq!(runtimes.len(), 2);
    assert_eq!(
        runtimes[0]["dependency"]["artifacts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        runtimes[0]["resolve"]["function"],
        "fixture.resolveRuntimes"
    );
    let mut changed = manifest;
    changed["managedRuntimes"]["resolve"]["function"] = json!("fixture.newResolver");
    assert_ne!(
        validate_manifest_value(changed).unwrap().programs(),
        programs
    );
}

#[test]
fn mirrors_require_version_1_preserve_cache_key_and_reject_invalid_urls() {
    let base_manifest = fixture()["manifest"].clone();
    let base_plan = plan(base_manifest.clone());
    assert_eq!(base_plan["status"], "ok", "{base_plan}");
    let base_cache_key = base_plan["plan"]["dependencies"][0]["cacheKey"]
        .as_str()
        .unwrap()
        .to_string();

    // Declaring mirrors with managedRuntimes: 0 is rejected.
    let mut v0_with_mirrors = base_manifest.clone();
    v0_with_mirrors["managedRuntimes"]["dependencies"][0]["artifacts"][0]["mirrors"] =
        json!(["https://mirror.example.org/engine.tar.gz"]);
    assert_eq!(plan(v0_with_mirrors)["status"], "rejected");

    // With managedRuntimes: 1, mirrors appear in the plan without changing cacheKey.
    let mut v1 = base_manifest.clone();
    v1["requires"]["managedRuntimes"] = json!(1);
    let linux_index = v1["managedRuntimes"]["dependencies"][0]["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .position(|artifact| artifact["os"] == "linux")
        .unwrap();
    v1["managedRuntimes"]["dependencies"][0]["artifacts"][linux_index]["mirrors"] = json!([
        "https://mirror1.example.org/engine.tar.gz",
        "https://mirror2.example.org/engine.tar.gz"
    ]);
    let v1_plan = plan(v1.clone());
    assert_eq!(v1_plan["status"], "ok", "{v1_plan}");
    assert_eq!(
        v1_plan["plan"]["dependencies"][0]["cacheKey"].as_str(),
        Some(base_cache_key.as_str())
    );
    assert_eq!(
        v1_plan["plan"]["dependencies"][0]["mirrors"],
        json!([
            "https://mirror1.example.org/engine.tar.gz",
            "https://mirror2.example.org/engine.tar.gz"
        ])
    );

    // Non-HTTPS, credentials, duplicates, or >8 mirrors are rejected.
    let primary = v1["managedRuntimes"]["dependencies"][0]["artifacts"][linux_index]["url"]
        .as_str()
        .unwrap()
        .to_string();
    for bad in [
        json!(["http://mirror.example.org/engine.tar.gz"]),
        json!(["https://user:pass@mirror.example.org/engine.tar.gz"]),
        json!(["https://mirror.example.org/engine.tar.gz#frag"]),
        json!([primary]),
        json!([
            "https://mirror.example.org/engine.tar.gz",
            "https://mirror.example.org/engine.tar.gz"
        ]),
        json!([
            "https://m1.example.org/e",
            "https://m2.example.org/e",
            "https://m3.example.org/e",
            "https://m4.example.org/e",
            "https://m5.example.org/e",
            "https://m6.example.org/e",
            "https://m7.example.org/e",
            "https://m8.example.org/e",
            "https://m9.example.org/e"
        ]),
    ] {
        let mut invalid_manifest = v1.clone();
        invalid_manifest["managedRuntimes"]["dependencies"][0]["artifacts"][linux_index]
            ["mirrors"] = bad;
        assert_eq!(plan(invalid_manifest)["status"], "rejected");
    }
}
