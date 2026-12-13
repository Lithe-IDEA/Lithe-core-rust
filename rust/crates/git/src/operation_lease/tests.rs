use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Repository(PathBuf);

impl Drop for Repository {
    fn drop(&mut self) {
        // log-exempt: Test cleanup of a temporary repository; a leftover directory is harmless.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repository {
    /// A repository on `main` with one commit and a `feature` branch.
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lithe-operation-lease-{label}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        let repository = Self(path);
        repository.git(&["init", "-q", "-b", "main"]);
        repository.git(&["config", "user.name", "Lithe Test"]);
        repository.git(&["config", "user.email", "test@example.com"]);
        repository.git(&["commit", "-q", "--allow-empty", "-m", "initial"]);
        repository.git(&["branch", "feature"]);
        repository
    }

    fn root(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }

    fn git(&self, arguments: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(arguments)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {arguments:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn has_branch(&self, name: &str) -> bool {
        !self.git(&["branch", "--list", name]).trim().is_empty()
    }
}

fn write_request(root: &str, payload: serde_json::Value) -> GitWriteRequest {
    let mut payload = payload;
    payload["root"] = json!(root);
    serde_json::from_value(payload).unwrap()
}

fn delete_feature(root: &str) -> GitWriteRequest {
    write_request(
        root,
        json!({
            "operation": "deleteBranch",
            "gitReference": {"fullName": "refs/heads/feature", "shortName": "feature", "kind": "local"}
        }),
    )
}

/// Holds `claims` on another thread until the returned sender is dropped or used.
fn hold(
    root: &str,
    operation: &'static str,
    claims: Vec<Claim>,
) -> (mpsc::Sender<()>, thread::JoinHandle<()>) {
    let root = root.to_string();
    let (acquired, held) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let holder = thread::spawn(move || {
        let _lease = OperationLease::acquire(&root, operation, &claims).unwrap();
        acquired.send(()).unwrap();
        // log-exempt: Either a release message or a dropped sender ends the hold.
        let _ = released.recv();
    });
    held.recv_timeout(Duration::from_secs(10)).unwrap();
    (release, holder)
}

#[test]
fn deleting_a_branch_does_not_wait_for_another_branch_update() {
    let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
    let repository = Repository::new("independent");
    let root = repository.root();
    let update = write_request(
        &root,
        json!({
            "operation": "updateBranch",
            "gitReference": {"fullName": "refs/heads/main", "shortName": "main", "kind": "local"}
        }),
    );
    let mut claims = write_claims(&update);
    // updateBranch adds its resolved remote while it runs.
    claims.push(Claim::Remote("origin".into()));
    let (release, holder) = hold(&root, "updateBranch", claims);
    // A Fetch of another remote runs beside it, as does the branch deletion.
    let fetch = write_request(
        &root,
        json!({"operation": "fetch", "fetchOptions": {"remote": "upstream"}}),
    );
    let (release_fetch, fetch_holder) = hold(&root, "fetch", write_claims(&fetch));

    let started = Instant::now();
    let deleted = crate::write(delete_feature(&root));

    drop(release);
    drop(release_fetch);
    holder.join().unwrap();
    fetch_holder.join().unwrap();
    let deleted = deleted.unwrap();
    assert_eq!(deleted.exit_code, 0, "{}", deleted.output);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!repository.has_branch("feature"));
}

#[test]
fn a_writer_of_the_same_branch_waits_and_then_runs() {
    let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
    let repository = Repository::new("queued");
    let root = repository.root();
    let (release, holder) = hold(&root, "setUpstream", vec![Claim::Branch("feature".into())]);
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        release.send(()).unwrap();
    });

    let started = Instant::now();
    let deleted = crate::write(delete_feature(&root)).unwrap();

    releaser.join().unwrap();
    holder.join().unwrap();
    assert_eq!(deleted.exit_code, 0, "{}", deleted.output);
    assert!(started.elapsed() >= Duration::from_millis(250));
    assert!(!repository.has_branch("feature"));
}

#[test]
fn a_waiting_writer_reports_the_conflict_at_its_deadline_without_changes() {
    let repository = Repository::new("deadline");
    let root = repository.root();
    let (release, holder) = hold(&root, "renameBranch", vec![Claim::Branch("feature".into())]);

    let result = {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(200));
        crate::write(delete_feature(&root))
    };

    drop(release);
    holder.join().unwrap();
    let error = result.unwrap_err();
    assert!(matches!(error.code, ErrorCode::GitOperationConflict));
    assert_eq!(
        error.details.as_deref(),
        Some("renameBranch is using the branch feature")
    );
    assert!(repository.has_branch("feature"));
}

#[test]
fn cancelling_a_waiting_writer_reports_cancellation() {
    let repository = Repository::new("cancel");
    let root = repository.root();
    let (release, holder) = hold(&root, "checkout", vec![Claim::Checkout]);
    let canceller = thread::spawn(|| {
        thread::sleep(Duration::from_millis(150));
        assert!(lithe_protocol::cancellation::cancel("lease-cancel-test"));
    });

    let result = {
        let _scope = lithe_protocol::cancellation::Scope::begin(
            Some("lease-cancel-test".into()),
            Some(10_000),
        );
        // The checkout includes the current branch `main`.
        OperationLease::acquire(&root, "push", &[Claim::Branch("main".into())])
    };

    canceller.join().unwrap();
    drop(release);
    holder.join().unwrap();
    assert!(matches!(
        result.err().map(|error| error.code),
        Some(ErrorCode::Cancelled)
    ));
}

