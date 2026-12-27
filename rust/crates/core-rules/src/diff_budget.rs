//! Deterministic per-file character budgeting for bounded Git diff inputs.
//!
//! Keeps large diffs on the host by computing the exact prefix length each file
//! may contribute within an overall character budget.

use serde::Serialize;

/// The diff prefix one file may send, in characters, and whether that cuts the diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct InputBudget {
    /// Characters of the file's diff that fit in its share of the total budget.
    pub characters: usize,
    /// Whether the prefix is shorter than the whole diff.
    pub truncated: bool,
}

/// Running allocation state shared between the JSON boundary and typed planners.
pub struct DiffBudget {
    remaining: usize,
    files_remaining: usize,
}

impl DiffBudget {
    /// Starts a budget of `maximum` characters across `files` files.
    pub fn new(maximum: usize, files: usize) -> Self {
        Self {
            remaining: maximum,
            files_remaining: files,
        }
    }

    /// Returns the maximum characters available for the next file.
    pub fn available(&self) -> usize {
        self.remaining / self.files_remaining
    }

    /// Records that the next file consumed `characters` of the budget.
    pub fn consume(&mut self, characters: usize) {
        self.remaining -= characters;
        self.files_remaining -= 1;
    }
}

/// Splits `maximum` diff characters across files of the given `lengths`.
///
/// Keeps large editor-owned diffs on the host: only the Core-selected prefixes cross the
/// boundary. Fails with `AI_COMMIT_INVALID_OPTIONS` outside 8,000–120,000 characters or above
/// 1,000 files, and with `AI_COMMIT_EMPTY_DIFF` when `lengths` is empty.
pub fn commit_input_budget(
    maximum: usize,
    lengths: &[usize],
) -> Result<Vec<InputBudget>, &'static str> {
    if !(8_000..=120_000).contains(&maximum) || lengths.len() > 1_000 {
        return Err("AI_COMMIT_INVALID_OPTIONS");
    }
    if lengths.is_empty() {
        return Err("AI_COMMIT_EMPTY_DIFF");
    }
    let mut budget = DiffBudget::new(maximum, lengths.len());
    Ok(lengths
        .iter()
        .map(|length| {
            let characters = (*length).min(budget.available());
            budget.consume(characters);
            InputBudget {
                characters,
                truncated: characters < *length,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{commit_input_budget, InputBudget};

    #[test]
    fn budgets_redistribute_unused_characters_to_later_files() {
        let budgets = commit_input_budget(8_000, &[1_000, 10_000]).unwrap();
        assert_eq!(
            budgets,
            vec![
                InputBudget {
                    characters: 1_000,
                    truncated: false,
                },
                InputBudget {
                    characters: 7_000,
                    truncated: true,
                },
            ]
        );
    }

    #[test]
    fn rejects_empty_or_out_of_bounds_inputs() {
        assert_eq!(commit_input_budget(8_000, &[]), Err("AI_COMMIT_EMPTY_DIFF"));
        assert_eq!(
            commit_input_budget(7_999, &[10]),
            Err("AI_COMMIT_INVALID_OPTIONS")
        );
        assert_eq!(
            commit_input_budget(120_001, &[10]),
            Err("AI_COMMIT_INVALID_OPTIONS")
        );
        assert_eq!(
            commit_input_budget(8_000, &[1; 1_001]),
            Err("AI_COMMIT_INVALID_OPTIONS")
        );
    }
}
