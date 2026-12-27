use crate::execute_json;
use serde_json::{json, Value};

fn execute(command: &str, payload: Value) -> Value {
    serde_json::from_str(&execute_json(
        &json!({"id": "github-test", "command": command, "payload": payload}).to_string(),
    ))
    .expect("GitHub Core response should be JSON")
}

#[test]
fn issue_plans_validate_number_pagination_and_body() {
    let plan = |operation: &str, number: u64, page: u64, size: u64, body: &str| {
        execute(
            "github.requestPlan",
            json!({"operation":operation,"repository":{"owner":"octo","name":"fixture"},
                "pullNumber":number,"page":page,"perPage":size,"body":body}),
        )
    };
    for (operation, method, suffix) in [
        ("getIssue", "GET", ""),
        ("listIssueComments", "GET", "/comments"),
        ("createIssueComment", "POST", "/comments"),
    ] {
        let result = plan(operation, 7, 2, 100, "Confirmed");
        let data = &result["data"];
        assert_eq!(data["host"], "api", "{result}");
        assert_eq!(data["requiresAuthentication"], true);
        assert_eq!(data["method"], method);
        assert_eq!(
            data["path"],
            format!("/repos/octo/fixture/issues/7{suffix}")
        );
        if operation == "listIssueComments" {
            assert_eq!(data["query"], json!({"page":"2","per_page":"100"}));
        } else {
            assert_eq!(data["query"], json!({}));
        }
        if method == "POST" {
            let body: Value = serde_json::from_str(data["body"].as_str().unwrap()).unwrap();
            assert_eq!(body, json!({"body":"Confirmed"}));
        } else {
            assert!(data["body"].is_null());
        }
        assert_eq!(plan(operation, 0, 1, 30, "ok")["ok"], false);
    }
    let defaults = execute(
        "github.requestPlan",
        json!({"operation":"listIssueComments","pullNumber":7,
            "repository":{"owner":"octo","name":"fixture"}}),
    );
    assert_eq!(
        defaults["data"]["query"],
        json!({"page":"1","per_page":"30"})
    );
    for (page, size) in [(0, 30), (1, 0), (1, 101)] {
        assert_eq!(plan("listIssueComments", 7, page, size, "")["ok"], false);
    }
    assert_eq!(plan("createIssueComment", 7, 1, 30, "  ")["ok"], false);
}

#[test]
fn issue_detail_rejects_pulls_and_comments_match_pr_responses() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../fixtures/github/issue-v1.json")).unwrap();
    let normalize = |operation: &str, status: u16, body: &Value| {
        execute(
            "github.normalizeResponse",
            json!({"operation":operation,"status":status,"body":body.to_string()}),
        )
    };
    let mut issue = fixture["issue"].clone();
    assert_eq!(
        normalize("getIssue", 200, &issue)["data"],
        fixture["expected"]
    );
    issue["body"] = Value::Null;
    assert_eq!(normalize("getIssue", 200, &issue)["data"]["body"], "");
    issue["pull_request"] = json!({"url":"pulls/7"});
    assert_eq!(normalize("getIssue", 200, &issue)["ok"], false);

    let comments = &fixture["comments"];
    let list = normalize("listIssueComments", 200, comments);
    assert_eq!(list["data"][0]["id"], 8);
    assert_eq!(list, normalize("listPullRequestComments", 200, comments));
    let created = normalize("createIssueComment", 201, &comments[0]);
    assert_eq!(created["data"]["id"], 9);
    assert_eq!(
        created,
        normalize("createPullRequestComment", 201, &comments[0])
    );
}

