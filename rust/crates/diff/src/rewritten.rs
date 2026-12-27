//! Conservative correspondence between the two sides of a replaced block, for
//! callers that attribute history rather than draw rows.
//!
//! [`crate::pair_lines`] always finds some alignment, because a side-by-side
//! view must place every line. Attributing a line to the wrong predecessor is
//! worse than not attributing it, so this module pairs two lines only when each
//! is clearly the other's best match and reports why any other line is left out.

use crate::{MAX_ALIGNMENT_CELLS, MAX_INLINE_CHARS};

/// Least similarity of the only removed and the only added line of a block.
/// Nothing competes for the pairing, so half of the line may have changed.
const MIN_LONE_SIMILARITY: f32 = 0.5;

/// Least similarity of a pair inside a block of several lines.
const MIN_BLOCK_SIMILARITY: f32 = 0.6;

/// How far a pair must lead every rival that shares one of its lines.
const MIN_LEAD: f32 = 0.15;

/// Share of the shorter line's bigrams found in the longer one at which the
/// shorter line reads as a piece of it, as when a statement is split or joined.
const MIN_FRAGMENT_SHARE: f32 = 0.8;

/// Shortest trimmed line, in characters, that can be a piece of another one.
/// Braces and other punctuation occur inside almost every line.
const MIN_FRAGMENT_CHARS: usize = 4;

/// What one added line of a replaced block is, relative to the removed lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewrittenLine {
    /// The edited form of the removed line at this index.
    Paired(usize),
    /// A new line: every removed line is accounted for by another added line.
    Inserted,
    /// Several removed or added lines fit equally well (duplicates, a split or
    /// joined statement), or the block is too large to compare.
    Ambiguous,
    /// No removed line resembles it.
    Dissimilar,
}

/// A trimmed line prepared once for all of its comparisons.
struct Candidate<'a> {
    text: &'a str,
    chars: usize,
    /// Adjacent character pairs, sorted so two lines compare in one merge pass.
    bigrams: Vec<[char; 2]>,
}

impl<'a> Candidate<'a> {
    fn new(line: &'a str) -> Self {
        let text = line.trim();
        let chars: Vec<char> = text.chars().collect();
        let mut bigrams: Vec<[char; 2]> = match chars.as_slice() {
            // A single character counts as one bigram, as in `line_similarity`.
            [only] => vec![[*only, *only]],
            _ => chars.windows(2).map(|pair| [pair[0], pair[1]]).collect(),
        };
        bigrams.sort_unstable();
        Self {
            text,
            chars: chars.len(),
            bigrams,
        }
    }

    fn is_blank(&self) -> bool {
        self.text.is_empty()
    }
}

/// How one removed line relates to one added line.
#[derive(Clone, Copy, Default)]
struct Affinity {
    /// Dice coefficient of the bigrams, 1 for lines equal up to indentation.
    similarity: f32,
    /// The shorter line reads as a piece of the longer one.
    fragment: bool,
}

