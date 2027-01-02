//! Trigrams of file contents, and the files that hold each.

use crate::file_scan::scan_batch;
use lithe_protocol::CoreError;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Trigrams are spread over this many maps, which are filled at the same time.
const SHARDS: usize = 16;
/// Spreads neighbouring trigrams over the whole range of a hash (2^32 and 2^64 over the golden
/// ratio).
const SPREAD_32: u32 = 0x9E37_79B1;
const SPREAD_64: u64 = 0x9E37_79B9_7F4A_7C15;

/// Hashes a trigram with one multiplication. An index holds tens of millions of them, and they
/// come from the user's own files, so the default hash's resistance to chosen keys only costs.
#[derive(Default)]
struct TrigramHasher(u64);

impl Hasher for TrigramHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u32(u32::from(byte));
        }
    }

    fn write_u32(&mut self, value: u32) {
        let spread = (self.0 ^ u64::from(value)).wrapping_mul(SPREAD_64);
        self.0 = spread ^ (spread >> 32);
    }
}

/// The ascending ids of the files that hold one trigram: each as its distance from the one
/// before, in groups of seven bits. Most distances take one byte, where an id takes four.
#[derive(Default)]
struct Posting {
    /// One more than the last id, 0 for none.
    next: u32,
    count: u32,
    bytes: Vec<u8>,
}

impl Posting {
    /// Adds `id`, which is greater than every id so far.
    fn push(&mut self, id: u32) {
        let mut distance = id - self.next;
        while distance >= 0x80 {
            self.bytes.push(distance as u8 | 0x80);
            distance >>= 7;
        }
        self.bytes.push(distance as u8);
        self.next = id + 1;
        self.count += 1;
    }

    fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        let mut bytes = self.bytes.iter();
        let mut next = 0u32;
        std::iter::from_fn(move || {
            let (mut distance, mut shift) = (0u32, 0);
            loop {
                let byte = *bytes.next()?;
                distance |= u32::from(byte & 0x7F) << shift;
                if byte < 0x80 {
                    break;
                }
                shift += 7;
            }
            let id = next + distance;
            next = id + 1;
            Some(id)
        })
    }
}

type Shard = HashMap<u32, Posting, BuildHasherDefault<TrigramHasher>>;

fn shard_of(trigram: u32) -> usize {
    (trigram.wrapping_mul(SPREAD_32) >> 28) as usize
}

/// The trigrams of one file, those of the same shard next to each other.
pub(super) struct FileTrigrams {
    trigrams: Vec<u32>,
    /// Where the trigrams of each shard end.
    ends: [u32; SHARDS],
}

impl FileTrigrams {
    pub(super) fn of(text: &str) -> Self {
        let unordered = unique_trigrams(text);
        let mut counts = [0u32; SHARDS];
        for &trigram in &unordered {
            counts[shard_of(trigram)] += 1;
        }
        let (mut next, mut ends) = ([0u32; SHARDS], [0u32; SHARDS]);
        let mut end = 0;
        for (shard, count) in counts.into_iter().enumerate() {
            next[shard] = end;
            end += count;
            ends[shard] = end;
        }
        let mut trigrams = vec![0; unordered.len()];
        for trigram in unordered {
            let at = &mut next[shard_of(trigram)];
            trigrams[*at as usize] = trigram;
            *at += 1;
        }
        Self { trigrams, ends }
    }

    fn shard(&self, shard: usize) -> &[u32] {
        let start = if shard == 0 { 0 } else { self.ends[shard - 1] };
        &self.trigrams[start as usize..self.ends[shard] as usize]
    }
}

/// Which files hold each trigram.
pub(super) struct Postings {
    /// What the files held when the index was built. Each thread that adds files locks the
    /// shards it fills.
    built: Vec<Mutex<Shard>>,
    /// The trigrams, ascending, of each file that was read again, added or removed since. They
    /// take the place of what `built` says about the file.
    changed: BTreeMap<u32, Vec<u32>>,
}

impl Default for Postings {
    fn default() -> Self {
        Self {
            built: (0..SHARDS).map(|_| Mutex::default()).collect(),
            changed: BTreeMap::new(),
        }
    }
}

