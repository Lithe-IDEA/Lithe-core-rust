//! End-to-end check of the official Rust plugin SDK (`sdk/rust`) against Rust
//! Core, with the plugin backend scenario in `plugin_sdk/backend.rs`.
//!
//! The sample is installed the way a plugin ships: `plugin.json`, the
//! backend executable at its packaged path, and the web page that calls it.
//! It runs only when `LITHE_PLUGIN_SDK_RUST_SAMPLE` names the built
//! `sample-backend` executable; `shared/plugins/scripts/sdk-e2e.mjs` sets it.

mod plugin_sdk;

#[test]
fn the_rust_sdk_queries_the_workspace_from_ready() {
    let Some(executable) = std::env::var_os("LITHE_PLUGIN_SDK_RUST_SAMPLE") else {
        return;
    };
    plugin_sdk::ready::run("rust", &executable.to_string_lossy(), &[]);
}

#[test]
fn the_rust_sdk_proposes_new_workspace_items() {
    let Some(executable) = std::env::var_os("LITHE_PLUGIN_SDK_RUST_SAMPLE") else {
        return;
    };
    plugin_sdk::new_items::run("rust", &executable.to_string_lossy(), &[]);
}

#[test]
fn the_rust_sdk_reads_initialize_locale_when_set_or_omitted() {
    let Some(executable) = std::env::var_os("LITHE_PLUGIN_SDK_RUST_SAMPLE") else {
        return;
    };
    plugin_sdk::locale::run("rust", &executable.to_string_lossy(), &[], true);
}

#[test]
fn the_rust_sdk_opens_and_serves_channels_through_core() {
    let Some(executable) = std::env::var_os("LITHE_PLUGIN_SDK_RUST_SAMPLE") else {
        return;
    };
    plugin_sdk::channels::run("rust", &executable.to_string_lossy(), &[]);
}

#[test]
fn the_rust_sdk_registers_and_answers_color_decorations() {
    let Some(executable) = std::env::var_os("LITHE_PLUGIN_SDK_RUST_SAMPLE") else {
        return;
    };
    plugin_sdk::colors::run("rust", &executable.to_string_lossy(), &[]);
}

#[test]
fn the_rust_sdk_toolchain_provider_negotiates_and_answers_through_core() {
    let Some(executable) = std::env::var_os("LITHE_PLUGIN_SDK_RUST_SAMPLE") else {
        return;
    };
    plugin_sdk::toolchains::run(&executable.to_string_lossy());
}

#[test]
fn the_rust_sdk_import_provider_reads_a_selected_source_through_core() {
    let Some(executable) = std::env::var_os("LITHE_PLUGIN_SDK_RUST_SAMPLE") else {
        return;
    };
    plugin_sdk::keymap::run("rust-keymap", &executable.to_string_lossy(), &[]);
}

#[test]
fn the_rust_sdk_sample_backend_serves_functions_and_host_services() {
    let Some(executable) = std::env::var_os("LITHE_PLUGIN_SDK_RUST_SAMPLE") else {
        eprintln!("skipped: set LITHE_PLUGIN_SDK_RUST_SAMPLE to run the Rust SDK end-to-end check");
        return;
    };
    let sample = |file: &str| {
        (
            file.to_string(),
            plugin_sdk::repository_path(&format!("sdk/rust/examples/sample-backend/{file}")),
        )
    };
    let files = [
        sample("plugin.json"),
        sample("ui/index.html"),
        sample("ui/main.js"),
        sample("ui/style.css"),
        ("bin/sample-backend".to_string(), executable.into()),
    ];
    let files: Vec<_> = files
        .iter()
        .map(|(destination, source)| (destination.as_str(), source.clone()))
        .collect();
    let package = plugin_sdk::TemporaryPackage::new("rust", &files);
    plugin_sdk::backend::run_backend_scenario(&package.root);
}
