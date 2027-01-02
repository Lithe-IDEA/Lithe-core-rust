//! Bound requests for existing workspace resources before forwarding to the UI.
//! The native owner rechecks live workspace, trust and operation identity.

use super::*;

fn plain(text: &str) -> bool {
    text.len() <= 4096 && !text.chars().any(char::is_control)
}

fn tokens(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items.len() <= 256
            && items
                .iter()
                .all(|item| item.as_str().is_some_and(|s| !s.is_empty() && plain(s)))
    })
}

fn valid(key: &str, value: &Value) -> bool {
    let in_range = |low, high| value.as_u64().is_some_and(|n| (low..=high).contains(&n));
    match key {
        "waitMilliseconds" => in_range(0, 5000),
        "limit" => in_range(1, 100),
        "offset" => in_range(0, i32::MAX as u64),
        "line" | "column" => in_range(1, i32::MAX as u64),
        "tailLines" => in_range(1, 4000),
        "userArguments" => tokens(value),
        "value" => {
            value.is_null()
                || value.is_boolean()
                || value.as_str().is_some_and(plain)
                || tokens(value)
        }
        _ => value.as_str().is_some_and(|s| {
            !s.trim().is_empty()
                && plain(s)
                && match key {
                    "path" => {
                        !s.contains([':', '\\'])
                            && !lithe_platform::paths::invalid_entry_path(
                                s,
                                lithe_platform::Platform::HOST,
                            )
                    }
                    "section" => matches!(
                        s,
                        "summary"
                            | "projects"
                            | "targets"
                            | "modelTasks"
                            | "declaredTasks"
                            | "options"
                    ),
                    "severity" => matches!(s, "all" | "error" | "warning" | "information" | "hint"),
                    "level" => matches!(s, "error" | "warning" | "errorOrWarning"),
                    "query" => s.chars().count() <= 128,
                    "contains" => s.chars().count() <= 256,
                    _ => true,
                }
        }),
    }
}

