//! Host-owned child processes of an API-29 standalone test runner.

use serde_json::{Map, Value};

/// Bind a `run/start` request to this invocation's `runID`. Use a fresh
/// request for each rerun. The host owns cancellation and console delivery.
pub fn test_process(run_id: &str, mut start: Map<String, Value>) -> Value {
    start.insert("testRunID".to_owned(), Value::String(run_id.to_owned()));
    Value::Object(start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn binds_only_the_current_invocation() {
        let start = json!({"label": "example", "testRunID": "previous"});
        let request = test_process("current", start.as_object().unwrap().clone());
        assert_eq!(request, json!({"label": "example", "testRunID": "current"}));
        assert_eq!(start["testRunID"], "previous");
    }
}
