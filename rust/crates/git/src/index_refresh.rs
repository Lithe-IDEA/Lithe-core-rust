//! Bounded, silent index stat-cache refresh after read-only `git status` queries.

use super::*;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Minimum interval between routine silent index refreshes on the same worktree.
const IDLE_REFRESH_COOLDOWN: Duration = Duration::from_secs(30);
/// Shorter cooldown when `git status` latency spikes well above its clean baseline,
/// bounding rapid reads while recovering promptly after bulk stat-stale edits.
const OVERHEAD_REFRESH_COOLDOWN: Duration = Duration::from_secs(5);
/// Minimum `git status` duration before a latency jump counts as stat-dirty overhead,
/// avoiding false positives from sub-millisecond scheduling jitter.
const OVERHEAD_SPIKE_FLOOR: Duration = Duration::from_millis(6);
/// Upper bound on tracked worktree refresh states retained in memory.
const MAX_TRACKED_WORKTREES: usize = 256;

static INDEX_REFRESH_COORDINATOR: OnceLock<Mutex<RefreshCoordinator>> = OnceLock::new();

#[derive(Default)]
struct RefreshCoordinator {
    worktrees: HashMap<PathBuf, WorktreeRefreshState>,
}

#[derive(Clone, Debug)]
struct WorktreeRefreshState {
    in_flight: bool,
    last_attempt: Option<Instant>,
    baseline_status: Option<Duration>,
    last_touched: Instant,
}

impl RefreshCoordinator {
    fn ensure_capacity(&mut self, key: &Path) -> bool {
        if self.worktrees.contains_key(key) || self.worktrees.len() < MAX_TRACKED_WORKTREES {
            return true;
        }
        let oldest = self
            .worktrees
            .iter()
            .filter(|(_, state)| !state.in_flight)
            .min_by_key(|(_, state)| state.last_touched)
            .map(|(entry_key, _)| entry_key.clone());
        match oldest {
            Some(oldest_key) => {
                self.worktrees.remove(&oldest_key);
                true
            }
            None => false,
        }
    }

    fn evaluate(
        &mut self,
        key: &Path,
        status_elapsed: Duration,
        now: Instant,
        reserve: bool,
    ) -> bool {
        if !self.ensure_capacity(key) {
            return false;
        }
        let entry =
            self.worktrees
                .entry(key.to_path_buf())
                .or_insert_with(|| WorktreeRefreshState {
                    in_flight: false,
                    last_attempt: None,
                    baseline_status: None,
                    last_touched: now,
                });
        entry.last_touched = now;
        if entry.in_flight {
            return false;
        }
        let overhead_detected = entry.baseline_status.is_some_and(|baseline| {
            status_elapsed >= OVERHEAD_SPIKE_FLOOR && status_elapsed >= baseline.saturating_mul(2)
        });
        let should_run = match entry.last_attempt {
            None => true,
            Some(last) => {
                let since_last = now.saturating_duration_since(last);
                since_last >= IDLE_REFRESH_COOLDOWN
                    || (overhead_detected && since_last >= OVERHEAD_REFRESH_COOLDOWN)
            }
        };
        if !overhead_detected {
            entry.baseline_status = Some(match entry.baseline_status {
                None => status_elapsed,
                Some(baseline) if status_elapsed < baseline => status_elapsed,
                Some(baseline) => baseline + status_elapsed.saturating_sub(baseline) / 8,
            });
        }
        if should_run && reserve {
            entry.in_flight = true;
            entry.last_attempt = Some(now);
        }
        should_run
    }

    fn finish(&mut self, key: &Path, completed_at: Instant) {
        if let Some(entry) = self.worktrees.get_mut(key) {
            entry.in_flight = false;
            entry.last_attempt = Some(completed_at);
            entry.last_touched = completed_at;
        }
    }
}

struct RefreshLease {
    key: PathBuf,
}

impl Drop for RefreshLease {
    fn drop(&mut self) {
        if let Some(coordinator) = INDEX_REFRESH_COORDINATOR.get() {
            if let Ok(mut coordinator) = coordinator.lock() {
                coordinator.finish(&self.key, Instant::now());
            }
        }
    }
}

struct GitDirectories {
    git_common_dir: PathBuf,
    index_path: PathBuf,
    index_lock: PathBuf,
}