#[test]
fn inbox_plans_use_only_fixed_authenticated_queries() {
    for operation in ["listRepositoryInbox", "pullRequestReviewHistory"] {
        let request = json!({"operation": operation, "repository": {"owner":"octo", "name":"fixture"},
            "pullNumber":7, "body":"not a query", "query":"ignored"});
        let result = execute("github.requestPlan", request.clone());
        let plan = &result["data"];
        assert_eq!(plan["host"], "api", "{result}");
        assert_eq!(plan["method"], "POST");
        assert_eq!(plan["path"], "/graphql");
        assert_eq!(plan["requiresAuthentication"], true);
        assert_eq!(plan["query"], json!({}));
        let body: Value = serde_json::from_str(plan["body"].as_str().unwrap()).unwrap();
        let query = body["query"].as_str().unwrap();
        assert!(query.contains("viewer") && query.contains("headRefOid"));
        assert!(
            !query.contains("fixture")
                && !query.contains("ignored")
                && !query.contains("not a query")
        );
        if operation == "listRepositoryInbox" {
            for field in [
                "assignees(first: 10) { pageInfo { hasNextPage } nodes { login } }",
                "labels(first: 20) { pageInfo { hasNextPage } nodes { name } }",
            ] {
                assert_eq!(query.matches(field).count(), 2);
            }
            assert!(query.contains("requestedReviewer { ... on User { login } }"));
        }
        let mut variables = json!({"owner":"octo", "name":"fixture"});
        if operation == "pullRequestReviewHistory" {
            variables["number"] = json!(7);
            for number in [0, 2147483648_u64] {
                let mut invalid = request.clone();
                invalid["pullNumber"] = json!(number);
                assert_eq!(execute("github.requestPlan", invalid)["ok"], false);
            }
        }
        assert_eq!(body["variables"], variables);
        assert_eq!(
            execute("github.requestPlan", json!({"operation":operation}))["ok"],
            false
        );
    }
}

fn normalize_inbox(operation: &str, body: Value) -> Value {
    execute(
        "github.normalizeResponse",
        json!({"operation":operation,"status":200,"body":body.to_string()}),
    )
}

#[test]
fn inbox_and_history_use_only_the_viewers_submitted_reviews() {
    let mine = json!({"author":{"login":"ME"},"submittedAt":"2026-01-02T00:00:00Z",
        "state":"COMMENTED","commit":{"oid":"abc"},"body":"mine"});
    for (reviewed, requested, head, status) in [
        (false, false, "abc", "none"),
        (false, true, "abc", "reviewRequested"),
        (true, false, "abc", "reviewed"),
        (true, false, "def", "updatedSinceReview"),
        (true, true, "abc", "reReviewRequested"),
        (true, true, "def", "reReviewRequested"),
    ] {
        let mut reviews = vec![
            json!({"author":{"login":"other"},"state":"APPROVED",
            "submittedAt":"2026-01-03T00:00:00Z","commit":{"oid":"def"}}),
            json!({"author":{"login":"me"},"state":"PENDING","submittedAt":null}),
        ];
        if reviewed {
            reviews.push(mine.clone());
        }
        let login = if requested { "Me" } else { "other" };
        let pr = json!({"number":1,"title":"PR","url":"pr","updatedAt":"2026-01-01T00:00:00Z",
            "author":{"login":"other"},"headRefOid":head,"reviews":{"nodes":reviews},
            "reviewRequests":{"nodes":[{"requestedReviewer":{"login":login}},{"requestedReviewer":{}}]}});
        let body = json!({"data":{"viewer":{"login":"me"},"repository":{
            "pullRequest":pr,"pullRequests":{"nodes":[pr]},"issues":{"nodes":[{
                "number":2,"title":"issue","url":"i","updatedAt":"2026-01-02T00:00:00Z",
                "assignees":{"nodes":[{"login":"ME"}]}}]}}}});
        let inbox = normalize_inbox("listRepositoryInbox", body.clone());
        let items = &inbox["data"];
        assert_eq!(items[0]["kind"], "issue", "{inbox}");
        assert_eq!(items[0]["assignedToViewer"], true);
        assert_eq!(items[1]["kind"], "pullRequest");
        assert_eq!(items[1]["author"]["login"], "other");
        assert_eq!(items[1]["reviewStatus"], status);
        let history = normalize_inbox("pullRequestReviewHistory", body);
        let data = &history["data"];
        assert_eq!(data["reviewStatus"], status, "{history}");
        assert_eq!(
            data["reviews"].as_array().unwrap().len(),
            usize::from(reviewed)
        );
        if reviewed {
            assert_eq!(data["reviews"][0]["body"], "mine");
        }
    }
}

