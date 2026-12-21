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

    fn is_due(entry: &WorktreeRefreshState, overhead_detected: bool, now: Instant) -> bool {
        if entry.in_flight {
            return false;
        }
        match entry.last_attempt {
            None => true,
            Some(last) => {
                let since_last = now.saturating_duration_since(last);
                since_last >= IDLE_REFRESH_COOLDOWN
                    || (overhead_detected && since_last >= OVERHEAD_REFRESH_COOLDOWN)
            }
        }
    }

    fn overhead_detected(entry: &WorktreeRefreshState, status_elapsed: Duration) -> bool {
        entry.baseline_status.is_some_and(|baseline| {
            status_elapsed >= OVERHEAD_SPIKE_FLOOR && status_elapsed >= baseline.saturating_mul(2)
        })
    }

    /// Updates `baseline_status` once per status read and reports whether a refresh is due.
    fn record_and_should_refresh(
        &mut self,
        key: &Path,
        status_elapsed: Duration,
        now: Instant,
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
        let overhead_detected = Self::overhead_detected(entry, status_elapsed);
        let should_run = Self::is_due(entry, overhead_detected, now);
        if !overhead_detected {
            entry.baseline_status = Some(match entry.baseline_status {
                None => status_elapsed,
                Some(baseline) if status_elapsed < baseline => status_elapsed,
                Some(baseline) => baseline + status_elapsed.saturating_sub(baseline) / 8,
            });
        }
        should_run
    }

    /// Reserves the in-flight slot without mutating `baseline_status` again.
    /// Returns the previous `last_attempt` so a cancelled or skipped lease restores it.
    fn try_reserve(
        &mut self,
        key: &Path,
        status_elapsed: Duration,
        now: Instant,
    ) -> Option<Option<Instant>> {
        let entry = self.worktrees.get_mut(key)?;
        entry.last_touched = now;
        let overhead_detected = Self::overhead_detected(entry, status_elapsed);
        if !Self::is_due(entry, overhead_detected, now) {
            return None;
        }
        let previous_last_attempt = entry.last_attempt;
        entry.in_flight = true;
        entry.last_attempt = Some(now);
        Some(previous_last_attempt)
    }

    fn finish(&mut self, key: &Path, last_attempt: Option<Instant>, finished_at: Instant) {
        if let Some(entry) = self.worktrees.get_mut(key) {
            entry.in_flight = false;
            entry.last_attempt = last_attempt;
            entry.last_touched = finished_at;
        }
    }
}

struct RefreshLease {
    key: PathBuf,
    previous_last_attempt: Option<Instant>,
    executed: bool,
}

impl Drop for RefreshLease {
    fn drop(&mut self) {
        if let Some(coordinator) = INDEX_REFRESH_COORDINATOR.get() {
            if let Ok(mut coordinator) = coordinator.lock() {
                let now = Instant::now();
                let last_attempt = if self.executed {
                    Some(now)
                } else {
                    self.previous_last_attempt
                };
                coordinator.finish(&self.key, last_attempt, now);
            }
        }
    }
}

struct GitDirectories {
    git_common_dir: PathBuf,
    git_dir: PathBuf,
    index_path: PathBuf,
    index_lock: PathBuf,
}

fn coordinator() -> Option<std::sync::MutexGuard<'static, RefreshCoordinator>> {
    INDEX_REFRESH_COORDINATOR
        .get_or_init(|| Mutex::new(RefreshCoordinator::default()))
        .lock()
        .ok()
}

fn transport_core_error(error: std::io::Error) -> CoreError {
    if let Err(cancelled) = lithe_protocol::cancellation::check() {
        return cancelled;
    }
    if error.kind() == std::io::ErrorKind::TimedOut {
        CoreError::new(ErrorCode::TimedOut, error.to_string())
    } else {
        CoreError::from(error)
    }
}

fn log_io_failure(stage: &str, error: &std::io::Error) {
    lithe_diagnostics::core_events::recovery_failed(
        "vcs.index_refresh.failed",
        stage,
        &format!("{:?}", error.kind()),
        "io",
    );
}

fn canonicalize_git_dir(path: &Path, stage: &str) -> Result<Option<PathBuf>, CoreError> {
    match canonicalize_simplified(path) {
        Ok(resolved) => Ok(Some(resolved)),
        Err(error) if fs::is_transport_failure(&error) => Err(transport_core_error(error)),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            // log-exempt: Expected absence: missing or unresolvable Git directory skips optional refresh.
            Ok(None)
        }
        Err(error) => {
            log_io_failure(stage, &error);
            Ok(None)
        }
    }
}

