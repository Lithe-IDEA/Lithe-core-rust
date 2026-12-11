//! Classifies a push the remote refused from `git push --porcelain` output.
//!
//! Porcelain status lines are Git's documented machine-readable push report:
//! `<flag>\t<from>:<to>\t<summary> (<reason>)`, one per ref, with `!` for a ref
//! that was not updated. Every Git child also runs with `LC_ALL=C`, so the
//! summaries are never localized. A host only branches on the structured
//! result and never has to read Git's prose.

use crate::contracts::{GitPushRejectionReason, GitPushRejectionResponse};
use crate::GitCommandResponse;
use lithe_protocol::{CoreError, ErrorCode};

/// One refused ref from a porcelain report.
#[derive(Debug, PartialEq, Eq)]
struct RefusedRef<'a> {
    /// Full destination ref, such as `refs/heads/main`.
    destination: &'a str,
    /// Text between the brackets, such as `rejected` or `remote rejected`.
    status: &'a str,
    /// Text in the trailing parentheses, such as `fetch first`.
    detail: Option<&'a str>,
}

fn refused_ref(line: &str) -> Option<RefusedRef<'_>> {
    let mut fields = line.split('\t');
    if fields.next()? != "!" {
        return None;
    }
    let (_, destination) = fields.next()?.rsplit_once(':')?;
    let summary = fields.next()?.trim();
    let status = summary.strip_prefix('[')?.split_once(']')?;
    let detail = status
        .1
        .trim()
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .filter(|detail| !detail.is_empty());
    Some(RefusedRef {
        destination,
        status: status.0,
        detail,
    })
}

fn reason(refused: &RefusedRef<'_>) -> GitPushRejectionReason {
    match (refused.status, refused.detail) {
        ("rejected", Some("fetch first")) => GitPushRejectionReason::FetchFirst,
        ("rejected", Some("non-fast-forward")) => GitPushRejectionReason::NonFastForward,
        ("rejected", Some("stale info")) => GitPushRejectionReason::StaleInfo,
        ("remote rejected", _) => GitPushRejectionReason::RemoteRejected,
        _ => GitPushRejectionReason::Other,
    }
}

/// Reads why the remote refused `refs/heads/<remote_branch>`, or the first
/// refused ref when the branch itself went through (a rejected tag, say).
/// `None` when nothing was refused, for example after an authentication failure
/// or a submodule check that stopped Git before it reported any ref.
fn rejection(stdout: &str, remote_branch: &str) -> Option<GitPushRejectionResponse> {
    let destination = format!("refs/heads/{remote_branch}");
    let refused = stdout.lines().filter_map(refused_ref).collect::<Vec<_>>();
    let chosen = refused
        .iter()
        .find(|refused| refused.destination == destination)
        .or_else(|| refused.first())?;
    let reason = reason(chosen);
    // A refused tag never makes the branch updatable, even beside a branch line.
    let updatable = chosen.destination == destination
        && matches!(
            reason,
            GitPushRejectionReason::FetchFirst | GitPushRejectionReason::NonFastForward
        );
    Some(GitPushRejectionResponse {
        reason,
        updatable,
        detail: chosen.detail.map(str::to_string),
    })
}

/// Turns a failed porcelain push into `git_push_rejected` with a structured
/// `pushRejection`. A response that already carries an operation error, or that
/// reports no refused ref, is left for the other classifiers.
pub(crate) fn classify(response: &mut GitCommandResponse, remote_branch: &str) {
    if response.exit_code == 0 || response.operation_error.is_some() {
        return;
    }
    let Some(rejection) = rejection(&response.stdout, remote_branch) else {
        return;
    };
    let message = match rejection.reason {
        GitPushRejectionReason::FetchFirst | GitPushRejectionReason::NonFastForward => {
            "The remote branch has commits that the local branch does not have".to_string()
        }
        GitPushRejectionReason::StaleInfo => {
            "The remote branch changed since the push was reviewed".to_string()
        }
        GitPushRejectionReason::RemoteRejected | GitPushRejectionReason::Other => {
            match rejection.detail.as_deref() {
                Some(detail) => format!("The remote refused the push: {detail}"),
                None => "The remote refused the push".to_string(),
            }
        }
    };
    response.operation_error = Some(
        CoreError::new(ErrorCode::GitPushRejected, message).with_details(response.output.clone()),
    );
    response.push_rejection = Some(rejection);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// Porcelain reports captured from Git, with the classification each must get.
    #[test]
    fn shared_fixture_reports_are_classified() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/git/push-rejection-v1.json"))
                .unwrap();
        assert_eq!(fixture["errorCode"], "git_push_rejected");
        for case in fixture["cases"].as_array().unwrap() {
            let actual = rejection(
                case["stdout"].as_str().unwrap(),
                case["remoteBranch"].as_str().unwrap(),
            )
            .map(|rejection| serde_json::to_value(rejection).unwrap())
            .unwrap_or(Value::Null);
            assert_eq!(actual, case["pushRejection"], "{}", case["name"]);
        }
    }

    #[test]
    fn classify_sets_the_error_only_for_a_refused_ref() {
        let failed = |stdout: &str| {
            let mut response = super::super::GitProcessOutput {
                stdout: stdout.as_bytes().to_vec(),
                stderr: b"error: failed to push some refs to 'origin'\n".to_vec(),
                exit_code: 1,
            }
            .into_command_response(&["push".to_string(), "--porcelain".to_string()]);
            classify(&mut response, "main");
            response
        };

        let refused =
            failed("To origin\n!\tHEAD:refs/heads/main\t[rejected] (fetch first)\nDone\n");
        let error = refused.operation_error.expect("classified");
        assert!(matches!(error.code, ErrorCode::GitPushRejected));
        assert_eq!(
            serde_json::to_value(&error).unwrap()["code"],
            "git_push_rejected"
        );
        assert!(refused.push_rejection.expect("structured").updatable);

        // A submodule check or an unreachable remote reports no refused ref.
        let unreported = failed("");
        assert!(unreported.operation_error.is_none());
        assert!(unreported.push_rejection.is_none());
    }
}