#[test]
fn inbox_filters_preserve_names_and_scope_partial_to_truncated_entries() {
    let pr = json!({"number":1,"title":"PR","url":"p","updatedAt":"2026-01-02",
        "assignees":{"nodes":[{"login":"alice"}]},"labels":{"nodes":[{"name":"needs work"}]},
        "headRefOid":"abc","reviews":{"nodes":[]},"reviewRequests":{"nodes":[
            {"requestedReviewer":{"login":"Bob"}},{"requestedReviewer":{}},
            {"requestedReviewer":null},{"requestedReviewer":{"login":"ME"}}]}});
    let issue = json!({"number":2,"title":"Issue","url":"i","updatedAt":"2026-01-01",
        "assignees":{"nodes":[{"login":"me"}]},"labels":{"nodes":[{"name":"bug"}]}});
    for (index, key) in ["pullRequests", "issues"].iter().enumerate() {
        for field in ["labels", "assignees"] {
            let mut body = json!({"data":{"viewer":{"login":"me"},"repository":{
                "pullRequests":{"nodes":[pr]},"issues":{"nodes":[issue]}}}});
            body["data"]["repository"][*key]["nodes"][0][field]["pageInfo"] =
                json!({"hasNextPage":true});
            let result = normalize_inbox("listRepositoryInbox", body);
            let items = &result["data"];
            assert_eq!(items[index]["partial"], true, "{result}");
            assert_ne!(items[1 - index]["partial"], true);
            assert_eq!(items[0]["viewer"], "me");
            assert_eq!(items[1]["viewer"], "me");
            assert_eq!(items[0]["labels"], json!(["needs work"]));
            assert_eq!(items[1]["labels"], json!(["bug"]));
            assert_eq!(items[0]["assignees"], json!(["alice"]));
            assert_eq!(items[1]["assignees"], json!(["me"]));
            assert_eq!(items[0]["requestedReviewers"], json!(["Bob", "ME"]));
            assert_eq!(items[1]["requestedReviewers"], json!([]));
            assert_eq!(items[0]["reviewStatus"], "reviewRequested");
            assert_eq!(items[1]["assignedToViewer"], true);
        }
    }
}

#[test]
fn inbox_distinguishes_empty_results_from_partial_graphql_errors() {
    let mut body = json!({"data":{"viewer":{"login":"me"},"repository":{
        "pullRequests":{"nodes":[]},"issues":{"nodes":[]},
        "pullRequest":{"headRefOid":"abc","reviews":{"nodes":[]},"reviewRequests":{"nodes":[]}}
    }}});
    assert_eq!(
        normalize_inbox("listRepositoryInbox", body.clone())["data"],
        json!([])
    );
    body["errors"] = json!([{"message":"partial"}]);
    for operation in ["listRepositoryInbox", "pullRequestReviewHistory"] {
        assert_eq!(normalize_inbox(operation, body.clone())["ok"], false);
        assert_eq!(
            normalize_inbox(operation, json!({"data":null}))["ok"],
            false
        );
    }
}

#[test]
fn parses_https_and_ssh_github_remotes() {
    for (remote, owner, name) in [
        ("https://github.com/openai/codex.git", "openai", "codex"),
        ("git@github.com:openai/codex.git", "openai", "codex"),
        ("ssh://git@github.com/openai/codex", "openai", "codex"),
    ] {
        let response = execute("github.parseRemote", json!({"remoteUrl": remote}));
        assert_eq!(response["ok"], true, "{response:?}");
        assert_eq!(response["data"]["owner"], owner);
        assert_eq!(response["data"]["name"], name);
    }
}

#[test]
fn rejects_remote_components_that_could_change_a_planned_path() {
    for remote in [
        "https://github.com/../codex",
        "https://github.com/openai/..",
    ] {
        let response = execute("github.parseRemote", json!({"remoteUrl": remote}));
        assert_eq!(response["ok"], false, "{response:?}");
        assert_eq!(response["error"]["code"], "invalid_request");
    }
}

