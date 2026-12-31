//! Branch protection rules, glob matching, and write-path enforcement.
//!
//! Hosts supply branch protection rules per request, and Core evaluates and
//! enforces them deterministically without external regex dependencies or
//! repository-specific special cases.

use crate::GitCommandResponse;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum number of branch protection rules accepted in a single request.
pub const MAX_BRANCH_PROTECTION_RULES: usize = 256;
/// Maximum number of Unicode scalar values allowed in one rule pattern.
pub const MAX_BRANCH_PROTECTION_PATTERN_CHARS: usize = 256;

/// Where a branch protection rule originated.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchProtectionSource {
    /// Configured locally in the IDE or workspace settings.
    #[default]
    Local,
    /// Reserved for future remote hosting plugins.
    Remote,
}

/// One branch protection rule supplied by a host or settings layer.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchProtectionRule {
    /// Glob pattern matched against short branch names (`*`, `**`, `?`).
    pub pattern: String,
    /// Block force pushes (`git push --force-with-lease`) to matching branches.
    #[serde(default)]
    pub block_force_push: bool,
    /// Block deleting matching local or remote branches.
    #[serde(default)]
    pub block_delete: bool,
    /// Block all direct pushes (including `pushUpdate` and `publishBranch`).
    #[serde(default)]
    pub block_direct_push: bool,
    /// Origin of the rule.
    #[serde(default)]
    pub source: BranchProtectionSource,
}

/// Write operation evaluated against branch protection rules.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchProtectionAction {
    /// Forced push to an existing or new remote branch.
    ForcePush,
    /// Ordinary push, push-update, or branch publication.
    DirectPush,
    /// Local branch deletion (`deleteBranch`, normal or forced).
    DeleteLocal,
    /// Remote branch deletion (`deleteRemoteBranch`).
    DeleteRemote,
}

/// One rule that matched a branch during evaluation or enforcement.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchProtectionMatch {
    /// Pattern of the matched rule.
    pub pattern: String,
    /// Origin of the matched rule.
    pub source: BranchProtectionSource,
    /// Whether this rule blocks force pushes.
    pub block_force_push: bool,
    /// Whether this rule blocks branch deletion.
    pub block_delete: bool,
    /// Whether this rule blocks direct pushes.
    pub block_direct_push: bool,
}

/// Combined branch protection state for one branch across all matching rules.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchProtectionEvaluation {
    /// Normalized short branch name that was evaluated.
    pub branch: String,
    /// Logical OR of `block_force_push` across all matching rules.
    pub block_force_push: bool,
    /// Logical OR of `block_delete` across all matching rules.
    pub block_delete: bool,
    /// Logical OR of `block_direct_push` across all matching rules.
    pub block_direct_push: bool,
    /// Matching rules in input order.
    pub matched_rules: Vec<BranchProtectionMatch>,
}

/// Structured violation returned on a blocked `git.write` response.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchProtectionViolation {
    /// Normalized short branch name the operation targeted.
    pub branch: String,
    /// Effective protection action that blocked the operation.
    pub action: BranchProtectionAction,
    /// Matching rules in input order.
    pub matched_rules: Vec<BranchProtectionMatch>,
}

/// Request payload for `git.branchProtectionCheck`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchProtectionCheckRequest {
    /// Explicit global rules. An absent list requests the built-in local safeguards.
    #[serde(default = "default_rules")]
    pub rules: Vec<BranchProtectionRule>,
    /// Repository override, including an explicit empty list.
    #[serde(default)]
    pub repository_rules: Option<Vec<BranchProtectionRule>>,
    /// Optional editor input to check before inserting or replacing a rule.
    #[serde(default)]
    pub candidate_pattern: Option<String>,
    /// Candidate branch names to evaluate in order.
    #[serde(default)]
    pub branches: Vec<String>,
}

