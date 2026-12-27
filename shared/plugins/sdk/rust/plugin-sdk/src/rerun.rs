//! Arguments for the `rerun` member of an API-23 `run/start` request.

use serde_json::{json, Map, Value};

/// Prepare a single-mode rerun or a temporary Run/Debug pair. For a debug
/// start, `data` is the debug invocation. The alternate is always the other
/// mode. The host validates the function ID and both size limits.
pub fn rerun(
    function: &str,
    data: Map<String, Value>,
    alternate_data: Option<Map<String, Value>>,
) -> Value {
    let mut value = json!({"function": function, "data": data});
    if let Some(other) = alternate_data {
        value["alternateData"] = Value::Object(other);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_and_empty_alternate_arguments_are_distinct() {
        let data = Map::from_iter([("debug".into(), Value::Bool(true))]);
        let single = rerun("app.run", data.clone(), None);
        assert_eq!(single, json!({"function":"app.run", "data":{"debug":true}}));
        let pair = rerun("app.run", data, Some(Map::new()));
        assert_eq!(
            pair,
            json!({"function":"app.run","data":{"debug":true},"alternateData":{}})
        );
    }
}