#[test]
fn request_plan_keeps_network_and_credentials_platform_owned() {
    let response = execute(
        "github.requestPlan",
        json!({
            "operation": "createPullRequest",
            "repository": {"owner": "openai", "name": "codex"},
            "title": "Add deterministic GitHub contracts",
            "body": "Ready for review",
            "head": "feature/github",
            "base": "main",
            "draft": true
        }),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(response["data"]["host"], "api");
    assert_eq!(response["data"]["method"], "POST");
    assert_eq!(response["data"]["path"], "/repos/openai/codex/pulls");
    assert_eq!(response["data"]["requiresAuthentication"], true);
    let body: Value = serde_json::from_str(response["data"]["body"].as_str().unwrap()).unwrap();
    assert_eq!(body["head"], "feature/github");
    assert_eq!(body["draft"], true);
}

#[test]
fn request_plan_lists_repository_branches() {
    let response = execute(
        "github.requestPlan",
        json!({
            "operation": "listBranches",
            "repository": {"owner": "openai", "name": "codex"}
        }),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(response["data"]["host"], "api");
    assert_eq!(response["data"]["method"], "GET");
    assert_eq!(response["data"]["path"], "/repos/openai/codex/branches");
    assert_eq!(response["data"]["query"]["per_page"], "100");
    assert_eq!(response["data"]["requiresAuthentication"], true);
}

#[test]
fn request_plan_compares_encoded_branch_names() {
    let response = execute(
        "github.requestPlan",
        json!({
            "operation": "compareBranches",
            "repository": {"owner": "openai", "name": "codex"},
            "base": "release/2026.08",
            "head": "feature/中文"
        }),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(response["data"]["method"], "GET");
    assert_eq!(
        response["data"]["path"],
        "/repos/openai/codex/compare/release%2F2026.08...feature%2F%E4%B8%AD%E6%96%87"
    );
    assert_eq!(response["data"]["requiresAuthentication"], true);
}

#[test]
fn device_flow_requests_the_scope_needed_for_pull_request_mutations() {
    let response = execute(
        "github.requestPlan",
        json!({"operation": "deviceCode", "clientId": "fake-client-id"}),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    let body: Value = serde_json::from_str(response["data"]["body"].as_str().unwrap()).unwrap();
    assert_eq!(body["scope"], "repo read:user");
}

#[test]
fn normalizes_pull_requests_with_deterministic_labels_and_assignees() {
    let raw = json!([{
        "number": 7,
        "title": "GitHub integration",
        "body": null,
        "state": "open",
        "draft": false,
        "html_url": "https://github.com/openai/codex/pull/7",
        "user": {"login": "octocat", "html_url": "https://github.com/octocat", "avatar_url": "https://avatars.example/octocat"},
        "head": {"ref": "feature", "sha": "0123abcd", "repo": {"full_name": "octocat/codex"}},
        "base": {"ref": "main", "repo": {"full_name": "openai/codex"}},
        "created_at": "2026-01-01T00:00:00Z",
        "updated_at": "2026-01-02T00:00:00Z",
        "comments": 2,
        "labels": [{"name": "zeta", "color": "ffffff"}, {"name": "alpha", "color": "000000"}],
        "assignees": [
            {"login": "zoe", "html_url": "https://github.com/zoe", "avatar_url": null},
            {"login": "amy", "html_url": "https://github.com/amy", "avatar_url": null}
        ]
    }]);
    let response = execute(
        "github.normalizeResponse",
        json!({"operation": "listPullRequests", "status": 200, "body": raw.to_string()}),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(response["data"][0]["body"], "");
    assert_eq!(response["data"][0]["labels"][0]["name"], "alpha");
    assert_eq!(response["data"][0]["assignees"][0]["login"], "amy");
    assert_eq!(response["data"][0]["headSha"], "0123abcd");
}

#[test]
fn normalizes_branch_list_deterministically() {
    let raw = json!([
        {"name": "zeta"},
        {"name": "alpha"},
        {"name": "alpha"}
    ]);
    let response = execute(
        "github.normalizeResponse",
        json!({"operation": "listBranches", "status": 200, "body": raw.to_string()}),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(
        response["data"],
        json!([{"name": "alpha"}, {"name": "zeta"}])
    );
}

#[test]
fn normalizes_branch_comparison_for_ai_generation() {
    let raw = json!({
        "commits": [
            {"sha": "abc123", "commit": {"message": "Add PR generation\n\nWith tests"}}
        ],
        "files": [
            {
                "filename": "Sources/Z.swift",
                "status": "modified",
                "additions": 2,
                "deletions": 1,
                "patch": "@@ -1 +1 @@\n-old\n+new"
            },
            {
                "filename": "Sources/A.swift",
                "status": "added",
                "additions": 3,
                "deletions": 0
            }
        ]
    });
    let response = execute(
        "github.normalizeResponse",
        json!({"operation": "compareBranches", "status": 200, "body": raw.to_string()}),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(response["data"]["commits"][0]["sha"], "abc123");
    assert_eq!(response["data"]["files"][0]["path"], "Sources/A.swift");
    assert_eq!(
        response["data"]["files"][1]["patch"],
        "@@ -1 +1 @@\n-old\n+new"
    );
}

#[test]
fn device_flow_pending_and_rate_limit_states_are_explicit() {
    for (error, status) in [
        ("authorization_pending", "pending"),
        ("slow_down", "slowDown"),
    ] {
        let response = execute(
            "github.normalizeResponse",
            json!({
                "operation": "deviceToken",
                "status": 200,
                "body": json!({"error": error, "interval": 10}).to_string()
            }),
        );
        assert_eq!(response["ok"], true, "{response:?}");
        assert_eq!(response["data"]["status"], status);
    }
}

#[test]
fn github_http_failures_use_stable_error_categories_without_response_bodies_in_details() {
    let response = execute(
        "github.normalizeResponse",
        json!({
            "operation": "listPullRequests",
            "status": 403,
            "body": json!({"message": "Resource not accessible by integration"}).to_string()
        }),
    );
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "permission_denied");
    assert_eq!(response["error"]["details"], "httpStatus=403");
}

#[test]
fn device_authorization_transition_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/github/device-authorization-transition-v1.json"
    ))
    .expect("device authorization fixture must be valid JSON");
    for case in fixture["cases"].as_array().expect("fixture cases") {
        let response = execute(
            "github.deviceAuthorizationTransition",
            case["request"].clone(),
        );
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["expected"], "{}", case["name"]);
    }
}

#[test]
fn pull_request_checkout_plan_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/github/pr-checkout-plan-v1.json"
    ))
    .expect("checkout fixture must be valid JSON");
    for case in fixture["cases"].as_array().expect("fixture cases") {
        let response = execute("github.pullRequestCheckoutPlan", case["request"].clone());
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["expected"], "{}", case["name"]);
    }
}

