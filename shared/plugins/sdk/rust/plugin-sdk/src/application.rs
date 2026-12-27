//! Replies for application pickers and planners in API-29.
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// A main entry and optional other text fields to suggest together.
#[derive(Debug, Clone, Serialize)]
pub struct ApplicationTarget {
    /// Primary text in the chooser.
    pub title: String,
    /// Optional source path or module distinguishing otherwise similar choices.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Include the field named by `launcher.targets.field`.
    pub values: BTreeMap<String, String>,
}

/// The response to the picker function. The host filters and displays it.
pub fn application_targets(targets: &[ApplicationTarget]) -> Value {
    json!({"targets":targets})
}

/// Arguments before the user's program arguments, with optional run/start temporary files.
pub fn application_launch(arguments: &[String], temporary_files: &[Value]) -> Value {
    let mut answer = json!({"arguments":arguments});
    if !temporary_files.is_empty() {
        answer["temporaryFiles"] = json!(temporary_files);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arrays_survive_empty_choices_and_arguments() {
        assert_eq!(application_targets(&[]), json!({"targets":[]}));
        assert_eq!(application_launch(&[], &[]), json!({"arguments":[]}));
        let files = [json!({"name":"args","contents":"demo.App"})];
        assert_eq!(
            application_launch(&["two words".into()], &files),
            json!({"arguments":["two words"],"temporaryFiles":files})
        );
    }
}