fn coordinator() -> Option<std::sync::MutexGuard<'static, RefreshCoordinator>> {
    INDEX_REFRESH_COORDINATOR
        .get_or_init(|| Mutex::new(RefreshCoordinator::default()))
        .lock()
        .ok()
}

fn resolve_git_directories(repository_root: &Path) -> Option<GitDirectories> {
    let dot_git = repository_root.join(".git");
    let metadata = match fs::metadata(&dot_git) {
        Ok(metadata) => metadata,
        // log-exempt: Expected absence: custom GIT_DIR setups without a root .git entry skip optional refresh.
        Err(_) => return None,
    };
    let (git_dir, git_common_dir) = if metadata.is_dir() {
        let dir = match canonicalize_or_original(&dot_git) {
            Ok(path) => path,
            // log-exempt: Expected absence: unresolvable .git directory skips optional refresh.
            Err(_) => return None,
        };
        (dir.clone(), dir)
    } else if metadata.is_file() {
        let contents = match fs::read_to_string(&dot_git) {
            Ok(text) => text,
            // log-exempt: Expected absence: unreadable gitfile skips optional refresh.
            Err(_) => return None,
        };
        let raw_git_dir = super::repository::resolve_gitfile_gitdir(&dot_git, &contents)?;
        let git_dir = match canonicalize_or_original(&raw_git_dir) {
            Ok(path) => path,
            // log-exempt: Expected absence: broken gitfile target skips optional refresh.
            Err(_) => return None,
        };
        let commondir_file = git_dir.join("commondir");
        let git_common_dir = match fs::read_to_string(&commondir_file) {
            Ok(text) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    git_dir.clone()
                } else {
                    let target = Path::new(trimmed);
                    let resolved = if target.is_absolute() {
                        target.to_path_buf()
                    } else {
                        git_dir.join(target)
                    };
                    canonicalize_or_original(&resolved).unwrap_or_else(|_| git_dir.clone())
                }
            }
            // log-exempt: Expected absence: standalone gitdir checkouts have no commondir file.
            Err(_) => git_dir.clone(),
        };
        (git_dir, git_common_dir)
    } else {
        return None;
    };

    Some(GitDirectories {
        index_path: git_dir.join("index"),
        index_lock: git_dir.join("index.lock"),
        git_common_dir,
    })
}

fn index_lock_exists(index_lock: &Path) -> bool {
    // log-exempt: Expected absence: unreadable lock metadata conservatively skips optional refresh.
    fs::try_exists(index_lock).unwrap_or(true)
}

/// Refreshes stale stat metadata in `.git/index` at most once per cooldown when
/// no Lithe write lease or `.git/index.lock` is active.
///
/// Read-only `git status` keeps `GIT_OPTIONAL_LOCKS=0` so it never contends on
/// user Git commands. That also prevents `git status` from updating `.git/index`
/// stat caches after tracked files are touched or rewritten with unchanged content.
pub(crate) fn maybe_refresh_index(
    repository_root: &Path,
    status_elapsed: Duration,
) -> Result<(), CoreError> {
    let key = lithe_workspace::identity_key(repository_root);
    let now = Instant::now();
    {
        let Some(mut guard) = coordinator() else {
            return Ok(());
        };
        if !guard.evaluate(&key, status_elapsed, now, false) {
            return Ok(());
        }
    }

    let Some(dirs) = resolve_git_directories(repository_root) else {
        return Ok(());
    };
    match fs::try_exists(&dirs.index_path) {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        // log-exempt: Expected absence: missing or unreadable index needs no optional stat refresh.
        Err(_) => return Ok(()),
    }
    if super::rewrite::is_active(&dirs.git_common_dir) || index_lock_exists(&dirs.index_lock) {
        return Ok(());
    }

    let _lease = {
        let Some(mut guard) = coordinator() else {
            return Ok(());
        };
        if !guard.evaluate(&key, status_elapsed, Instant::now(), true) {
            return Ok(());
        }
        RefreshLease { key }
    };

    if super::rewrite::is_active(&dirs.git_common_dir) || index_lock_exists(&dirs.index_lock) {
        return Ok(());
    }

    run_update_index_refresh(repository_root)
}