#[test]
fn request_plan_lists_check_runs_and_combined_status_for_a_commit() {
    let sha = "0123456789abcdef0123456789abcdef01234567";
    for (operation, path, query) in [
        (
            "listCheckRuns",
            format!("/repos/openai/codex/commits/{sha}/check-runs"),
            true,
        ),
        (
            "getCombinedStatus",
            format!("/repos/openai/codex/commits/{sha}/status"),
            false,
        ),
    ] {
        let response = execute(
            "github.requestPlan",
            json!({
                "operation": operation,
                "repository": {"owner": "openai", "name": "codex"},
                "commit": sha
            }),
        );
        assert_eq!(response["ok"], true, "{response:?}");
        assert_eq!(response["data"]["method"], "GET");
        assert_eq!(response["data"]["path"], path);
        assert_eq!(
            response["data"]["query"]["per_page"],
            if query { json!("100") } else { Value::Null }
        );
        assert_eq!(response["data"]["requiresAuthentication"], true);
    }

    let response = execute(
        "github.requestPlan",
        json!({
            "operation": "listCheckRuns",
            "repository": {"owner": "openai", "name": "codex"},
            "commit": "main/../../x"
        }),
    );
    assert_eq!(response["ok"], false, "{response:?}");
    assert_eq!(response["error"]["code"], "invalid_request");
}