/// Response payload for `git.branchProtectionCheck`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchProtectionCheckResponse {
    /// Rules chosen for both the preview and subsequent protected writes.
    pub effective_rules: Vec<BranchProtectionRule>,
    /// Stable validation key for a draft pattern, omitted on success.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_issue: Option<PatternIssue>,
    /// One evaluation per input branch in order, including unmatched branches.
    pub evaluations: Vec<BranchProtectionEvaluation>,
}

/// Default IDE protection for new settings. Ordinary pushes remain available.
fn default_rules() -> Vec<BranchProtectionRule> {
    ["main", "master"]
        .into_iter()
        .map(|pattern| BranchProtectionRule {
            pattern: pattern.into(),
            block_force_push: true,
            block_delete: true,
            block_direct_push: false,
            source: BranchProtectionSource::Local,
        })
        .collect()
}

/// A validation failure the host can localize without parsing diagnostics.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PatternIssue {
    /// A rule needs a nonempty pattern.
    Empty,
    /// The pattern exceeds the Unicode scalar limit.
    TooLong,
    /// A pattern cannot contain whitespace or controls.
    Whitespace,
    /// The separators would form an invalid branch reference.
    Slashes,
    /// Inserting a distinct pattern would exceed the rule count limit.
    TooMany,
}

/// Normalizes a branch reference or name to its short branch name.
pub fn normalize_branch_name(branch: &str) -> &str {
    branch.strip_prefix("refs/heads/").unwrap_or(branch)
}

/// Validates a rule list and every pattern inside it.
pub fn validate_rules(rules: &[BranchProtectionRule]) -> Result<(), CoreError> {
    if rules.len() > MAX_BRANCH_PROTECTION_RULES {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            format!("Too many branch protection rules (maximum {MAX_BRANCH_PROTECTION_RULES})"),
        ));
    }
    for rule in rules {
        validate_pattern(&rule.pattern)?;
    }
    Ok(())
}

/// Validates one branch protection pattern.
pub fn validate_pattern(pattern: &str) -> Result<(), CoreError> {
    let Some(issue) = pattern_issue(pattern) else {
        return Ok(());
    };
    let message = match issue {
        PatternIssue::Empty => "Branch protection pattern must not be empty".to_owned(),
        PatternIssue::TooLong => format!(
            "Branch protection pattern exceeds {MAX_BRANCH_PROTECTION_PATTERN_CHARS} characters"
        ),
        PatternIssue::Whitespace => {
            "Branch protection pattern must not contain whitespace or control characters".to_owned()
        }
        PatternIssue::Slashes if pattern.starts_with('/') || pattern.ends_with('/') => {
            "Branch protection pattern must not start or end with '/'".to_owned()
        }
        PatternIssue::Slashes => {
            "Branch protection pattern must not contain '..' or '//'".to_owned()
        }
        PatternIssue::TooMany => {
            format!("Too many branch protection rules (maximum {MAX_BRANCH_PROTECTION_RULES})")
        }
    };
    Err(CoreError::new(ErrorCode::InvalidRequest, message))
}

fn pattern_issue(pattern: &str) -> Option<PatternIssue> {
    if pattern.is_empty() {
        Some(PatternIssue::Empty)
    } else if pattern
        .chars()
        .nth(MAX_BRANCH_PROTECTION_PATTERN_CHARS)
        .is_some()
    {
        Some(PatternIssue::TooLong)
    } else if pattern.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Some(PatternIssue::Whitespace)
    } else if pattern.starts_with('/')
        || pattern.ends_with('/')
        || pattern.contains("..")
        || pattern.contains("//")
    {
        Some(PatternIssue::Slashes)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GlobToken {
    Literal(char),
    Question,
    Star,
    DoubleStar,
    DoubleStarSlash,
}

fn compile_pattern(pattern: &str) -> Vec<GlobToken> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                let mut stars = 1;
                while i + stars < chars.len() && chars[i + stars] == '*' {
                    stars += 1;
                }
                if stars == 1 {
                    tokens.push(GlobToken::Star);
                    i += 1;
                } else {
                    let at_segment_start = i == 0 || chars[i - 1] == '/';
                    let followed_by_slash = chars.get(i + stars) == Some(&'/');
                    if at_segment_start && followed_by_slash {
                        tokens.push(GlobToken::DoubleStarSlash);
                        i += stars + 1;
                    } else {
                        tokens.push(GlobToken::DoubleStar);
                        i += stars;
                    }
                }
            }
            '?' => {
                tokens.push(GlobToken::Question);
                i += 1;
            }
            c => {
                tokens.push(GlobToken::Literal(c));
                i += 1;
            }
        }
    }
    tokens
}

