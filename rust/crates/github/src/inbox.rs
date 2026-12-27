//! Fixed, read-only GitHub GraphQL operations for the signed-in reviewer.

use super::*;

const INBOX_QUERY: &str = r#"
query ListRepositoryInbox($owner: String!, $name: String!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    pullRequests(first: 100, states: OPEN, orderBy: {field: UPDATED_AT, direction: DESC}) {
      pageInfo { hasNextPage }
      nodes {
        number title url updatedAt isDraft headRefOid headRefName baseRefName
        author { login url avatarUrl }
        assignees(first: 10) { pageInfo { hasNextPage } nodes { login } }
        labels(first: 20) { pageInfo { hasNextPage } nodes { name } }
        reviewRequests(first: 100) { pageInfo { hasNextPage } nodes { requestedReviewer { ... on User { login } } } }
        reviews(last: 100) { pageInfo { hasPreviousPage } nodes { author { login url avatarUrl } state submittedAt commit { oid } } }
      }
    }
    issues(first: 100, states: OPEN, orderBy: {field: UPDATED_AT, direction: DESC}) {
      pageInfo { hasNextPage }
      nodes {
        number title url updatedAt author { login url avatarUrl }
        assignees(first: 10) { pageInfo { hasNextPage } nodes { login } }
        labels(first: 20) { pageInfo { hasNextPage } nodes { name } }
      }
    }
  }
}
"#;

const REVIEW_HISTORY_QUERY: &str = r#"
query PullRequestReviewHistory($owner: String!, $name: String!, $number: Int!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      headRefOid baseRefOid isDraft
      reviewThreads(first: 60) {
        pageInfo { hasNextPage }
        nodes { id path line isResolved isOutdated comments(first: 15) {
          pageInfo { hasNextPage } nodes { author { login } body url }
        } }
      }
      reviewRequests(first: 100) { pageInfo { hasNextPage } nodes { requestedReviewer { ... on User { login } } } }
      reviews(last: 100) { pageInfo { hasPreviousPage }
        nodes { databaseId author { login url avatarUrl } state submittedAt commit { oid } url body }
      }
    }
  }
}
"#;

pub(super) fn body(request: &RequestPlanRequest) -> Result<Value, CoreError> {
    let repo = request
        .repository
        .as_ref()
        .ok_or_else(|| invalid_field("repository"))?;
    repo.path()?;
    let mut variables = json!({"owner": repo.owner, "name": repo.name});
    let query = if request.operation == "pullRequestReviewHistory" {
        let number =
            i32::try_from(pull_number(request)?).map_err(|_| invalid_field("pullNumber"))?;
        variables["number"] = json!(number);
        REVIEW_HISTORY_QUERY
    } else {
        INBOX_QUERY
    };
    Ok(json!({"query": query, "variables": variables}))
}

fn nodes<'a>(parent: &'a Value, key: &str) -> Result<&'a [Value], CoreError> {
    parent[key]["nodes"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(parse_shape_error)
}

fn is_viewer(user: &Value, viewer: &str) -> bool {
    user["login"]
        .as_str()
        .is_some_and(|login| login.eq_ignore_ascii_case(viewer))
}