/// Validate a closed set of options per action. Target IDs resolve only in
/// existing host state and never specify an executable, root or raw RPC.
pub(super) fn check_params(method: &str, params: &Value) -> Result<(), HostRequestRefusal> {
    let invalid = || HostRequestRefusal {
        rpc_code: -32602,
        code: codes::HOST_INVALID_PARAMS,
        message: "Invalid workspace service parameters.",
        details: None,
    };
    let fields = params.as_object().ok_or_else(invalid)?;
    if !fields.get("context").is_some_and(is_context_reference) {
        return Err(invalid());
    }
    let known: &[&str] = match method {
        "lithe/host/diagnostics/read" => &["operationID", "path", "severity", "limit"],
        "lithe/host/diagnostics/checkDocument" => &["path", "waitMilliseconds", "limit"],
        "lithe/host/symbols/query" => &["kind", "path", "line", "column", "query", "limit"],
        "lithe/host/build/inspect" => &["instanceID", "projectID", "section", "offset", "limit"],
        "lithe/host/build/reload" => &["instanceID"],
        "lithe/host/build/setOption" => &["instanceID", "optionID", "value"],
        "lithe/host/build/execute" => &[
            "instanceID",
            "taskID",
            "projectID",
            "targetID",
            "modelTaskID",
            "userArguments",
            "waitMilliseconds",
        ],
        "lithe/host/run/listConfigurations" | "lithe/host/operations/list" => &[],
        "lithe/host/run/startConfiguration" => &["configurationID", "waitMilliseconds"],
        "lithe/host/run/restartOperation" => &["operationID", "waitMilliseconds"],
        "lithe/host/operations/stop" => &["operationID"],
        "lithe/host/operations/readOutput" => {
            &["operationID", "cursor", "level", "contains", "tailLines"]
        }
        _ => return Err(invalid()),
    };
    // Check unknown options against the method's full field set first so
    // mode-incompatible known fields report invalidParams instead of
    // unsupportedOption.
    for key in fields.keys() {
        if key != "context" && !known.contains(&key.as_str()) {
            return Err(HostRequestRefusal {
                rpc_code: host_rpc_code(codes::HOST_UNSUPPORTED_OPTION),
                code: codes::HOST_UNSUPPORTED_OPTION,
                message: "Unsupported workspace service option.",
                details: Some(json!({"option":key})),
            });
        }
    }
    let (required, optional): (&[&str], &[&str]) = match method {
        "lithe/host/diagnostics/read" => (&[], &["operationID", "path", "severity", "limit"]),
        "lithe/host/diagnostics/checkDocument" => (&["path"], &["waitMilliseconds", "limit"]),
        "lithe/host/symbols/query" => match params["kind"].as_str() {
            Some("definition" | "references") => (&["kind", "path", "line", "column"], &["limit"]),
            Some("document") => (&["kind", "path"], &["limit"]),
            Some("workspace") => (&["kind", "query"], &["limit"]),
            _ => return Err(invalid()),
        },
        "lithe/host/build/inspect" => {
            let section = params["section"].as_str().unwrap_or("summary");
            if (section != "summary" && !fields.contains_key("instanceID"))
                || (fields.contains_key("projectID")
                    && !matches!(section, "projects" | "targets" | "modelTasks"))
            {
                return Err(invalid());
            }
            (
                &[],
                &["instanceID", "projectID", "section", "offset", "limit"],
            )
        }
        "lithe/host/build/reload" => (&["instanceID"], &[]),
        "lithe/host/build/setOption" => (&["instanceID", "optionID", "value"], &[]),
        "lithe/host/build/execute" => {
            match (
                fields.contains_key("taskID"),
                fields.contains_key("modelTaskID"),
            ) {
                (true, false) => (
                    &["instanceID", "taskID"],
                    &["projectID", "targetID", "userArguments", "waitMilliseconds"],
                ),
                (false, true) => (
                    &["instanceID", "modelTaskID"],
                    &["projectID", "userArguments", "waitMilliseconds"],
                ),
                _ => return Err(invalid()),
            }
        }
        "lithe/host/run/listConfigurations" | "lithe/host/operations/list" => (&[], &[]),
        "lithe/host/run/startConfiguration" => (&["configurationID"], &["waitMilliseconds"]),
        "lithe/host/run/restartOperation" => (&["operationID"], &["waitMilliseconds"]),
        "lithe/host/operations/stop" => (&["operationID"], &[]),
        "lithe/host/operations/readOutput" if fields.contains_key("cursor") => {
            (&["operationID", "cursor"], &[])
        }
        "lithe/host/operations/readOutput" => {
            (&["operationID"], &["level", "contains", "tailLines"])
        }
        _ => return Err(invalid()),
    };
    if !required.iter().all(|key| fields.contains_key(*key)) {
        return Err(invalid());
    }
    for (key, value) in fields {
        if key == "context" {
            continue;
        }
        if (!required.contains(&key.as_str()) && !optional.contains(&key.as_str()))
            || !valid(key, value)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_declared_method_grant_admits_a_workspace_request() {
        let examples: Vec<Value> = serde_json::from_str(include_str!(
            "../../../../shared/plugins/contract/v1/fixtures/backend/workspace-services.json"
        ))
        .unwrap();
        assert_eq!(
            examples.len(),
            HOST_METHODS
                .iter()
                .filter(|m| m.params == HostParams::WorkspaceService)
                .count()
        );
        for example in examples {
            let method = example["method"].as_str().unwrap();
            let permission = example["permission"].as_str().unwrap();
            let params = &example["params"];
            assert!(HOST_PERMISSIONS.contains(&permission));
            assert!(methods_for_permission(permission).contains(&method));
            let service = HOST_METHODS
                .iter()
                .find(|m| m.method == method)
                .unwrap()
                .service;
            let bad = BTreeSet::from([
                "workspace".to_owned(),
                service.to_owned(),
                "lithe/host/run/start".to_owned(),
            ]);
            assert_eq!(
                host_request(method, Some(params), Some(0), &bad)
                    .unwrap_err()
                    .code,
                codes::HOST_PERMISSION_DENIED
            );
            let granted = BTreeSet::from([method.to_owned()]);
            assert_eq!(
                host_request(method, Some(params), Some(0), &granted).unwrap(),
                HostRoute::Forward(service)
            );
            let mut extra = params.clone();
            extra["command"] = json!("unexpected");
            assert_eq!(
                check_params(method, &extra).unwrap_err().code,
                codes::HOST_UNSUPPORTED_OPTION
            );
            extra["context"]["generation"] = json!(0);
            assert_eq!(
                check_params(method, &extra).unwrap_err().code,
                codes::HOST_INVALID_PARAMS
            );
        }
    }

    #[test]
    fn scoped_queries_reject_ambiguous_targets_and_unbounded_waits() {
        for (method, mut params) in [
            (
                "diagnostics/checkDocument",
                json!({"path":"a","waitMilliseconds":5001}),
            ),
            ("diagnostics/read", json!({"path":"../outside"})),
            ("diagnostics/read", json!({"path":"C:/outside"})),
            ("diagnostics/read", json!({"limit":0})),
            ("diagnostics/read", json!({"operationID":"   "})),
            ("diagnostics/read", json!({"operationID":"op\n1"})),
            (
                "symbols/query",
                json!({"kind":"references","line":0,"column":1,"path":"a"}),
            ),
            (
                "symbols/query",
                json!({"kind":"workspace","query":"q","path":"a"}),
            ),
            ("symbols/query", json!({"kind":"document","path":"a//b"})),
            (
                "symbols/query",
                json!({"kind":"document","path":"a","line":1}),
            ),
            (
                "symbols/query",
                json!({"kind":"definition","path":"a","line":1,"column":1,"query":"q"}),
            ),
            ("build/inspect", json!({"section":"targets"})),
            ("build/execute", json!({"instanceID":"i"})),
            (
                "build/execute",
                json!({"instanceID":"i","taskID":"t","modelTaskID":"m"}),
            ),
            (
                "build/execute",
                json!({"instanceID":"i","modelTaskID":"m","targetID":"tgt"}),
            ),
            (
                "build/execute",
                json!({"instanceID":"i","taskID":"t","userArguments":["a\nb"]}),
            ),
            (
                "operations/readOutput",
                json!({"operationID":"id","cursor":"cursor","level":"error"}),
            ),
            (
                "operations/readOutput",
                json!({"operationID":"id","cursor":"cursor","tailLines":1}),
            ),
        ] {
            params["context"] = json!({"contextID":"ctx","generation":1});
            assert_eq!(
                check_params(&format!("lithe/host/{method}"), &params)
                    .unwrap_err()
                    .code,
                codes::HOST_INVALID_PARAMS,
                "{method} {params}"
            );
        }
    }

    #[test]
    fn model_task_execution_and_unknown_options_keep_distinct_error_codes() {
        let context = json!({"contextID":"ctx","generation":1});
        let model_task = json!({
            "context": context,
            "instanceID": "i",
            "modelTaskID": "m",
            "projectID": "p",
            "waitMilliseconds": 5
        });
        assert!(check_params("lithe/host/build/execute", &model_task).is_ok());

        let operation_diagnostics = json!({
            "context": context,
            "operationID": "ide-build-abcdef123456-1",
            "path": "src/App.java",
            "severity": "error",
            "limit": 20
        });
        assert!(check_params("lithe/host/diagnostics/read", &operation_diagnostics).is_ok());

        for (method, mut params) in [
            ("build/execute", json!({"instanceID":"i","modelTaskID":"m"})),
            ("symbols/query", json!({"kind":"workspace","query":"q"})),
            (
                "operations/readOutput",
                json!({"operationID":"id","cursor":"cursor"}),
            ),
            ("build/inspect", json!({"section":"targets"})),
        ] {
            params["context"] = context.clone();
            params["command"] = json!("unexpected");
            let refusal = check_params(&format!("lithe/host/{method}"), &params).unwrap_err();
            assert_eq!(
                refusal.code,
                codes::HOST_UNSUPPORTED_OPTION,
                "{method} {params}"
            );
            assert_eq!(refusal.details, Some(json!({"option": "command"})));
        }
    }
}