fn affinity(left: &Candidate, right: &Candidate) -> Affinity {
    if left.is_blank() || right.is_blank() {
        return Affinity::default();
    }
    let (mut i, mut j, mut shared) = (0, 0, 0usize);
    while i < left.bigrams.len() && j < right.bigrams.len() {
        match left.bigrams[i].cmp(&right.bigrams[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let shorter = left.bigrams.len().min(right.bigrams.len());
    Affinity {
        similarity: if left.text == right.text {
            1.0
        } else {
            (2 * shared) as f32 / (left.bigrams.len() + right.bigrams.len()) as f32
        },
        fragment: left.chars.min(right.chars) >= MIN_FRAGMENT_CHARS
            && shared as f32 >= MIN_FRAGMENT_SHARE * shorter as f32,
    }
}

/// Classifies every added line of a block that replaced `removed`. The answer
/// has one entry per added line, and no removed line is paired twice.
pub fn match_rewritten_lines(removed: &[&str], added: &[&str]) -> Vec<RewrittenLine> {
    if removed.is_empty() {
        return vec![RewrittenLine::Inserted; added.len()];
    }
    let too_long = |line: &&str| line.chars().count() > MAX_INLINE_CHARS;
    if removed.len() * added.len() > MAX_ALIGNMENT_CELLS
        || removed.iter().any(too_long)
        || added.iter().any(too_long)
    {
        return vec![RewrittenLine::Ambiguous; added.len()];
    }
    let old: Vec<Candidate> = removed.iter().map(|line| Candidate::new(line)).collect();
    let new: Vec<Candidate> = added.iter().map(|line| Candidate::new(line)).collect();
    let table: Vec<Vec<Affinity>> = old
        .iter()
        .map(|left| new.iter().map(|right| affinity(left, right)).collect())
        .collect();
    let lone = old.len() == 1 && new.len() == 1;
    let floor = if lone {
        MIN_LONE_SIMILARITY
    } else {
        MIN_BLOCK_SIMILARITY
    };

    let pairs: Vec<Option<usize>> = (0..new.len())
        .map(|j| {
            let i = (0..old.len())
                .max_by(|a, b| table[*a][j].similarity.total_cmp(&table[*b][j].similarity))?;
            let best = table[i][j].similarity;
            // A lone line grown or cut in place, as a call that gains its
            // arguments, holds the other whole however little they share.
            if best < floor && !(lone && table[i][j].fragment) {
                return None;
            }
            let rivals = |other: &Affinity| {
                if old[i].text == new[j].text {
                    // An unchanged text is only in doubt beside its duplicate.
                    other.similarity >= 1.0
                } else {
                    other.fragment || other.similarity > best - MIN_LEAD
                }
            };
            let contested = (0..new.len()).any(|k| k != j && rivals(&table[i][k]))
                || (0..old.len()).any(|k| k != i && rivals(&table[k][j]));
            (!contested).then_some(i)
        })
        .collect();

    let accounted = (0..old.len()).all(|i| old[i].is_blank() || pairs.contains(&Some(i)));
    let has_blank = old.iter().any(Candidate::is_blank);
    pairs
        .iter()
        .enumerate()
        .map(|(j, pair)| {
            if let Some(i) = pair {
                return RewrittenLine::Paired(*i);
            }
            if new[j].is_blank() {
                return if has_blank {
                    RewrittenLine::Ambiguous
                } else {
                    RewrittenLine::Inserted
                };
            }
            let piece = table.iter().any(|row| row[j].fragment);
            if accounted && !piece {
                RewrittenLine::Inserted
            } else if piece || table.iter().any(|row| row[j].similarity >= floor) {
                RewrittenLine::Ambiguous
            } else {
                RewrittenLine::Dissimilar
            }
        })
        .collect()
}

/// The index of the line most like `target`, the first of equals. `None` when
/// nothing resembles it at all.
pub fn closest_line(lines: &[&str], target: &str) -> Option<usize> {
    let bounded = |line: &str| line.chars().count() <= MAX_INLINE_CHARS;
    if !bounded(target) {
        return None;
    }
    let target = Candidate::new(target);
    let mut best = (0.0, None);
    for (index, line) in lines.iter().enumerate() {
        if bounded(line) {
            let similarity = affinity(&Candidate::new(line), &target).similarity;
            if similarity > best.0 {
                best = (similarity, Some(index));
            }
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::{closest_line, match_rewritten_lines, RewrittenLine::*};

    #[test]
    fn pairs_a_small_edit_of_a_lone_line() {
        for (before, after) in [
            ("int timeout = 30;", "int timeout = 31;"),
            ("x=1", "x=2"),
            ("connect();", "connect(host, port, timeout);"),
            ("    return value", "\t\treturn value"),
        ] {
            assert_eq!(
                match_rewritten_lines(&[before], &[after]),
                vec![Paired(0)],
                "{before:?} -> {after:?}"
            );
        }
        assert_eq!(
            match_rewritten_lines(&["int timeout = 30;"], &["client.open();"]),
            vec![Dissimilar]
        );
    }

    #[test]
    fn finds_the_line_most_like_a_target() {
        let lines = ["int a = 1;", "int b = 1;", "int b = 1;"];
        assert_eq!(closest_line(&lines, "int b = 2;"), Some(1));
        assert_eq!(closest_line(&lines, "zzz"), None);
        assert_eq!(closest_line(&[], "int b = 2;"), None);
    }

    #[test]
    fn separates_an_edit_from_the_lines_inserted_around_it() {
        assert_eq!(
            match_rewritten_lines(
                &["int timeout = 30;"],
                &["// seconds", "", "int timeout = 31;", "log();"]
            ),
            vec![Inserted, Inserted, Paired(0), Inserted]
        );
    }

    #[test]
    fn pairs_every_line_of_a_block_edited_in_place() {
        assert_eq!(
            match_rewritten_lines(
                &["int retries = 3;", "String host = \"a\";"],
                &["int retries = 5;", "String host = \"b\";"]
            ),
            vec![Paired(0), Paired(1)]
        );
    }

    #[test]
    fn keeps_a_reliable_pair_beside_an_unrelated_rewrite() {
        assert_eq!(
            match_rewritten_lines(
                &["int retries = 3;", "client.open(host);"],
                &["int retries = 5;", "while (pending) {"]
            ),
            vec![Paired(0), Dissimilar]
        );
    }

    #[test]
    fn refuses_duplicates_splits_and_joins() {
        assert_eq!(
            match_rewritten_lines(&["x = 1;", "x = 1;"], &["x = 2;", "x = 2;"]),
            vec![Ambiguous, Ambiguous]
        );
        assert_eq!(
            match_rewritten_lines(
                &["connect(primaryHost, port);"],
                &["connect(primaryHost,", "    port);"]
            ),
            vec![Ambiguous, Ambiguous]
        );
        assert_eq!(
            match_rewritten_lines(
                &["connect(primaryHost,", "    port);"],
                &["connect(primaryHost, port);"]
            ),
            vec![Ambiguous]
        );
    }

    #[test]
    fn refuses_blocks_and_lines_beyond_the_budget() {
        let lines: Vec<String> = (0..65).map(|line| format!("line {line}")).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert!(match_rewritten_lines(&lines, &lines)
            .iter()
            .all(|line| *line == Ambiguous));
        let long = "a".repeat(crate::MAX_INLINE_CHARS + 1);
        assert_eq!(match_rewritten_lines(&[&long], &["a"]), vec![Ambiguous]);
    }
}