fn run_update_index_refresh(repository_root: &Path) -> Result<(), CoreError> {
    match super::process::run_git_silent_with_locks(
        repository_root,
        &["update-index", "-q", "--refresh"],
    ) {
        Ok(_output) => {
            // Exit 0 (refreshed) and 1 (dirty worktree; clean entries still refreshed)
            // are normal. Exit 128 from a racing `.git/index.lock` is silently skipped.
            // log-exempt: Already logged: command_trace records the Git process outcome.
            Ok(())
        }
        Err(error) if matches!(error.code, ErrorCode::Cancelled) => Err(error),
        Err(_) => {
            // Optional stat-cache maintenance must never surface an error on status reads.
            // log-exempt: Already logged: command_trace records the Git process outcome.
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    struct Repository(PathBuf);
    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_repo(label: &str) -> Repository {
        let root = std::env::temp_dir().join(format!(
            "lithe-index-refresh-{label}-{}-{}",
            std::process::id(),
            super::super::TEMPORARY_INDEX_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let repo = Repository(root);
        let root_str = repo.0.to_string_lossy().into_owned();
        for args in [
            &["init", "-q"][..],
            &["config", "user.name", "Refresh Test"],
            &["config", "user.email", "refresh@example.invalid"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.autocrlf", "false"],
        ] {
            let out = super::super::command(GitCommandRequest {
                root: root_str.clone(),
                arguments: args.iter().map(|s| s.to_string()).collect(),
                input: None,
            })
            .unwrap();
            assert_eq!(out.exit_code, 0, "{args:?}: {out:?}");
        }
        repo
    }

    fn git_ok(root: &Path, args: &[&str]) -> String {
        let out = super::super::command(GitCommandRequest {
            root: root.to_string_lossy().into_owned(),
            arguments: args.iter().map(|s| s.to_string()).collect(),
            input: None,
        })
        .unwrap();
        assert_eq!(out.exit_code, 0, "{args:?}: {out:?}");
        out.stdout
    }

    fn touch_with_epoch_seconds(path: &Path, secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    fn index_entry_mtime(root: &Path, file: &str) -> String {
        let out = super::super::execute_git_readonly(
            &root.to_string_lossy(),
            &[
                "ls-files".into(),
                "--debug".into(),
                "--".into(),
                file.into(),
            ],
            None,
        )
        .unwrap();
        assert_eq!(out.exit_code, 0, "{out:?}");
        out.stdout
            .lines()
            .find_map(|line| line.trim().strip_prefix("mtime: ").map(str::to_string))
            .unwrap_or_else(|| panic!("missing mtime for {file} in {}", out.stdout))
    }

    #[test]
    fn coordinator_enforces_cooldown_concurrency_overhead_and_capacity_bounds() {
        let mut coord = RefreshCoordinator::default();
        let repo = PathBuf::from("/repo/one");
        let start = Instant::now();

        // First read triggers refresh and sets in_flight.
        assert!(coord.evaluate(&repo, Duration::from_millis(2), start, true));
        // Concurrent read while in_flight is skipped.
        assert!(!coord.evaluate(
            &repo,
            Duration::from_millis(2),
            start + Duration::from_millis(1),
            true
        ));
        coord.finish(&repo, start + Duration::from_millis(5));

        // Rapid reads within 5s/30s cooldown are skipped even if latency spikes.
        assert!(!coord.evaluate(
            &repo,
            Duration::from_millis(20),
            start + Duration::from_secs(2),
            true
        ));

        // After OVERHEAD_REFRESH_COOLDOWN (5s), a latency spike triggers refresh.
        assert!(coord.evaluate(
            &repo,
            Duration::from_millis(20),
            start + Duration::from_secs(6),
            true
        ));
        coord.finish(&repo, start + Duration::from_secs(6));

        // Without a latency spike, reads within IDLE_REFRESH_COOLDOWN (30s) are skipped.
        assert!(!coord.evaluate(
            &repo,
            Duration::from_millis(2),
            start + Duration::from_secs(20),
            true
        ));

        // After IDLE_REFRESH_COOLDOWN (30s), routine idle refresh is allowed.
        assert!(coord.evaluate(
            &repo,
            Duration::from_millis(2),
            start + Duration::from_secs(37),
            true
        ));
        coord.finish(&repo, start + Duration::from_secs(37));

        // Capacity stays bounded by MAX_TRACKED_WORKTREES.
        for i in 0..(MAX_TRACKED_WORKTREES + 16) {
            let p = PathBuf::from(format!("/repo/cap-{i}"));
            let t = start + Duration::from_secs(100 + i as u64);
            assert!(coord.evaluate(&p, Duration::from_millis(2), t, true));
            coord.finish(&p, t);
        }
        assert_eq!(coord.worktrees.len(), MAX_TRACKED_WORKTREES);
    }

    #[test]
    fn status_refreshes_touched_stat_cache_and_skips_within_cooldown() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let repo = temp_repo("touch-refresh");
        let a = repo.0.join("a.txt");
        let b = repo.0.join("b.txt");
        std::fs::write(&a, "alpha\n").unwrap();
        std::fs::write(&b, "beta\n").unwrap();
        git_ok(&repo.0, &["add", "a.txt", "b.txt"]);
        git_ok(&repo.0, &["commit", "-qm", "initial"]);

        // Make a.txt stat-stale with unchanged content.
        touch_with_epoch_seconds(&a, 1_700_000_000);
        assert_ne!(index_entry_mtime(&repo.0, "a.txt"), "1700000000:0");

        let first = super::super::status(GitStatusRequest {
            root: repo.0.to_string_lossy().into_owned(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert!(first.changes.is_empty(), "{first:?}");
        assert_eq!(
            index_entry_mtime(&repo.0, "a.txt"),
            "1700000000:0",
            "silent refresh must update stale index stat mtime after status"
        );

        let index_bytes_after_first = std::fs::read(repo.0.join(".git/index")).unwrap();

        // Touch b.txt immediately within cooldown and re-read status: must not re-trigger refresh.
        touch_with_epoch_seconds(&b, 1_700_000_123);
        let second = super::super::status(GitStatusRequest {
            root: repo.0.to_string_lossy().into_owned(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert!(second.changes.is_empty(), "{second:?}");
        assert_ne!(
            index_entry_mtime(&repo.0, "b.txt"),
            "1700000123:0",
            "rapid status read within cooldown must not spawn update-index"
        );
        assert_eq!(
            std::fs::read(repo.0.join(".git/index")).unwrap(),
            index_bytes_after_first
        );
    }

    #[test]
    fn status_skips_refresh_when_index_lock_is_held_without_error_or_corruption() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let repo = temp_repo("index-lock");
        let a = repo.0.join("a.txt");
        std::fs::write(&a, "alpha\n").unwrap();
        git_ok(&repo.0, &["add", "a.txt"]);
        git_ok(&repo.0, &["commit", "-qm", "initial"]);

        touch_with_epoch_seconds(&a, 1_700_000_000);
        let original_index = std::fs::read(repo.0.join(".git/index")).unwrap();
        let lock_path = repo.0.join(".git/index.lock");
        let sentinel = b"held-by-user-git";
        std::fs::write(&lock_path, sentinel).unwrap();

        // Status read must still succeed cleanly using GIT_OPTIONAL_LOCKS=0 and skip refresh.
        let locked_status = super::super::status(GitStatusRequest {
            root: repo.0.to_string_lossy().into_owned(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert!(locked_status.changes.is_empty(), "{locked_status:?}");
        assert_eq!(std::fs::read(&lock_path).unwrap(), sentinel);
        assert_eq!(
            std::fs::read(repo.0.join(".git/index")).unwrap(),
            original_index
        );
        assert_ne!(index_entry_mtime(&repo.0, "a.txt"), "1700000000:0");

        // Even if update-index itself races with index.lock, it must skip silently without error.
        run_update_index_refresh(&repo.0).unwrap();
        assert_eq!(std::fs::read(&lock_path).unwrap(), sentinel);
        assert_eq!(
            std::fs::read(repo.0.join(".git/index")).unwrap(),
            original_index
        );

        // Once the lock is released, the next status read can refresh because skipping
        // under a lock did not burn the cooldown.
        std::fs::remove_file(&lock_path).unwrap();
        let unlocked_status = super::super::status(GitStatusRequest {
            root: repo.0.to_string_lossy().into_owned(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert!(unlocked_status.changes.is_empty(), "{unlocked_status:?}");
        assert_eq!(index_entry_mtime(&repo.0, "a.txt"), "1700000000:0");
    }

    #[test]
    fn status_skips_refresh_while_lithe_write_lease_is_active() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let repo = temp_repo("write-lease");
        let a = repo.0.join("a.txt");
        std::fs::write(&a, "alpha\n").unwrap();
        git_ok(&repo.0, &["add", "a.txt"]);
        git_ok(&repo.0, &["commit", "-qm", "initial"]);

        touch_with_epoch_seconds(&a, 1_700_000_000);
        let original_index = std::fs::read(repo.0.join(".git/index")).unwrap();

        let root_str = repo.0.to_string_lossy().into_owned();
        let lease = super::super::rewrite::RewriteLease::acquire(&root_str).unwrap();
        let during_write = super::super::status(GitStatusRequest {
            root: root_str.clone(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert!(during_write.changes.is_empty(), "{during_write:?}");
        assert_eq!(
            std::fs::read(repo.0.join(".git/index")).unwrap(),
            original_index
        );
        assert_ne!(index_entry_mtime(&repo.0, "a.txt"), "1700000000:0");

        drop(lease);
        let after_write = super::super::status(GitStatusRequest {
            root: root_str,
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert!(after_write.changes.is_empty(), "{after_write:?}");
        assert_eq!(index_entry_mtime(&repo.0, "a.txt"), "1700000000:0");
    }

    #[test]
    fn status_refreshes_clean_entries_when_another_tracked_file_is_modified() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let repo = temp_repo("dirty-worktree");
        let clean = repo.0.join("clean.txt");
        let dirty = repo.0.join("dirty.txt");
        std::fs::write(&clean, "clean\n").unwrap();
        std::fs::write(&dirty, "before\n").unwrap();
        git_ok(&repo.0, &["add", "clean.txt", "dirty.txt"]);
        git_ok(&repo.0, &["commit", "-qm", "initial"]);

        std::fs::write(&dirty, "after\n").unwrap();
        touch_with_epoch_seconds(&clean, 1_700_000_000);

        let status = super::super::status(GitStatusRequest {
            root: repo.0.to_string_lossy().into_owned(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert_eq!(status.changes.len(), 1, "{status:?}");
        assert_eq!(status.changes[0].path, "dirty.txt");
        // `git update-index -q --refresh` exits 1 because `dirty.txt` is modified,
        // while still updating `clean.txt`'s stat cache entry without surfacing an error.
        assert_eq!(index_entry_mtime(&repo.0, "clean.txt"), "1700000000:0");
    }

    #[test]
    fn linked_worktree_resolves_gitdir_commondir_and_respects_shared_write_lease() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let repo = temp_repo("linked-worktree-main");
        let tracked = repo.0.join("tracked.txt");
        std::fs::write(&tracked, "one\n").unwrap();
        git_ok(&repo.0, &["add", "tracked.txt"]);
        git_ok(&repo.0, &["commit", "-qm", "initial"]);

        let worktree = temp_repo("linked-worktree-target");
        // Replace empty repo dir with a linked worktree checked out from `repo`.
        std::fs::remove_dir_all(&worktree.0).unwrap();
        let wt_str = worktree.0.to_string_lossy().into_owned();
        git_ok(&repo.0, &["worktree", "add", "-q", "-b", "wt", &wt_str]);

        let wt_tracked = worktree.0.join("tracked.txt");
        touch_with_epoch_seconds(&wt_tracked, 1_700_000_000);

        // A write lease on the main checkout shares the same git common dir and must pause refresh.
        let main_root = repo.0.to_string_lossy().into_owned();
        let lease = super::super::rewrite::RewriteLease::acquire(&main_root).unwrap();
        let paused = super::super::status(GitStatusRequest {
            root: wt_str.clone(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert!(paused.changes.is_empty(), "{paused:?}");
        assert_ne!(
            index_entry_mtime(&worktree.0, "tracked.txt"),
            "1700000000:0"
        );

        drop(lease);
        let refreshed = super::super::status(GitStatusRequest {
            root: wt_str,
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
        })
        .unwrap();
        assert!(refreshed.changes.is_empty(), "{refreshed:?}");
        assert_eq!(
            index_entry_mtime(&worktree.0, "tracked.txt"),
            "1700000000:0"
        );
    }
}