#[test]
fn normalizes_check_runs_and_legacy_statuses_into_one_check_shape() {
    let runs = execute(
        "github.normalizeResponse",
        json!({
            "operation": "listCheckRuns",
            "status": 200,
            "body": json!({
                "total_count": 2,
                "check_runs": [
                    {"name": "test", "status": "in_progress", "conclusion": null,
                     "details_url": "https://ci.example/run/2"},
                    {"name": "build", "status": "completed", "conclusion": "success",
                     "details_url": "https://ci.example/run/1"}
                ]
            }).to_string()
        }),
    );
    assert_eq!(runs["ok"], true, "{runs:?}");
    assert_eq!(runs["data"][0]["name"], "build");
    assert_eq!(runs["data"][0]["conclusion"], "success");
    assert_eq!(runs["data"][0]["detailsUrl"], "https://ci.example/run/1");
    assert_eq!(runs["data"][1]["status"], "in_progress");
    assert!(runs["data"][1]["conclusion"].is_null());

    let statuses = execute(
        "github.normalizeResponse",
        json!({
            "operation": "getCombinedStatus",
            "status": 200,
            "body": json!({
                "state": "failure",
                "statuses": [
                    {"context": "legacy/lint", "state": "failure", "target_url": "https://lint.example/1"},
                    {"context": "legacy/deploy", "state": "pending", "target_url": null}
                ]
            }).to_string()
        }),
    );
    assert_eq!(statuses["ok"], true, "{statuses:?}");
    assert_eq!(statuses["data"][0]["name"], "legacy/deploy");
    assert_eq!(statuses["data"][0]["status"], "in_progress");
    assert!(statuses["data"][0]["conclusion"].is_null());
    assert_eq!(statuses["data"][1]["status"], "completed");
    assert_eq!(statuses["data"][1]["conclusion"], "failure");
    assert_eq!(statuses["data"][1]["detailsUrl"], "https://lint.example/1");
}

