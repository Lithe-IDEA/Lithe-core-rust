//! Checks the CLI launch and open-target contract that native hosts replay.

use lithe_core_rules::execute;
use serde_json::{json, Value};

const FIXTURE: &str = include_str!("../../../fixtures/application/cli-v1.json");

/// Every launch case states only the flags it sets; an absent flag must be false,
/// so the hosts' hand-off and new-window decisions stay identical to Core's. A
/// case that states `path` or `pluginID` checks the opened path or linked plugin;
/// one without `pluginID` must carry no link.
#[test]
fn shared_launch_plans_and_targets_match() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(fixture["version"], 1);
    for case in fixture["launch"].as_array().unwrap() {
        let plan = execute("application.cli.planLaunch", json!({"args": case["args"]})).unwrap();
        assert_eq!(plan["action"], case["action"], "{}", case["args"]);
        for flag in ["detach", "newWindow", "handOff"] {
            let expected = case[flag].as_bool().unwrap_or(false);
            assert_eq!(plan[flag], expected, "{flag} for {}", case["args"]);
        }
        if let Some(path) = case.get("path") {
            assert_eq!(&plan["path"], path, "path for {}", case["args"]);
        }
        match case.get("pluginID") {
            Some(id) => assert_eq!(&plan["link"]["pluginID"], id, "{}", case["args"]),
            None => assert!(plan.get("link").is_none(), "{}", case["args"]),
        }
    }
    for case in fixture["targets"].as_array().unwrap() {
        let target = execute("application.cli.openTarget", json!({"kind": case["kind"]})).unwrap();
        assert_eq!(target["mode"], case["mode"], "{}", case["kind"]);
        assert_eq!(target["plugins"], case["plugins"], "{}", case["kind"]);
        for command in case["commands"].as_array().into_iter().flatten() {
            assert!(
                target["commands"].as_array().unwrap().contains(command),
                "{command} allowed for {}",
                case["kind"]
            );
        }
    }
}