fn review_summary(pr: &Value, viewer: &str, history: bool) -> Result<Value, CoreError> {
    let head = text(object(pr)?, "headRefOid")?;
    let requests = nodes(pr, "reviewRequests")?;
    let requested = requests
        .iter()
        .any(|r| is_viewer(&r["requestedReviewer"], viewer));
    let mut reviews: Vec<_> = nodes(pr, "reviews")?
        .iter()
        .filter(|review| {
            is_viewer(&review["author"], viewer)
                && review["submittedAt"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
                && matches!(
                    review["state"].as_str(),
                    Some("APPROVED" | "CHANGES_REQUESTED" | "COMMENTED" | "DISMISSED")
                )
        })
        .collect();
    reviews.sort_by_key(|r| r["submittedAt"].as_str());
    // A follow-up comment does not withdraw a change request or an approval.
    let decision = reviews
        .iter()
        .rev()
        .copied()
        .find(|review| review["state"] != "COMMENTED");
    let latest = decision
        .or_else(|| reviews.last().copied())
        .unwrap_or(&Value::Null);
    let partial = pr["reviews"]["pageInfo"]["hasPreviousPage"] == true
        || pr["reviewRequests"]["pageInfo"]["hasNextPage"] == true;
    let sha = latest["commit"]["oid"].as_str().filter(|s| !s.is_empty());
    let changed = sha.is_some_and(|s| !head.is_empty() && !s.eq_ignore_ascii_case(head));
    let status = match (reviews.is_empty(), requested, changed) {
        _ if pr["isDraft"] == true => "draft",
        (true, true, _) => "reviewRequested",
        (_, false, _) if pr["reviewRequests"]["pageInfo"]["hasNextPage"] == true => "unknown",
        (_, false, _) if partial && decision.is_none() => "unknown",
        (true, false, _) => "none",
        (false, true, _) => "reReviewRequested",
        (false, false, true) => "updatedSinceReview",
        (false, false, false) if latest["state"] == "CHANGES_REQUESTED" && sha.is_some() => {
            "waitingForAuthor"
        }
        (false, false, false) if sha.is_none() || latest["state"] == "DISMISSED" => "unknown",
        (false, false, false) => "reviewed",
    };
    let mut result = json!({
        "partial": partial, "headSha": head, "reviewStatus": status, "reviewRequested": requested,
        "lastReviewSha": sha, "lastReviewState": latest["state"],
        "lastReviewedAt": latest["submittedAt"], "updatedSinceReview": changed
    });
    if history {
        let threads = &pr["reviewThreads"];
        result["baseSha"] = pr["baseRefOid"].clone();
        let records = threads["nodes"].as_array();
        result["partial"] = json!(
            partial
                || threads["pageInfo"]["hasNextPage"] == true
                || records.is_none_or(|list| list.iter().any(|thread| thread["comments"]
                    ["pageInfo"]["hasNextPage"]
                    == true
                    || !thread["comments"]["nodes"].is_array()))
        );
        result["threads"] = records.map_or_else(|| json!([]), |list| Value::Array(list.clone()));
        result["reviews"] = Value::Array(
            reviews
                .into_iter()
                .map(|r| {
                    json!({
                        "id": r["databaseId"], "state": r["state"], "submittedAt": r["submittedAt"],
                        "commitSha": r["commit"]["oid"], "body": r["body"], "url": r["url"]
                    })
                })
                .collect(),
        );
    } else {
        result["requestedReviewers"] = json!(requests
            .iter()
            .filter_map(|r| r["requestedReviewer"]["login"].as_str())
            .filter(|login| !login.is_empty())
            .collect::<Vec<_>>());
    }
    Ok(result)
}

fn item(node: &Value, kind: &str, viewer: &str) -> Result<Value, CoreError> {
    let fields = object(node)?;
    let assignees = if kind == "pullRequest" && node["assignees"].is_null() {
        &[][..]
    } else {
        nodes(node, "assignees")?
    };
    let labels = node["labels"]["nodes"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut entry = json!({
        "number": integer(fields, "number")?, "title": text(fields, "title")?,
        "url": text(fields, "url")?, "updatedAt": text(fields, "updatedAt")?,
        "kind": kind, "author": node["author"], "viewer": viewer,
        "assignees": assignees.iter().filter_map(|u| u["login"].as_str()).collect::<Vec<_>>(),
        "labels": labels.iter().filter_map(|l| l["name"].as_str()).collect::<Vec<_>>()
    });
    if node["assignees"]["pageInfo"]["hasNextPage"] == true
        || node["labels"]["pageInfo"]["hasNextPage"] == true
    {
        entry["partial"] = json!(true);
    }
    if kind == "issue" {
        entry["requestedReviewers"] = json!([]);
        entry["assignedToViewer"] = json!(assignees.iter().any(|u| is_viewer(u, viewer)));
    }
    Ok(entry)
}

pub(super) fn normalize(operation: &str, value: &Value) -> Result<Value, CoreError> {
    if let Some(errors) = value.get("errors") {
        if !errors.as_array().ok_or_else(parse_shape_error)?.is_empty() {
            return Err(CoreError::new(
                ErrorCode::Unknown,
                "GitHub GraphQL request failed",
            ));
        }
    }
    let data = &value["data"];
    let viewer = text(object(&data["viewer"])?, "login")?;
    if viewer.trim().is_empty() {
        return Err(parse_shape_error());
    }
    let repo = &data["repository"];
    if operation == "pullRequestReviewHistory" {
        let mut history = review_summary(&repo["pullRequest"], viewer, true)?;
        history["viewer"] = json!(viewer);
        return Ok(history);
    }
    let mut items = Vec::new();
    for pr in nodes(repo, "pullRequests")? {
        let mut entry = review_summary(pr, viewer, false)?;
        if let Value::Object(fields) = item(pr, "pullRequest", viewer)? {
            entry
                .as_object_mut()
                .ok_or_else(parse_shape_error)?
                .extend(fields);
        }
        entry["isDraft"] = pr["isDraft"].clone();
        entry["headRef"] = pr["headRefName"].clone();
        entry["baseRef"] = pr["baseRefName"].clone();
        items.push(entry);
    }
    for issue in nodes(repo, "issues")? {
        items.push(item(issue, "issue", viewer)?);
    }
    if repo["pullRequests"]["pageInfo"]["hasNextPage"] == true
        || repo["issues"]["pageInfo"]["hasNextPage"] == true
    {
        for entry in &mut items {
            entry["partial"] = json!(true);
        }
    }
    items.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
    Ok(Value::Array(items))
}
