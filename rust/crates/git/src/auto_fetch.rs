//! Background fetch scheduling (`git.autoFetchPlan`): the effective interval a
//! user setting resolves to, the backoff after failures, and whether a fetch
//! is due now. The plan reads no repository; the host owns timers and focus.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The interval an unset (zero) setting resolves to.
pub const DEFAULT_INTERVAL_SECONDS: u64 = 5 * 60;
/// The shortest interval a setting may choose; shorter values are raised to it.
pub const MINIMUM_INTERVAL_SECONDS: u64 = 60;
/// The longest interval, and the cap on the delay after repeated failures.
pub const MAXIMUM_INTERVAL_SECONDS: u64 = 60 * 60;
/// The intervals a settings page offers, shortest first.
const CHOICES: [u64; 7] = [60, 3 * 60, 5 * 60, 10 * 60, 15 * 60, 30 * 60, 60 * 60];

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    /// The configured interval; 0 or absent means the default.
    #[serde(default)]
    interval_seconds: u64,
    /// Time since the last background fetch started, or since background
    /// fetching began for the workspace when none has run yet.
    #[serde(default)]
    elapsed_seconds: u64,
    /// Background fetches that failed in a row since the last success.
    #[serde(default)]
    consecutive_failures: u32,
    /// The last background fetch was refused credentials. Fetching stays paused
    /// until a fetch the user starts succeeds, so a stale credential is never
    /// retried on a timer.
    #[serde(default)]
    authentication_failed: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    interval_seconds: u64,
    default_interval_seconds: u64,
    choices: [u64; 7],
    paused: bool,
    due: bool,
    /// Seconds until the next background fetch is due (0 when it is due now);
    /// `None` while paused.
    delay_seconds: Option<u64>,
}

/// Handles `git.autoFetchPlan`.
pub fn auto_fetch_plan_command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid automatic fetch request")
            .with_details(error.to_string())
    })?;
    serde_json::to_value(plan(&request))
        .map_err(|_| CoreError::new(ErrorCode::Unknown, "Could not encode automatic fetch plan"))
}

fn plan(request: &Request) -> Plan {
    let interval_seconds = match request.interval_seconds {
        0 => DEFAULT_INTERVAL_SECONDS,
        seconds => seconds.clamp(MINIMUM_INTERVAL_SECONDS, MAXIMUM_INTERVAL_SECONDS),
    };
    let (paused, due, delay_seconds) = if request.authentication_failed {
        (true, false, None)
    } else {
        // Each failure doubles the wait, never past the longest interval. Six
        // doublings already reach it from the shortest, so the shift cannot overflow.
        let wait =
            (interval_seconds << request.consecutive_failures.min(6)).min(MAXIMUM_INTERVAL_SECONDS);
        let remaining = wait.saturating_sub(request.elapsed_seconds);
        (false, remaining == 0, Some(remaining))
    };
    Plan {
        interval_seconds,
        default_interval_seconds: DEFAULT_INTERVAL_SECONDS,
        choices: CHOICES,
        paused,
        due,
        delay_seconds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plans_match_the_shared_fixture() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../fixtures/git/auto-fetch-plan-v1.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            assert_eq!(
                auto_fetch_plan_command(case["request"].clone()).unwrap(),
                case["response"],
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn huge_failure_counts_stay_at_the_longest_interval() {
        let plan = plan(&Request {
            interval_seconds: 600,
            consecutive_failures: u32::MAX,
            ..Request::default()
        });
        assert_eq!(plan.delay_seconds, Some(MAXIMUM_INTERVAL_SECONDS));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let error = auto_fetch_plan_command(json!({"interval": 60})).unwrap_err();
        assert!(matches!(error.code, ErrorCode::InvalidRequest));
    }
}