fn resolve_git_directories(repository_root: &Path) -> Result<Option<GitDirectories>, CoreError> {
    let dot_git = repository_root.join(".git");
    let metadata = match fs::metadata(&dot_git) {
        Ok(metadata) => metadata,
        Err(error) if fs::is_transport_failure(&error) => return Err(transport_core_error(error)),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            // log-exempt: Expected absence: custom GIT_DIR setups without a root .git entry skip optional refresh.
            return Ok(None);
        }
        Err(error) => {
            log_io_failure("metadata", &error);
            return Ok(None);
        }
    };
    let (git_dir, git_common_dir) = if metadata.is_dir() {
        let Some(dir) = canonicalize_git_dir(&dot_git, "canonicalize")? else {
            return Ok(None);
        };
        (dir.clone(), dir)
    } else if metadata.is_file() {
        let contents = match fs::read_to_string(&dot_git) {
            Ok(text) => text,
            Err(error) if fs::is_transport_failure(&error) => {
                return Err(transport_core_error(error));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // log-exempt: Expected absence: removed gitfile skips optional refresh.
                return Ok(None);
            }
            Err(error) => {
                log_io_failure("gitfile", &error);
                return Ok(None);
            }
        };
        let Some(raw_git_dir) = super::repository::resolve_gitfile_gitdir(&dot_git, &contents)
        else {
            return Ok(None);
        };
        let Some(git_dir) = canonicalize_git_dir(&raw_git_dir, "canonicalize")? else {
            return Ok(None);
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
                    let Some(common) = canonicalize_git_dir(&resolved, "commondir")? else {
                        return Ok(None);
                    };
                    common
                }
            }
            Err(error) if fs::is_transport_failure(&error) => {
                return Err(transport_core_error(error));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // log-exempt: Expected absence: standalone gitdir checkouts have no commondir file.
                git_dir.clone()
            }
            Err(error) => {
                log_io_failure("commondir", &error);
                return Ok(None);
            }
        };
        (git_dir, git_common_dir)
    } else {
        return Ok(None);
    };

    Ok(Some(GitDirectories {
        index_path: git_dir.join("index"),
        index_lock: git_dir.join("index.lock"),
        git_dir,
        git_common_dir,
    }))
}

fn index_exists(index_path: &Path) -> Result<bool, CoreError> {
    match fs::try_exists(index_path) {
        Ok(exists) => Ok(exists),
        Err(error) if fs::is_transport_failure(&error) => Err(transport_core_error(error)),
        Err(error) => {
            log_io_failure("index", &error);
            Ok(false)
        }
    }
}

fn index_lock_exists(index_lock: &Path) -> Result<bool, CoreError> {
    match fs::try_exists(index_lock) {
        Ok(exists) => Ok(exists),
        Err(error) if fs::is_transport_failure(&error) => Err(transport_core_error(error)),
        Err(error) => {
            log_io_failure("index_lock", &error);
            Ok(true)
        }
    }
}

/// Refreshes stale stat metadata in `.git/index` at most once per cooldown when
/// no Lithe writer holds this checkout and no `.git/index.lock` is active.
///
/// Read-only `git status` keeps `GIT_OPTIONAL_LOCKS=0` so it never contends on
/// user Git commands. That also prevents `git status` from updating `.git/index`
/// stat caches after tracked files are touched or rewritten with unchanged content.
pub(crate) fn maybe_refresh_index(
    repository_root: &Path,
    status_elapsed: Duration,
) -> Result<(), CoreError> {
    lithe_protocol::cancellation::check()?;
    let key = lithe_workspace::identity_key(repository_root);
    let now = Instant::now();
    {
        let Some(mut guard) = coordinator() else {
            return Ok(());
        };
        if !guard.record_and_should_refresh(&key, status_elapsed, now) {
            return Ok(());
        }
    }

    lithe_protocol::cancellation::check()?;
    let Some(dirs) = resolve_git_directories(repository_root)? else {
        return Ok(());
    };
    if !index_exists(&dirs.index_path)? {
        return Ok(());
    }
    if super::operation_lease::checkout_busy(&dirs.git_common_dir, &dirs.git_dir)
        || index_lock_exists(&dirs.index_lock)?
    {
        return Ok(());
    }

    lithe_protocol::cancellation::check()?;
    let mut lease = {
        let Some(mut guard) = coordinator() else {
            return Ok(());
        };
        let Some(previous_last_attempt) = guard.try_reserve(&key, status_elapsed, Instant::now())
        else {
            return Ok(());
        };
        RefreshLease {
            key,
            previous_last_attempt,
            executed: false,
        }
    };

    lithe_protocol::cancellation::check()?;
    if super::operation_lease::checkout_busy(&dirs.git_common_dir, &dirs.git_dir)
        || index_lock_exists(&dirs.index_lock)?
    {
        return Ok(());
    }

    lease.executed = true;
    run_update_index_refresh(repository_root)
}