#[test]
fn request_plan_and_normalize_review_comment_threads() {
    let plan = execute(
        "github.requestPlan",
        json!({
            "operation": "listReviewComments",
            "repository": {"owner": "openai", "name": "codex"},
            "pullNumber": 7
        }),
    );
    assert_eq!(plan["ok"], true, "{plan:?}");
    assert_eq!(plan["data"]["path"], "/repos/openai/codex/pulls/7/comments");
    assert_eq!(plan["data"]["query"]["per_page"], "100");

    let response = execute(
        "github.normalizeResponse",
        json!({
            "operation": "listReviewComments",
            "status": 200,
            "body": json!([
                {
                    "id": 12, "path": "src/lib.rs", "line": 9, "side": "RIGHT",
                    "body": "Consider a guard", "in_reply_to_id": null,
                    "created_at": "2026-11-01T00:00:00Z",
                    "html_url": "https://github.com/openai/codex/pull/7#discussion_r12",
                    "user": {"login": "reviewer", "html_url": "https://github.com/reviewer", "avatar_url": null}
                },
                {
                    "id": 13, "path": "src/lib.rs", "line": null, "side": "RIGHT",
                    "body": "Done", "in_reply_to_id": 12,
                    "created_at": "2026-11-01T00:05:00Z",
                    "html_url": "https://github.com/openai/codex/pull/7#discussion_r13",
                    "user": {"login": "author", "html_url": "https://github.com/author", "avatar_url": null}
                }
            ]).to_string()
        }),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(response["data"][0]["path"], "src/lib.rs");
    assert_eq!(response["data"][0]["line"], 9);
    assert_eq!(response["data"][0]["side"], "RIGHT");
    assert_eq!(response["data"][0]["author"]["login"], "reviewer");
    assert!(response["data"][0]["inReplyTo"].is_null());
    assert_eq!(response["data"][1]["inReplyTo"], 12);
    assert!(response["data"][1]["line"].is_null());
    assert_eq!(response["data"][1]["createdAt"], "2026-11-01T00:05:00Z");
}

#[test]
fn request_plan_reads_the_newest_commit_and_releases_without_credentials() {
    let response = execute(
        "github.requestPlan",
        json!({
            "operation": "latestCommit",
            "repository": {"owner": "example", "name": "lithe-plugins"},
            "ref": "refs/heads/release"
        }),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(response["data"]["host"], "api");
    assert_eq!(response["data"]["method"], "GET");
    assert_eq!(
        response["data"]["path"],
        "/repos/example/lithe-plugins/commits"
    );
    assert_eq!(
        response["data"]["query"],
        json!({"per_page": "1", "sha": "refs/heads/release"})
    );
    assert_eq!(response["data"]["requiresAuthentication"], false);

    let response = execute(
        "github.requestPlan",
        json!({
            "operation": "listReleases",
            "repository": {"owner": "example", "name": "lithe-plugin-rust"}
        }),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(
        response["data"]["path"],
        "/repos/example/lithe-plugin-rust/releases"
    );
    assert_eq!(response["data"]["query"], json!({"per_page": "20"}));
    assert_eq!(response["data"]["requiresAuthentication"], false);

    // A plugin sharing its repository reads GitHub's largest page, so its
    // own releases remain after the siblings' are filtered out.
    for prefix in ["codex-v", ""] {
        let response = execute(
            "github.requestPlan",
            json!({
                "operation": "listReleases",
                "repository": {"owner": "example", "name": "lithe-ai-plugins"},
                "tagPrefix": prefix
            }),
        );
        assert_eq!(response["ok"], true, "{prefix}: {response:?}");
        assert_eq!(response["data"]["query"], json!({"per_page": "100"}));
    }
    // A prefix ending in a digit or "." never splits off a tag, so it is
    // refused instead of answering with an empty changelog.
    for prefix in ["codex-1", "codex-v.", "codex v", "a\nb"] {
        let response = execute(
            "github.requestPlan",
            json!({
                "operation": "listReleases",
                "repository": {"owner": "example", "name": "lithe-ai-plugins"},
                "tagPrefix": prefix
            }),
        );
        assert_eq!(response["ok"], false, "{prefix}: {response:?}");
        assert_eq!(response["error"]["code"], "invalid_request");
    }

    for git_ref in ["", "main..x", "-x", "main x", "HEAD~1", "a:b"] {
        let response = execute(
            "github.requestPlan",
            json!({
                "operation": "latestCommit",
                "repository": {"owner": "example", "name": "lithe-plugins"},
                "ref": git_ref
            }),
        );
        assert_eq!(response["ok"], false, "{git_ref}: {response:?}");
        assert_eq!(response["error"]["code"], "invalid_request");
    }
}

#[test]
fn normalizes_the_newest_commit_to_a_full_lowercase_object_name() {
    let sha = "0123456789ABCDEF0123456789ABCDEF01234567";
    let response = execute(
        "github.normalizeResponse",
        json!({
            "operation": "latestCommit",
            "status": 200,
            "body": json!([{"sha": sha, "commit": {"message": "x"}}]).to_string()
        }),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(response["data"], json!({"sha": sha.to_ascii_lowercase()}));

    for body in [json!([]), json!([{"sha": "0123abc"}]), json!({"sha": sha})] {
        let response = execute(
            "github.normalizeResponse",
            json!({"operation": "latestCommit", "status": 200, "body": body.to_string()}),
        );
        assert_eq!(response["ok"], false, "{body}: {response:?}");
        assert_eq!(response["error"]["code"], "parse_failed");
    }
}

#[test]
fn normalizes_releases_newest_first_without_drafts() {
    let body = json!([
        {
            "tag_name": "v0.1.0", "name": "v0.1.0", "body": "First.", "draft": false,
            "prerelease": true, "published_at": "2026-11-21T08:00:00Z",
            "html_url": "https://github.com/example/p/releases/tag/v0.1.0"
        },
        {
            "tag_name": "v0.2.0", "name": null, "body": null, "draft": true,
            "prerelease": false, "published_at": null,
            "html_url": "https://github.com/example/p/releases/tag/untagged"
        },
        {
            "tag_name": "v0.1.1", "name": " ", "body": "## Fixes\n- One.", "draft": false,
            "prerelease": false, "published_at": "2026-11-22T13:31:49Z",
            "html_url": "https://github.com/example/p/releases/tag/v0.1.1"
        }
    ]);
    let response = execute(
        "github.normalizeResponse",
        json!({"operation": "listReleases", "status": 200, "body": body.to_string()}),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    assert_eq!(
        response["data"],
        json!([
            {
                "tagName": "v0.1.1", "version": "0.1.1", "name": null, "body": "## Fixes\n- One.",
                "publishedAt": "2026-11-22T13:31:49Z", "prerelease": false,
                "url": "https://github.com/example/p/releases/tag/v0.1.1"
            },
            {
                "tagName": "v0.1.0", "version": "0.1.0", "name": "v0.1.0", "body": "First.",
                "publishedAt": "2026-11-21T08:00:00Z", "prerelease": true,
                "url": "https://github.com/example/p/releases/tag/v0.1.0"
            }
        ])
    );

    let response = execute(
        "github.normalizeResponse",
        json!({"operation": "listReleases", "status": 404, "body": "{\"message\":\"Not Found\"}"}),
    );
    assert_eq!(response["ok"], false, "{response:?}");
    assert_eq!(response["error"]["code"], "invalid_request");
}

#[test]
fn release_tags_split_into_one_prefix_and_version() {
    use lithe_github::split_release_tag;
    assert_eq!(split_release_tag("v1.2.0"), Some(("v", "1.2.0")));
    assert_eq!(
        split_release_tag("codex-v0.1.0"),
        Some(("codex-v", "0.1.0"))
    );
    assert_eq!(split_release_tag("1.2.0"), Some(("", "1.2.0")));
    // The major number takes every digit, so "v10" never reads as prefix "v1".
    assert_eq!(split_release_tag("v10.0.0"), Some(("v", "10.0.0")));
    assert_eq!(
        split_release_tag("plugin-2-v1.0.0"),
        Some(("plugin-2-v", "1.0.0"))
    );
    // Four parts would make "x1." a prefix; refusing it keeps the split unique.
    for tag in ["x1.2.3.4", "v1.2", "v1.2.3-beta.1", "1.2.", "v.1.2", ""] {
        assert_eq!(split_release_tag(tag), None, "{tag}");
    }
}

#[test]
fn a_tag_prefix_keeps_only_that_plugins_releases() {
    let release = |tag: &str, published: &str| {
        json!({
            "tag_name": tag, "name": tag, "body": "", "draft": false, "prerelease": false,
            "published_at": published,
            "html_url": format!("https://github.com/example/lithe-ai-plugins/releases/tag/{tag}")
        })
    };
    let body = json!([
        release("claude-code-v0.1.0", "2026-11-29T10:00:00Z"),
        release("codex-v0.1.0", "2026-11-29T09:00:00Z"),
        release("codex-v0.0.1", "2026-11-28T09:00:00Z"),
        release("codex-vnext", "2026-11-28T08:00:00Z"),
        release("0.0.9", "2026-11-27T09:00:00Z"),
    ]);
    let normalize = |prefix: Value| {
        let mut payload =
            json!({"operation": "listReleases", "status": 200, "body": body.to_string()});
        if !prefix.is_null() {
            payload["tagPrefix"] = prefix;
        }
        let response = execute("github.normalizeResponse", payload);
        assert_eq!(response["ok"], true, "{response:?}");
        response["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|release| (release["tagName"].clone(), release["version"].clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        normalize(json!("codex-v")),
        vec![
            (json!("codex-v0.1.0"), json!("0.1.0")),
            (json!("codex-v0.0.1"), json!("0.0.1"))
        ]
    );
    assert_eq!(normalize(json!("")), vec![(json!("0.0.9"), json!("0.0.9"))]);
    // Without a prefix every release stays; a tag without a version has none.
    let all = normalize(Value::Null);
    assert_eq!(all.len(), 5);
    assert_eq!(all[3], (json!("codex-vnext"), Value::Null));

    let response = execute(
        "github.normalizeResponse",
        json!({"operation": "listReleases", "status": 200, "body": body.to_string(), "tagPrefix": "codex-1"}),
    );
    assert_eq!(response["ok"], false, "{response:?}");
    assert_eq!(response["error"]["code"], "invalid_request");
}

#[test]
fn a_prefixed_release_list_keeps_the_newest_twenty() {
    // The prefixed request reads 100 releases; the changelog still shows
    // the same bounded number as an unprefixed one.
    let body: Vec<Value> = (0..30)
        .map(|patch| {
            json!({
                "tag_name": format!("codex-v0.0.{patch}"), "draft": false,
                "published_at": format!("2026-11-01T00:00:{patch:02}Z"),
                "html_url": format!("https://github.com/example/p/releases/tag/codex-v0.0.{patch}")
            })
        })
        .collect();
    let response = execute(
        "github.normalizeResponse",
        json!({
            "operation": "listReleases", "status": 200,
            "body": Value::Array(body).to_string(), "tagPrefix": "codex-v"
        }),
    );
    assert_eq!(response["ok"], true, "{response:?}");
    let releases = response["data"].as_array().unwrap();
    assert_eq!(releases.len(), 20);
    assert_eq!(releases[0]["tagName"], "codex-v0.0.29");
    assert_eq!(releases[19]["tagName"], "codex-v0.0.10");
}