impl Postings {
    /// Adds the files of a new index, whose ids start at `first` and follow those already added.
    pub(super) fn append(
        &self,
        first: u32,
        files: &[FileTrigrams],
        workers: usize,
    ) -> Result<(), CoreError> {
        self.for_each_shard(workers, |shard, postings| {
            for (id, file) in (first..).zip(files) {
                for &trigram in file.shard(shard) {
                    postings.entry(trigram).or_default().push(id);
                }
            }
        })
    }

    /// Gives back the memory reserved for files that did not come.
    pub(super) fn finish(&self, workers: usize) -> Result<(), CoreError> {
        self.for_each_shard(workers, |_, postings| {
            postings.shrink_to_fit();
            for posting in postings.values_mut() {
                posting.bytes.shrink_to_fit();
            }
        })
    }

    fn for_each_shard(
        &self,
        workers: usize,
        work: impl Fn(usize, &mut Shard) + Sync,
    ) -> Result<(), CoreError> {
        let shards: Vec<_> = self.built.iter().enumerate().collect();
        scan_batch(&shards, workers, |(shard, postings)| {
            work(*shard, &mut lock(postings));
            Ok(())
        })
        .map(drop)
    }

    /// Replaces what the file `id` holds; nothing for a file that went away.
    pub(super) fn replace(&mut self, id: u32, mut trigrams: Vec<u32>) {
        trigrams.sort_unstable();
        self.changed.insert(id, trigrams);
    }

    /// The files that hold all of `trigrams`, ascending.
    pub(super) fn files_with_all(&self, trigrams: &[u32]) -> Vec<u32> {
        let mut files = self.built_with_all(trigrams);
        if self.changed.is_empty() {
            return files;
        }
        files.retain(|id| !self.changed.contains_key(id));
        let changed = self.changed.iter().filter(|(_, held)| {
            let mut wanted = trigrams.iter();
            wanted.all(|trigram| held.binary_search(trigram).is_ok())
        });
        files.extend(changed.map(|(id, _)| id));
        files.sort_unstable();
        files
    }

    fn built_with_all(&self, trigrams: &[u32]) -> Vec<u32> {
        let mut rarest_first = Vec::with_capacity(trigrams.len());
        for &trigram in trigrams {
            match lock(&self.built[shard_of(trigram)]).get(&trigram) {
                Some(posting) => rarest_first.push((posting.count, trigram)),
                None => return Vec::new(),
            }
        }
        rarest_first.sort_unstable();
        let mut files: Option<Vec<u32>> = None;
        for (_, trigram) in rarest_first {
            let shard = lock(&self.built[shard_of(trigram)]);
            let mut holders = shard.get(&trigram).into_iter().flat_map(Posting::ids);
            let Some(files) = &mut files else {
                files = Some(holders.collect());
                continue;
            };
            let mut at = holders.next();
            files.retain(|&id| {
                while at.is_some_and(|other| other < id) {
                    at = holders.next();
                }
                at == Some(id)
            });
            if files.is_empty() {
                break;
            }
        }
        files.unwrap_or_default()
    }

    /// How many pairs of a trigram and a file are kept, those a changed file replaced included.
    pub(super) fn len(&self) -> usize {
        let built = self.built.iter().map(|shard| {
            let shard = lock(shard);
            shard.values().map(|p| p.count as usize).sum::<usize>()
        });
        built.sum::<usize>() + self.changed.values().map(Vec::len).sum::<usize>()
    }
}

/// A thread that panics while it fills a shard ends the build, so no later reader sees the rest.
fn lock(shard: &Mutex<Shard>) -> MutexGuard<'_, Shard> {
    shard.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A text at least this long marks the trigrams it has seen in a table. Less is sorted.
const MARKED_LENGTH: usize = 4096;