fn handle_update_index_result(
    result: Result<GitProcessOutput, CoreError>,
) -> Result<(), CoreError> {
    match result {
        Ok(_output) => {
            // Exit 0 (refreshed) and 1 (dirty worktree; clean entries still refreshed)
            // are normal. Exit 128 from a racing `.git/index.lock` is silently skipped.
            // log-exempt: Already logged: command_trace records the Git process outcome.
            Ok(())
        }
        // Propagate cancellations, timeouts, and pre-trace rejections (before Trace::begin)
        // rather than treating them as logged optional process failures.
        Err(error)
            if matches!(
                error.code,
                ErrorCode::Cancelled
                    | ErrorCode::TimedOut
                    | ErrorCode::GitUntrustedWorkspace
                    | ErrorCode::InvalidRequest
                    | ErrorCode::WorkspaceNotFound
            ) =>
        {
            Err(error)
        }
        Err(_) => {
            // Post-trace runner/process failures on optional stat maintenance must not
            // break read-only status queries.
            // log-exempt: Already logged: command_trace records the Git process outcome.
            Ok(())
        }
    }
}

fn run_update_index_refresh(repository_root: &Path) -> Result<(), CoreError> {
    handle_update_index_result(super::process::run_git_silent_with_locks(
        repository_root,
        &["update-index", "-q", "--refresh"],
    ))
}

#[cfg(test)]
mod tests {
    use super::super::operation_lease::{Claim, OperationLease};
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

        // First read triggers refresh and reserves in_flight without double-updating baseline.
        assert!(coord.record_and_should_refresh(&repo, Duration::from_millis(2), start));
        assert_eq!(
            coord.worktrees.get(&repo).unwrap().baseline_status,
            Some(Duration::from_millis(2))
        );
        let prev = coord
            .try_reserve(&repo, Duration::from_millis(2), start)
            .expect("initial reservation should succeed");
        assert_eq!(prev, None);
        assert_eq!(
            coord.worktrees.get(&repo).unwrap().baseline_status,
            Some(Duration::from_millis(2))
        );

        // Concurrent read while in_flight is skipped.
        assert!(!coord.record_and_should_refresh(
            &repo,
            Duration::from_millis(2),
            start + Duration::from_millis(1),
        ));
        assert!(coord
            .try_reserve(
                &repo,
                Duration::from_millis(2),
                start + Duration::from_millis(1)
            )
            .is_none());
        let finished_at = start + Duration::from_millis(5);
        coord.finish(&repo, Some(finished_at), finished_at);

        // Rapid reads within 5s/30s cooldown are skipped even if latency spikes.
        assert!(!coord.record_and_should_refresh(
            &repo,
            Duration::from_millis(20),
            start + Duration::from_secs(2),
        ));

        // After OVERHEAD_REFRESH_COOLDOWN (5s), a latency spike triggers refresh.
        assert!(coord.record_and_should_refresh(
            &repo,
            Duration::from_millis(20),
            start + Duration::from_secs(6),
        ));
        assert!(coord
            .try_reserve(
                &repo,
                Duration::from_millis(20),
                start + Duration::from_secs(6)
            )
            .is_some());
        let second_finish = start + Duration::from_secs(6);
        coord.finish(&repo, Some(second_finish), second_finish);

        // Without a latency spike, reads within IDLE_REFRESH_COOLDOWN (30s) are skipped.
        assert!(!coord.record_and_should_refresh(
            &repo,
            Duration::from_millis(2),
            start + Duration::from_secs(20),
        ));

        // After IDLE_REFRESH_COOLDOWN (30s), routine idle refresh is allowed.
        assert!(coord.record_and_should_refresh(
            &repo,
            Duration::from_millis(2),
            start + Duration::from_secs(37),
        ));
        assert!(coord
            .try_reserve(
                &repo,
                Duration::from_millis(2),
                start + Duration::from_secs(37)
            )
            .is_some());
        let third_finish = start + Duration::from_secs(37);
        coord.finish(&repo, Some(third_finish), third_finish);

