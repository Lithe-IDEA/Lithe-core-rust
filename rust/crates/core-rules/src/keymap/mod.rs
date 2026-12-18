//! Keymap rules: binding grammar and conflicts, `when` contexts, saved schemes and the modifier
//! gesture recognizer that runs on every native key event.

mod bindings;
mod context;
mod modifier_gesture;
mod presets;
mod schemes;
mod workbench;

pub use bindings::{analyze_conflicts_json, ANALYZE_CONFLICTS};
pub use context::{evaluate_context_json, parse_context_json, EVALUATE_CONTEXT, PARSE_CONTEXT};
pub use modifier_gesture::{
    modifier_gesture_step, modifier_gesture_step_json, GestureEvent, GestureState, GestureStep,
    MODIFIER_GESTURE_STEP, THRESHOLD_SECONDS,
};
pub use schemes::{reduce_schemes_json, REDUCE_SCHEMES};
pub use workbench::{workbench_actions_json, WORKBENCH_ACTIONS};

#[cfg(test)]
mod workbench_tests {
    use serde_json::json;

    #[test]
    fn workbench_shortcuts_preserve_navigation_defaults_and_gate_debug_controls() {
        for platform in ["macos", "windows", "linux"] {
            let result =
                crate::execute("keymap.workbenchActions", json!({"platform": platform})).unwrap();
            let primary = if platform == "macos" { "meta" } else { "ctrl" };
            let implementation = if platform == "macos" {
                "alt+meta+b"
            } else {
                "ctrl+alt+b"
            };
            assert_eq!(
                result["defaults"]["navigate.declaration"],
                json!([format!("{primary}+b"), "f12"])
            );
            assert_eq!(
                result["defaults"]["navigate.implementation"],
                json!([implementation])
            );
            assert_eq!(
                result["defaults"]["navigate.back"],
                json!(["ctrl+alt+left"])
            );
            assert_eq!(
                result["ideaActions"]["GotoImplementation"],
                "navigate.implementation"
            );
            assert_eq!(result["ideaActions"]["StepOver"], "debug.stepOver");
            assert_eq!(result["enabledDebugActions"], json!([]));
        }
        for (state, resumed, expected) in [
            (
                "paused",
                false,
                json!([
                    "debug.continue",
                    "debug.stepInto",
                    "debug.stepOut",
                    "debug.stepOver",
                    "debug.stop"
                ]),
            ),
            ("paused", true, json!(["debug.continue", "debug.stop"])),
            ("running", false, json!(["debug.pause", "debug.stop"])),
            ("launching", false, json!(["debug.stop"])),
        ] {
            let result = crate::execute("keymap.workbenchActions", json!({"platform":"macos", "debug":{"active":true,"state":state,"threadResumed":resumed}})).unwrap();
            assert_eq!(result["enabledDebugActions"], expected);
        }
    }
}
