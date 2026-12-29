//! A view function is a plugin function whose params are a view event.
mod common;

use common::Host;
use lithe_plugin_sdk::view::{Patch, ScopedViewResult, ViewEventKind, ViewResult, ViewSurface};
use lithe_plugin_sdk::{Backend, FunctionError};
use serde_json::json;

fn params(event: &str) -> serde_json::Value {
    json!({
        "event": event,
        "instance": "i1",
        "surface": { "toolWindowID": "dev.example.explorer" },
        "language": "zh-Hans",
        "settings": { "effective": {}, "draft": {} },
        "node": "refresh",
    })
}

#[test]
fn a_scoped_view_requires_explicit_release_on_each_successful_tool_window_close() {
    let mut backend = Backend::new("test-backend");
    backend
        .scoped_view("explorer.draw", |event, _| match event.instance.as_str() {
            "busy" => Ok(ScopedViewResult::Keep(ViewResult::Unchanged)),
            "failed" => Err(FunctionError::internal("cleanup failed")),
            "drawing" => Ok(ScopedViewResult::Keep(ViewResult::View(vec![]))),
            _ => Ok(ScopedViewResult::ReleaseBackend),
        })
        .unwrap();
    let mut host = Host::start(backend);
    host.initialize(json!([0]));
    host.invoke(1, "explorer.draw", params("refresh"));
    assert_eq!(host.answer(1).0["result"], json!({}));
    host.invoke(2, "explorer.draw", params("close"));
    assert_eq!(host.answer(2).0["result"], json!({"releaseBackend":true}));
    let mut region = params("close");
    region["surface"] = json!({"settingRegionID":"editor"});
    host.invoke(3, "explorer.draw", region);
    assert_eq!(host.answer(3).0["result"], json!({}));
    let mut busy = params("close");
    busy["instance"] = json!("busy");
    host.invoke(4, "explorer.draw", busy);
    assert_eq!(host.answer(4).0["result"], json!({}));
    let mut failed = params("close");
    failed["instance"] = json!("failed");
    host.invoke(5, "explorer.draw", failed);
    let answer = host.answer(5).0;
    assert_eq!(answer["error"]["code"], -32603);
    assert!(answer.get("result").is_none());
    let mut drawing = params("open");
    drawing["instance"] = json!("drawing");
    host.invoke(6, "explorer.draw", drawing);
    assert_eq!(host.answer(6).0["result"], json!({"view":[]}));
    assert_eq!(host.close(), 1);
}

#[test]
fn a_view_function_answers_views_patches_and_nothing() {
    let mut backend = Backend::new("test-backend");
    backend
        .view("explorer.draw", |event, _context| {
            assert_eq!(
                event.surface,
                ViewSurface::ToolWindow("dev.example.explorer".into())
            );
            Ok(match event.kind {
                ViewEventKind::Open => {
                    ViewResult::View(vec![json!({ "type": "label", "text": event.language })])
                }
                ViewEventKind::Click => ViewResult::Patches(vec![Patch::set(
                    event.node.as_deref().unwrap_or_default(),
                    json!({ "enabled": false }),
                )]),
                _ => ViewResult::Unchanged,
            })
        })
        .unwrap();
    let mut host = Host::start(backend);
    let answer = host.initialize(json!([0]));
    assert_eq!(
        answer["capabilities"]["experimental"]["litheFunctions"]["functions"],
        json!([{ "id": "explorer.draw" }])
    );

    host.invoke(1, "explorer.draw", params("open"));
    assert_eq!(
        host.answer(1).0["result"],
        json!({ "view": [{ "type": "label", "text": "zh-Hans" }] })
    );
    host.invoke(2, "explorer.draw", params("click"));
    assert_eq!(
        host.answer(2).0["result"],
        json!({ "patches": [{ "op": "set", "id": "refresh", "fields": { "enabled": false } }] })
    );
    host.invoke(3, "explorer.draw", params("close"));
    assert_eq!(host.answer(3).0["result"], json!({}));
    // Params that are not a view event never reach the handler.
    host.invoke(4, "explorer.draw", json!({ "event": "open" }));
    assert_eq!(host.answer(4).0["error"]["code"], -32603);
    assert_eq!(host.close(), 1);
}