#[test]
fn a_thread_may_add_claims_to_the_leases_it_holds() {
    let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(5_000));
    let repository = Repository::new("nested");
    let root = repository.root();
    let _outer = OperationLease::acquire(&root, "push", &[Claim::CurrentBranch]).unwrap();
    let _remote =
        OperationLease::acquire(&root, "push", &[Claim::Remote("origin".into())]).unwrap();
    let _config =
        OperationLease::acquire(&root, "push", &[Claim::Config, Claim::Checkout]).unwrap();
}

#[test]
fn linked_worktrees_share_branches_but_not_checkouts() {
    let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(5_000));
    let repository = Repository::new("worktrees");
    let linked = Repository(repository.0.with_extension("linked"));
    repository.git(&["worktree", "add", "-q", &linked.root(), "feature"]);
    let (release, holder) = hold(&repository.root(), "commit", vec![Claim::Checkout]);

    // The linked worktree's index is independent of the main checkout.
    let linked_commit = OperationLease::acquire(&linked.root(), "commit", &[Claim::Checkout]);
    assert!(linked_commit.is_ok());
    drop(linked_commit);
    // `main` is checked out by the busy main worktree, so its writers wait.
    let renamed = {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(150));
        OperationLease::acquire(
            &linked.root(),
            "renameBranch",
            &[Claim::Branch("main".into())],
        )
    };

    drop(release);
    holder.join().unwrap();
    assert!(matches!(
        renamed.err().map(|error| error.code),
        Some(ErrorCode::GitOperationConflict)
    ));
}

#[test]
fn a_raw_command_conflicts_with_every_writer() {
    for resource in [
        Resource::Checkout(PathBuf::from("a")),
        Resource::Branch("refs/heads/x".into()),
        Resource::Remote("origin".into()),
        Resource::Config,
        Resource::Tags,
        Resource::FetchHead(PathBuf::from("a")),
    ] {
        assert!(Resource::Repository.conflicts(&resource));
        assert!(resource.conflicts(&Resource::Repository));
    }
}

#[test]
fn claims_overlap_only_on_shared_state() {
    let root = "/repository";
    let claims = |payload| -> Vec<Claim> { write_claims(&write_request(root, payload)) };
    let resources = |claims: Vec<Claim>| -> Vec<Resource> {
        let location = Location {
            common: PathBuf::from("/repository/.git"),
            git_dir: PathBuf::from("/repository/.git"),
        };
        location
            .resources(&claims)
            .unwrap()
            .into_iter()
            .map(|(_, resource)| resource)
            .collect()
    };
    let overlap = |a: Vec<Claim>, b: Vec<Claim>| {
        let (a, b) = (resources(a), resources(b));
        a.iter().any(|x| b.iter().any(|y| x.conflicts(y)))
    };
    let delete = claims(json!({
        "operation": "deleteBranch",
        "gitReference": {"fullName": "refs/heads/feature", "shortName": "feature", "kind": "local"}
    }));
    let fetch_all = claims(json!({"operation": "fetch"}));
    let fetch_origin = claims(json!({"operation": "fetch", "fetchOptions": {"remote": "origin"}}));
    let create_tag = claims(json!({"operation": "createTag", "name": "v1"}));
    let stash_drop = claims(json!({"operation": "stashDrop", "reference": "stash@{0}"}));
    let delete_other_tag = claims(json!({"operation": "deleteTag", "name": "v0"}));

    assert!(!overlap(delete.clone(), fetch_all.clone()));
    assert!(!overlap(delete.clone(), stash_drop.clone()));
    assert!(overlap(fetch_all.clone(), fetch_origin.clone()));
    assert!(overlap(fetch_origin, vec![Claim::Remote("origin".into())]));
    assert!(overlap(fetch_all, vec![Claim::Remote("origin".into())]));
    assert!(overlap(create_tag, delete_other_tag));
    assert!(overlap(
        delete.clone(),
        vec![Claim::Branch("refs/heads/feature".into())]
    ));
    assert!(!overlap(delete.clone(), vec![Claim::Branch("main".into())]));
    assert!(overlap(delete, vec![Claim::AllBranches]));
    assert_eq!(
        claims(json!({"operation": "renameBranch", "name": "next"})),
        vec![
            Claim::CurrentBranch,
            Claim::Branch("next".into()),
            Claim::Config
        ]
    );
    assert_eq!(
        claims(json!({"operation": "pull", "autoStash": true})),
        vec![
            Claim::Checkout,
            Claim::AllRemotes,
            Claim::Tags,
            Claim::FetchHead,
            Claim::Stash
        ]
    );
    assert!(claims(json!({"operation": "clone", "remote": "x", "destination": "y"})).is_empty());
    assert_eq!(
        claims(json!({"operation": "unknown"})),
        vec![Claim::Repository]
    );
}
