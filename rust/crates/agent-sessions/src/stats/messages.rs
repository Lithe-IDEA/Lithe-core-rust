//! Messages per hour or local day.
//!
//! A message is a searchable span the agent's plugin reported, as
//! [`SessionStore::for_each_message_time`](crate::SessionStore::for_each_message_time)
//! visits them: the prompts and replies of each session's own file, at the
//! time the plugin gave them.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{civil_date, hour_start, GroupBy, GroupKey, OverviewQuery};

/// How many messages one time bucket holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageCount {
    /// The bucket, shaped like a summary's `hour` or `day` key.
    pub key: GroupKey,
    /// Messages written in it.
    pub messages: u64,
}

/// How [`MessageCounter`] finds the bucket of a time.
#[derive(Debug, Clone, Copy)]
enum Bucket<'a> {
    Hour { anchor_ms: i64 },
    Day { utc_offset_seconds: i32 },
    Calendar(&'a OverviewQuery),
}

/// Counts message times into hour or day buckets one at a time; it keeps one
/// count per occupied bucket.
#[derive(Debug)]
pub struct MessageCounter<'a> {
    bucket: Bucket<'a>,
    counts: BTreeMap<GroupKey, u64>,
}

impl<'a> MessageCounter<'a> {
    /// A counter that buckets like `group_by`, which must be `hour` or `day`;
    /// a day follows `calendar` when given, so it matches an overview's days
    /// across offset changes. `None` for any other grouping.
    pub fn new(group_by: GroupBy, calendar: Option<&'a OverviewQuery>) -> Option<Self> {
        let bucket = match (group_by, calendar) {
            (GroupBy::Hour { anchor_ms }, _) => Bucket::Hour { anchor_ms },
            (GroupBy::Day { .. }, Some(calendar)) => Bucket::Calendar(calendar),
            (GroupBy::Day { utc_offset_seconds }, None) => Bucket::Day { utc_offset_seconds },
            _ => return None,
        };
        Some(Self {
            bucket,
            counts: BTreeMap::new(),
        })
    }

    /// Counts a message written at `at_ms`.
    pub fn add(&mut self, at_ms: i64) {
        let key = match self.bucket {
            Bucket::Hour { anchor_ms } => GroupKey::Hour {
                start_ms: hour_start(at_ms, anchor_ms),
            },
            Bucket::Day { utc_offset_seconds } => GroupKey::Day {
                date: civil_date(at_ms, utc_offset_seconds),
            },
            Bucket::Calendar(calendar) => GroupKey::Day {
                date: calendar.day(at_ms).2,
            },
        };
        *self.counts.entry(key).or_default() += 1;
    }

    /// The occupied buckets, oldest first.
    pub fn finish(self) -> Vec<MessageCount> {
        self.counts
            .into_iter()
            .map(|(key, messages)| MessageCount { key, messages })
            .collect()
    }
}