/// Returns whether a validated glob pattern matches a branch name (stripping
/// a leading `refs/heads/` if present).
pub fn glob_match(pattern: &str, branch: &str) -> bool {
    let tokens = compile_pattern(pattern);
    let text: Vec<char> = normalize_branch_name(branch).chars().collect();
    let n = text.len();
    let mut prev = vec![false; n + 1];
    let mut curr = vec![false; n + 1];
    prev[0] = true;

    for token in tokens {
        curr.fill(false);
        match token {
            GlobToken::Literal(expected) => {
                for j in 1..=n {
                    curr[j] = prev[j - 1] && text[j - 1] == expected;
                }
            }
            GlobToken::Question => {
                for j in 1..=n {
                    curr[j] = prev[j - 1] && text[j - 1] != '/';
                }
            }
            GlobToken::Star => {
                curr[0] = prev[0];
                for j in 1..=n {
                    curr[j] = prev[j] || (text[j - 1] != '/' && curr[j - 1]);
                }
            }
            GlobToken::DoubleStar => {
                curr[0] = prev[0];
                for j in 1..=n {
                    curr[j] = prev[j] || curr[j - 1];
                }
            }
            GlobToken::DoubleStarSlash => {
                let mut seen_prev = prev[0];
                curr[0] = prev[0];
                for j in 1..=n {
                    curr[j] = prev[j] || (text[j - 1] == '/' && seen_prev);
                    seen_prev |= prev[j];
                }
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[n]
}

fn evaluate_validated(
    branch: &str,
    rules: &[BranchProtectionRule],
) -> Option<BranchProtectionEvaluation> {
    let normalized = normalize_branch_name(branch);
    let mut block_force_push = false;
    let mut block_delete = false;
    let mut block_direct_push = false;
    let mut matched_rules = Vec::new();

    for rule in rules {
        if glob_match(&rule.pattern, normalized) {
            block_force_push |= rule.block_force_push;
            block_delete |= rule.block_delete;
            block_direct_push |= rule.block_direct_push;
            matched_rules.push(BranchProtectionMatch {
                pattern: rule.pattern.clone(),
                source: rule.source,
                block_force_push: rule.block_force_push,
                block_delete: rule.block_delete,
                block_direct_push: rule.block_direct_push,
            });
        }
    }

    if matched_rules.is_empty() {
        None
    } else {
        Some(BranchProtectionEvaluation {
            branch: normalized.to_string(),
            block_force_push,
            block_delete,
            block_direct_push,
            matched_rules,
        })
    }
}

/// Evaluates `rules` against `branch`, returning `None` when no rule matches.
pub fn evaluate_branch(
    branch: &str,
    rules: &[BranchProtectionRule],
) -> Result<Option<BranchProtectionEvaluation>, CoreError> {
    validate_rules(rules)?;
    Ok(evaluate_validated(branch, rules))
}

/// Validates `rules` and returns a failed `GitCommandResponse` if `action` on
/// `branch` is blocked.
pub fn check_write(
    branch: &str,
    action: BranchProtectionAction,
    rules: &[BranchProtectionRule],
) -> Result<Option<GitCommandResponse>, CoreError> {
    let Some(eval) = evaluate_branch(branch, rules)? else {
        return Ok(None);
    };

    let effective_action = match action {
        BranchProtectionAction::ForcePush => {
            if eval.block_force_push {
                Some(BranchProtectionAction::ForcePush)
            } else if eval.block_direct_push {
                Some(BranchProtectionAction::DirectPush)
            } else {
                None
            }
        }
        BranchProtectionAction::DirectPush => eval
            .block_direct_push
            .then_some(BranchProtectionAction::DirectPush),
        BranchProtectionAction::DeleteLocal => eval
            .block_delete
            .then_some(BranchProtectionAction::DeleteLocal),
        BranchProtectionAction::DeleteRemote => eval
            .block_delete
            .then_some(BranchProtectionAction::DeleteRemote),
    };

    let Some(effective_action) = effective_action else {
        return Ok(None);
    };

    let message = match effective_action {
        BranchProtectionAction::ForcePush => {
            format!("Branch '{}' is protected against force pushes", eval.branch)
        }
        BranchProtectionAction::DirectPush => {
            format!(
                "Branch '{}' is protected against direct pushes",
                eval.branch
            )
        }
        BranchProtectionAction::DeleteLocal => {
            format!("Branch '{}' is protected against deletion", eval.branch)
        }
        BranchProtectionAction::DeleteRemote => {
            format!(
                "Remote branch '{}' is protected against deletion",
                eval.branch
            )
        }
    };

    let mut response =
        crate::failed_git_result(CoreError::new(ErrorCode::GitBranchProtected, message));
    response.branch_protection = Some(BranchProtectionViolation {
        branch: eval.branch,
        action: effective_action,
        matched_rules: eval.matched_rules,
    });
    response.outcome_authoritative = true;
    Ok(Some(response))
}

/// Evaluates branch protection rules for `git.branchProtectionCheck`.
pub fn branch_protection_check_command(payload: Value) -> Result<Value, CoreError> {
    let request: BranchProtectionCheckRequest =
        serde_json::from_value(payload).map_err(|error| {
            CoreError::new(
                ErrorCode::InvalidRequest,
                "Invalid branch protection check request",
            )
            .with_details(error.to_string())
        })?;
    let effective_rules = request.repository_rules.unwrap_or(request.rules);
    validate_rules(&effective_rules)?;
    let input_issue = request.candidate_pattern.as_deref().and_then(|pattern| {
        pattern_issue(pattern).or_else(|| {
            (effective_rules.len() >= MAX_BRANCH_PROTECTION_RULES
                && !effective_rules.iter().any(|r| r.pattern == pattern))
            .then_some(PatternIssue::TooMany)
        })
    });

    let evaluations = request
        .branches
        .iter()
        .map(|branch| {
            evaluate_validated(branch, &effective_rules).unwrap_or_else(|| {
                BranchProtectionEvaluation {
                    branch: normalize_branch_name(branch).to_string(),
                    block_force_push: false,
                    block_delete: false,
                    block_direct_push: false,
                    matched_rules: Vec::new(),
                }
            })
        })
        .collect();

    serde_json::to_value(BranchProtectionCheckResponse {
        effective_rules,
        input_issue,
        evaluations,
    })
    .map_err(|error| {
        CoreError::new(
            ErrorCode::ParseFailed,
            "Could not encode branch protection evaluation",
        )
        .with_details(error.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn rule(pattern: &str, force: bool, delete: bool, direct: bool) -> BranchProtectionRule {
        BranchProtectionRule {
            pattern: pattern.to_string(),
            block_force_push: force,
            block_delete: delete,
            block_direct_push: direct,
            source: BranchProtectionSource::Local,
        }
    }

    #[test]
    fn shared_fixture_cases_match_and_evaluate() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../fixtures/git/branch-protection-v1.json"
        ))
        .unwrap();
        assert_eq!(fixture["errorCode"], "git_branch_protected");

        for case in fixture["globCases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let pattern = case["pattern"].as_str().unwrap();
            validate_pattern(pattern).expect(name);
            for candidate in case["matches"].as_array().unwrap() {
                let candidate = candidate.as_str().unwrap();
                assert!(
                    glob_match(pattern, candidate),
                    "{name}: expected '{pattern}' to match '{candidate}'"
                );
            }
            for candidate in case["nonMatches"].as_array().unwrap() {
                let candidate = candidate.as_str().unwrap();
                assert!(
                    !glob_match(pattern, candidate),
                    "{name}: expected '{pattern}' not to match '{candidate}'"
                );
            }
        }

        for case in fixture["evaluationCases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let rules: Vec<BranchProtectionRule> =
                serde_json::from_value(case["rules"].clone()).unwrap();
            let branch = case["branch"].as_str().unwrap();
            let actual = serde_json::to_value(evaluate_branch(branch, &rules).unwrap()).unwrap();
            assert_eq!(actual, case["expected"], "{name}");
        }

        for case in fixture["invalidPatterns"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let pattern = case["pattern"].as_str().unwrap();
            let err = validate_pattern(pattern).expect_err(name);
            assert!(matches!(err.code, ErrorCode::InvalidRequest), "{name}");
        }
    }

    #[test]
    fn validates_rule_count_limit_and_boundary_pattern_length() {
        let at_limit = "a".repeat(MAX_BRANCH_PROTECTION_PATTERN_CHARS);
        assert!(validate_pattern(&at_limit).is_ok());

        let max_rules = vec![rule("main", true, false, false); MAX_BRANCH_PROTECTION_RULES];
        assert!(validate_rules(&max_rules).is_ok());

        let too_many = vec![rule("main", true, false, false); MAX_BRANCH_PROTECTION_RULES + 1];
        let err = validate_rules(&too_many).unwrap_err();
        assert!(matches!(err.code, ErrorCode::InvalidRequest));
    }

    #[test]
    fn check_write_validates_all_rules_even_when_earlier_rule_matches_or_none_match() {
        let rules = vec![
            rule("main", true, true, true),
            rule("../bad", false, false, false),
        ];
        let err = check_write("main", BranchProtectionAction::DirectPush, &rules).unwrap_err();
        assert!(matches!(err.code, ErrorCode::InvalidRequest));

        let err = check_write("feature", BranchProtectionAction::DirectPush, &rules).unwrap_err();
        assert!(matches!(err.code, ErrorCode::InvalidRequest));
    }

    #[test]
    fn check_write_enforces_action_precedence_and_unblocked_actions() {
        let direct_only = vec![rule("main", false, false, true)];
        let blocked = check_write("main", BranchProtectionAction::ForcePush, &direct_only)
            .unwrap()
            .expect("direct push rule must also block force push");
        assert_eq!(blocked.exit_code, 1);
        assert!(blocked.outcome_authoritative);
        assert_eq!(
            blocked
                .operation_error
                .as_ref()
                .map(|e| &e.code)
                .map(|c| serde_json::to_value(c).unwrap()),
            Some(serde_json::json!("git_branch_protected"))
        );
        assert_eq!(
            blocked.branch_protection.as_ref().map(|v| v.action),
            Some(BranchProtectionAction::DirectPush)
        );

        let both = vec![rule("main", true, false, true)];
        let blocked_force = check_write("main", BranchProtectionAction::ForcePush, &both)
            .unwrap()
            .expect("force push blocked");
        assert_eq!(
            blocked_force.branch_protection.as_ref().map(|v| v.action),
            Some(BranchProtectionAction::ForcePush)
        );

        // Force-push-only rule allows direct push and deletes.
        let force_only = vec![rule("main", true, false, false)];
        assert!(
            check_write("main", BranchProtectionAction::DirectPush, &force_only)
                .unwrap()
                .is_none()
        );
        assert!(
            check_write("main", BranchProtectionAction::DeleteLocal, &force_only)
                .unwrap()
                .is_none()
        );
        assert!(
            check_write("main", BranchProtectionAction::DeleteRemote, &force_only)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn glob_handles_adversarial_stars_deterministically_without_backtracking() {
        let pattern =
            "*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/*/end";
        let branch = "a/".repeat(40) + "nope";
        assert!(!glob_match(pattern, &branch));

        let double_star_pattern = "a/**/b/**/c/**/d/**/e/**/f";
        let non_matching = "a/x/b/x/c/x/d/x/e/x/g";
        assert!(!glob_match(double_star_pattern, non_matching));
    }
}