        // Capacity stays bounded by MAX_TRACKED_WORKTREES.
        for i in 0..(MAX_TRACKED_WORKTREES + 16) {
            let p = PathBuf::from(format!("/repo/cap-{i}"));
            let t = start + Duration::from_secs(100 + i as u64);
            assert!(coord.record_and_should_refresh(&p, Duration::from_millis(2), t));
            assert!(coord.try_reserve(&p, Duration::from_millis(2), t).is_some());
            coord.finish(&p, Some(t), t);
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
            include_ignored: false,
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
            include_ignored: false,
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
            include_ignored: false,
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
            include_ignored: false,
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
        let lease = OperationLease::acquire(&root_str, "commit", &[Claim::Checkout]).unwrap();
        let during_write = super::super::status(GitStatusRequest {
            root: root_str.clone(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
            include_ignored: false,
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
            include_ignored: false,
        })
        .unwrap();
        assert!(after_write.changes.is_empty(), "{after_write:?}");
        assert_eq!(index_entry_mtime(&repo.0, "a.txt"), "1700000000:0");
    }

    #[test]
    fn status_refreshes_while_writers_of_other_state_run() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let repo = temp_repo("other-state-lease");
        let a = repo.0.join("a.txt");
        std::fs::write(&a, "alpha\n").unwrap();
        git_ok(&repo.0, &["add", "a.txt"]);
        git_ok(&repo.0, &["commit", "-qm", "initial"]);
        let worktree = temp_repo("other-state-lease-linked");
        std::fs::remove_dir_all(&worktree.0).unwrap();
        let linked = worktree.0.to_string_lossy().into_owned();
        git_ok(&repo.0, &["worktree", "add", "-q", "-b", "wt", &linked]);
        touch_with_epoch_seconds(&a, 1_700_000_000);

        // A fetch and a commit in another worktree leave this index alone.
        let root = repo.0.to_string_lossy().into_owned();
        let _fetch = OperationLease::acquire(
            &root,
            "fetch",
            &[Claim::AllRemotes, Claim::Tags, Claim::FetchHead],
        )
        .unwrap();
        let _linked_commit =
            OperationLease::acquire(&linked, "commit", &[Claim::Checkout]).unwrap();
        let status = super::super::status(GitStatusRequest {
            root,
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
            include_ignored: false,
        })
        .unwrap();
        assert!(status.changes.is_empty(), "{status:?}");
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
            include_ignored: false,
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

        // A raw command on the main checkout may change any worktree and must pause refresh.
        let main_root = repo.0.to_string_lossy().into_owned();
        let lease = OperationLease::acquire(&main_root, "command", &[Claim::Repository]).unwrap();
        let paused = super::super::status(GitStatusRequest {
            root: wt_str.clone(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
            include_ignored: false,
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
            include_ignored: false,
        })
        .unwrap();
        assert!(refreshed.changes.is_empty(), "{refreshed:?}");
        assert_eq!(
            index_entry_mtime(&worktree.0, "tracked.txt"),
            "1700000000:0"
        );
    }

    #[test]
    fn maybe_refresh_index_respects_cancelled_scope_without_burning_cooldown() {
        let repo = temp_repo("cancelled-refresh");
        let a = repo.0.join("a.txt");
        std::fs::write(&a, "alpha\n").unwrap();
        git_ok(&repo.0, &["add", "a.txt"]);
        git_ok(&repo.0, &["commit", "-qm", "initial"]);

        touch_with_epoch_seconds(&a, 1_700_000_000);
        let original_index = std::fs::read(repo.0.join(".git/index")).unwrap();
        let canonical_root = canonicalize_simplified(&repo.0).unwrap();

        let operation_id = format!("index-refresh-cancel-{}", std::process::id());
        {
            let _scope = lithe_protocol::cancellation::Scope::begin(
                Some(operation_id.clone()),
                Some(10_000),
            );
            assert!(lithe_protocol::cancellation::cancel(&operation_id));
            let err = maybe_refresh_index(&canonical_root, Duration::from_millis(2)).unwrap_err();
            assert!(matches!(err.code, ErrorCode::Cancelled), "{err:?}");
        }
        assert_eq!(
            std::fs::read(repo.0.join(".git/index")).unwrap(),
            original_index,
            "cancelled refresh must not spawn update-index"
        );

        // Once the cancelled scope ends, the next status read can still refresh
        // because cancellation did not burn the cooldown.
        let _scope = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let status = super::super::status(GitStatusRequest {
            root: repo.0.to_string_lossy().into_owned(),
            include_index_only_changes: true,
            repository_roots: Vec::new(),
            summarize_untracked_directories: false,
            include_ignored: false,
        })
        .unwrap();
        assert!(status.changes.is_empty(), "{status:?}");
        assert_eq!(index_entry_mtime(&repo.0, "a.txt"), "1700000000:0");
    }

    #[test]
    fn handle_update_index_result_propagates_timeout_and_pre_trace_errors() {
        for code in [
            ErrorCode::Cancelled,
            ErrorCode::TimedOut,
            ErrorCode::GitUntrustedWorkspace,
            ErrorCode::InvalidRequest,
            ErrorCode::WorkspaceNotFound,
        ] {
            let err = handle_update_index_result(Err(CoreError::new(code.clone(), "propagate")))
                .unwrap_err();
            assert_eq!(
                std::mem::discriminant(&err.code),
                std::mem::discriminant(&code),
                "{err:?}"
            );
        }
        assert!(handle_update_index_result(Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "lock conflict after trace"
        )))
        .is_ok());
    }
}