thread_local! {
    /// One bit for each trigram, all clear between two calls. Only long texts need it, and a
    /// thread that reads many of them keeps it.
    static SEEN: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// Each trigram of the lowercase of `text` once, in no particular order.
pub(super) fn unique_trigrams(text: &str) -> Vec<u32> {
    if text.is_ascii() {
        return unique_windows(
            text.bytes().map(|byte| byte.to_ascii_lowercase()),
            text.len(),
        );
    }
    let lowercase = text.to_lowercase();
    unique_windows(lowercase.bytes(), lowercase.len())
}

fn unique_windows(bytes: impl Iterator<Item = u8>, length: usize) -> Vec<u32> {
    let mut window = 0u32;
    let windows = bytes
        .map(|byte| {
            window = ((window << 8) | u32::from(byte)) & 0xFF_FFFF;
            window
        })
        .skip(2);
    if length < MARKED_LENGTH {
        let mut trigrams = windows.collect::<Vec<_>>();
        trigrams.sort_unstable();
        trigrams.dedup();
        return trigrams;
    }
    SEEN.with_borrow_mut(|seen| {
        seen.resize((1 << 24) / 64, 0);
        let mut trigrams = Vec::new();
        for trigram in windows {
            let (word, bit) = (trigram as usize / 64, 1u64 << (trigram % 64));
            if seen[word] & bit == 0 {
                seen[word] |= bit;
                trigrams.push(trigram);
            }
        }
        for &trigram in &trigrams {
            seen[trigram as usize / 64] = 0;
        }
        trigrams.shrink_to_fit();
        trigrams
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(mut trigrams: Vec<u32>) -> Vec<u32> {
        trigrams.sort_unstable();
        trigrams
    }

    #[test]
    fn short_and_long_texts_have_the_trigrams_of_their_lowercase() {
        for text in ["", "ab", "Abc", "aBcABC", "\u{130}x\u{212A}y", "中文 Text"] {
            // Repeating adds no trigram that the seam between two copies does not have.
            for text in [text.to_string(), text.repeat(3000)] {
                let lowercase = text.to_lowercase();
                let expected: std::collections::BTreeSet<u32> = lowercase
                    .as_bytes()
                    .windows(3)
                    .map(|w| u32::from_be_bytes([0, w[0], w[1], w[2]]))
                    .collect();
                // Twice, as the table of a long text has to be clear again.
                for _ in 0..2 {
                    assert!(sorted(unique_trigrams(&text))
                        .into_iter()
                        .eq(expected.clone()));
                }
            }
        }
    }

    /// The files of `texts` that hold all trigrams of `query`.
    fn holders(texts: &[String], query: &str) -> Vec<u32> {
        let wanted = unique_trigrams(query);
        (0..texts.len() as u32)
            .filter(|&id| {
                let held = unique_trigrams(&texts[id as usize]);
                wanted.iter().all(|trigram| held.contains(trigram))
            })
            .collect()
    }

    #[test]
    fn files_are_found_by_their_trigrams_in_order() {
        // Rare words leave distances of one, two and three bytes between two files.
        let texts: Vec<String> = (0..40_000)
            .map(|id| match id {
                0 | 150 | 20_000 | 39_999 => "fn rarest() {}".to_string(),
                id if id % 3 == 0 => "let common = value;".to_string(),
                _ => String::new(),
            })
            .collect();
        for workers in [1, 4, 64] {
            let postings = Postings::default();
            let mut first = 0;
            for batch in texts.chunks(1024) {
                let files: Vec<_> = batch.iter().map(|text| FileTrigrams::of(text)).collect();
                postings.append(first, &files, workers).unwrap();
                first += batch.len() as u32;
            }
            postings.finish(workers).unwrap();
            for query in ["rarest", "common", "fn r", "rarest common", "absent"] {
                let found = postings.files_with_all(&unique_trigrams(query));
                assert_eq!(found, holders(&texts, query), "{query}");
            }
            let pairs: usize = texts.iter().map(|text| unique_trigrams(text).len()).sum();
            assert_eq!(postings.len(), pairs);
        }
    }

    #[test]
    fn a_changed_file_is_found_by_what_it_holds_now() {
        let mut postings = Postings::default();
        let files = ["alpha beta", "beta gamma", "gamma"].map(FileTrigrams::of);
        postings.append(0, &files, 1).unwrap();
        postings.replace(2, unique_trigrams("delta beta"));
        postings.replace(0, unique_trigrams("delta beta"));
        postings.replace(7, unique_trigrams("delta"));
        let found = |postings: &Postings, query| postings.files_with_all(&unique_trigrams(query));
        assert_eq!(found(&postings, "delta"), [0, 2, 7]);
        assert_eq!(found(&postings, "beta"), [0, 1, 2]);
        assert_eq!(found(&postings, "delta beta"), [0, 2]);
        assert_eq!(found(&postings, "gamma"), [1]);
        assert!(found(&postings, "alpha").is_empty());
        postings.replace(1, Vec::new());
        postings.replace(7, unique_trigrams("alpha"));
        assert!(found(&postings, "gamma").is_empty());
        assert_eq!(found(&postings, "alpha"), [7]);
    }
}
