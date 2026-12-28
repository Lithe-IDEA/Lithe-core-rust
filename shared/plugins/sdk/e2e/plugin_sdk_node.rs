//! End-to-end check of the official Node.js plugin SDK (`sdk/node`) against
//! Rust Core; the scenario is shared with the Java SDK in `plugin_sdk/mod.rs`.
//! The VCS scenario is in `plugin_sdk/vcs.rs`. Both run only when
//! `LITHE_PLUGIN_SDK_NODE` names a Node.js 20.3 or newer executable;
//! `shared/plugins/scripts/sdk-e2e.mjs` sets it.

mod plugin_sdk;

#[test]
fn the_node_sdk_queries_the_workspace_from_ready() {
    let Some(node) = plugin_sdk::node_from_environment("Node ready hook") else {
        return;
    };
    let script = plugin_sdk::repository_path("sdk/node/examples/sample-build/backend/main.mjs");
    // Node's command-line resolver cannot use Windows extended-length paths.
    // The existing URI adapter gives it the equivalent ordinary native path.
    let uri = lithe_document_uri::DocumentPathPlatform::Auto
        .document_uri(&script.to_string_lossy())
        .expect("sample URI");
    let script = lithe_document_uri::file_path_from_uri(&uri);
    plugin_sdk::ready::run("node", &node, &[script]);
}

#[test]
fn the_node_sdk_proposes_new_workspace_items() {
    let Some(node) = plugin_sdk::node_from_environment("Node new item proposals") else {
        return;
    };
    let script = plugin_sdk::repository_path("sdk/node/examples/sample-build/backend/main.mjs");
    // Node's command-line resolver cannot use Windows extended-length paths.
    // The existing URI adapter gives it the equivalent ordinary native path.
    let uri = lithe_document_uri::DocumentPathPlatform::Auto
        .document_uri(&script.to_string_lossy())
        .expect("sample URI");
    let script = lithe_document_uri::file_path_from_uri(&uri);
    plugin_sdk::new_items::run("node", &node, &[script]);
}

#[test]
fn the_node_sdk_reads_initialize_locale_when_set_or_omitted() {
    let Some(node) = plugin_sdk::node_from_environment("Node locale fixture") else {
        return;
    };
    let script = plugin_sdk::repository_path("sdk/node/examples/sample-build/backend/main.mjs");
    let uri = lithe_document_uri::DocumentPathPlatform::Auto
        .document_uri(&script.to_string_lossy())
        .expect("sample URI");
    let script = lithe_document_uri::file_path_from_uri(&uri);
    plugin_sdk::locale::run("node", &node, &[script], false);
}

#[test]
fn the_node_sdk_opens_and_serves_channels_through_core() {
    let Some(node) = plugin_sdk::node_from_environment("Node channels") else {
        return;
    };
    let script = plugin_sdk::repository_path("sdk/node/examples/sample-build/backend/main.mjs");
    // Node's command-line resolver cannot use Windows extended-length paths.
    // The existing URI adapter gives it the equivalent ordinary native path.
    let uri = lithe_document_uri::DocumentPathPlatform::Auto
        .document_uri(&script.to_string_lossy())
        .expect("sample URI");
    let script = lithe_document_uri::file_path_from_uri(&uri);
    plugin_sdk::channels::run("node", &node, &[script]);
}

#[test]
fn the_node_sdk_registers_and_answers_color_decorations() {
    let Some(node) = plugin_sdk::node_from_environment("Node color providers") else {
        return;
    };
    let script = plugin_sdk::repository_path("sdk/node/examples/sample-build/backend/main.mjs");
    // Node's command-line resolver cannot use Windows extended-length paths.
    // The existing URI adapter gives it the equivalent ordinary native path.
    let uri = lithe_document_uri::DocumentPathPlatform::Auto
        .document_uri(&script.to_string_lossy())
        .expect("sample URI");
    let script = lithe_document_uri::file_path_from_uri(&uri);
    plugin_sdk::colors::run("node", &node, &[script]);
}

#[test]
fn the_node_sdk_import_provider_reads_a_selected_source_through_core() {
    let Some(node) = plugin_sdk::node_from_environment("the Node keymap provider") else {
        return;
    };
    let script = plugin_sdk::repository_path("sdk/node/examples/sample-build/backend/main.mjs");
    plugin_sdk::keymap::run(
        "node-keymap",
        &node,
        &[script.to_string_lossy().into_owned()],
    );
}

#[test]
fn the_node_sdk_sample_backend_serves_build_requests_and_plugin_functions() {
    let Some(node) = plugin_sdk::node_from_environment("the Node.js SDK end-to-end check") else {
        return;
    };
    plugin_sdk::run_sample_scenario(&plugin_sdk::Sample {
        tool: "node",
        runtime: node.clone(),
        package: plugin_sdk::repository_path("sdk/node/examples/sample-build"),
        node,
    });
}

#[test]
fn the_node_sdk_sample_vcs_provider_answers_every_operation() {
    let Some(node) = plugin_sdk::node_from_environment("the Node.js SDK VCS end-to-end check")
    else {
        return;
    };
    plugin_sdk::vcs::run_vcs_scenario(&node);
}
