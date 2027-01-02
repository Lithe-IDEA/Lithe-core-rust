//! Reading many workspace files on several threads, with the results in the order of the files.

use lithe_protocol::{cancellation, CoreError};
use lithe_workspace as workspace;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The most files one batch holds. Cancellation is noticed between two batches.
pub(crate) const MAX_SCAN_BATCH: usize = 1024;
/// More threads than this read no faster and leave none for the rest of the application.
const MAX_SCAN_WORKERS: usize = 8;

/// How many threads read the files somebody waits for. A workspace on another host is read
/// through the host the calling thread holds.
pub(crate) fn scan_workers() -> usize {
    if workspace::current().is_some() {
        1
    } else {
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_SCAN_WORKERS)
    }
}

/// How many threads do work in the background: half as many, so the window and the language
/// servers keep the others.
pub(crate) fn background_workers() -> usize {
    scan_workers().div_ceil(2)
}

/// Runs `scan` for every item of `batch`, on `workers` threads when the batch is worth them, and
/// returns the results in the order of `batch`.
pub(crate) fn scan_batch<I: Sync, T: Send>(
    batch: &[I],
    workers: usize,
    scan: impl Fn(&I) -> Result<T, CoreError> + Sync,
) -> Result<Vec<T>, CoreError> {
    cancellation::check()?;
    if workers > 1 && batch.len() >= 2 * workers {
        return scan_on_threads(batch, workers, scan);
    }
    batch
        .iter()
        .map(|item| {
            cancellation::check()?;
            scan(item)
        })
        .collect()
}

/// Runs `scan` for every item of `batch` on `workers` threads and returns the results in the
/// order of `batch`. The threads hold no cancellation scope and no workspace host: the caller
/// checks for cancellation between batches and reads a workspace on another host itself.
pub(crate) fn scan_on_threads<I: Sync, T: Send>(
    batch: &[I],
    workers: usize,
    scan: impl Fn(&I) -> Result<T, CoreError> + Sync,
) -> Result<Vec<T>, CoreError> {
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<Result<T, CoreError>>> = Vec::new();
    results.resize_with(batch.len(), || None);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = batch.get(at) else {
                            return done;
                        };
                        done.push((at, scan(item)));
                    }
                })
            })
            .collect();
        for handle in handles {
            match handle.join() {
                Ok(done) => {
                    for (at, result) in done {
                        results[at] = Some(result);
                    }
                }
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });
    results
        .into_iter()
        .map(|result| result.expect("every item of the batch was scanned"))
        .collect()
}
