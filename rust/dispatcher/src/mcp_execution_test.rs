use super::*;
use std::os::unix::fs::symlink;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("makevn-execution-{}", new_id().unwrap()));
        fs::create_dir_all(path.join("locks")).unwrap();
        Self(path)
    }

    fn store(&self) -> ExecutionStore {
        ExecutionStore {
            root: self.0.clone(),
            session_id: new_id().unwrap(),
        }
    }

    fn params(&self, name: &str) -> Value {
        json!({"name": name, "arguments": {"repo": self.0}})
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Concurrent test subprocesses can retain forked descriptor copies until exec.
// Explicitly release the fixture's shared lock before testing post-release state.
fn release_fixture_locks(locks: Vec<File>) {
    for lock in &locks {
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_UN) }, 0);
    }
}

#[test]
fn normalizes_pr_identity_without_network() {
    assert_eq!(
        normalize_pr("http://GitHub.COM:80/Owner/Repo/pull/00042/").unwrap(),
        "https://github.com/owner/repo/pull/42"
    );
    assert_eq!(
        normalize_pr("https://git.example:8443/A/B/pull/7").unwrap(),
        "https://git.example:8443/a/b/pull/7"
    );
    for invalid in [
        "file:///a/b/pull/1",
        "https://user@host/a/b/pull/1",
        "https://host/a/b/issues/1",
        "https://host/a/b/pull/0",
        "https://host/a/b/pull/no",
        "https://host/a/b/pull/1?x=y",
        "https://host//b/pull/1",
    ] {
        assert!(normalize_pr(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn worktree_aliases_and_sessions_share_nonblocking_locks() {
    let fixture = Fixture::new();
    let first = fixture.store();
    let second = fixture.store();
    let (record, locks) = first.prepare(&fixture.params("verify_changes")).unwrap();
    let alias = fixture.0.join("alias");
    symlink(&fixture.0, &alias).unwrap();
    let params = json!({"name":"verify", "arguments":{"repo":alias}});
    let conflict = second.prepare(&params).err().unwrap();
    assert!(conflict.contains(&record.execution_id));
    assert!(conflict.contains(&record.session_id));
    assert!(conflict.contains("execution_status"));
    assert!(!conflict.contains("execution_cancel"));
    let (_, inspection_locks) = second.prepare(&fixture.params("doctor")).unwrap();
    assert_eq!(second.list(&json!({})).unwrap().len(), 2);
    release_fixture_locks(locks);
    release_fixture_locks(inspection_locks);
    assert!(second.prepare(&params).is_ok());
}

#[test]
fn named_tests_share_worktree_locks_across_registries() {
    let worktrees = Fixture::new();
    let first_registry = Fixture::new();
    let second_registry = Fixture::new();
    let first = first_registry.store();
    let second = second_registry.store();

    let left = worktrees.0.join("left");
    let right = worktrees.0.join("right");
    for worktree in [&left, &right] {
        fs::create_dir(&worktree).unwrap();
        fs::write(worktree.join(".git"), "gitdir: /linked-worktree").unwrap();
    }
    let alias = worktrees.0.join("alias");
    symlink(&left, &alias).unwrap();
    let named_test =
        |repo: &Path| json!({"name":"test","arguments":{"repo":repo,"name":"ExampleTest"}});
    let (record, locks) = first.prepare(&named_test(&left)).unwrap();

    let conflict = second.prepare(&named_test(&alias)).err().unwrap();
    assert!(conflict.contains("Execution conflict for worktree:"));
    assert!(conflict.contains("execution_list"));
    assert!(!conflict.contains(&record.execution_id));
    assert!(!conflict.contains(&record.session_id));
    assert!(second.prepare(&named_test(&right)).is_ok());
    assert!(second
        .prepare(&json!({"name":"doctor","arguments":{"repo":left}}))
        .is_ok());
    release_fixture_locks(locks);
    assert!(second.prepare(&named_test(&left)).is_ok());
}

#[test]
fn pr_locks_span_worktrees_but_other_prs_remain_independent() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let first = fixture.0.join("first");
    let second = fixture.0.join("second");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let params =
        json!({"name":"verify", "arguments":{"repo":first,"pr":"https://github.com/a/b/pull/1"}});
    let (record, locks) = store.prepare(&params).unwrap();
    let conflict = store
        .prepare(&json!({"name":"verify", "arguments":{
            "repo":second, "pr":"http://GITHUB.com/A/B/pull/01"
        }}))
        .err()
        .unwrap();
    assert!(conflict.contains("Execution conflict for pr:https://github.com/a/b/pull/1"));
    assert!(conflict.contains(&record.execution_id));
    assert!(conflict.contains(&record.session_id));
    assert!(conflict.contains("execution_status"));
    assert!(store.prepare(&json!({"name":"verify", "arguments":{"repo":second,"pr":"https://github.com/a/b/pull/2"}})).is_ok());
    release_fixture_locks(locks);
}

#[test]
fn contention_rejects_mismatched_and_malformed_lock_metadata() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let params = fixture.params("verify");
    let (record, locks) = store.prepare(&params).unwrap();
    let key = format!("worktree:{}", record.repo);
    let lock_path = fixture.0.join("locks").join(lock_name(&key));

    for metadata in [
        json!({"executionId": record.execution_id, "sessionId": record.session_id, "key": "pr:other"})
            .to_string(),
        json!({"executionId": record.execution_id, "sessionId": "foreign", "key": key}).to_string(),
        format!("untrusted lock metadata {}", record.execution_id),
    ] {
        fs::write(&lock_path, &metadata).unwrap();
        let conflict = store.prepare(&params).err().unwrap();
        assert!(conflict.contains("execution_list"));
        assert!(!conflict.contains(&record.execution_id));
        assert!(!conflict.contains(&record.session_id));
        assert!(!conflict.contains("untrusted lock metadata"));
    }
    release_fixture_locks(locks);
}

#[test]
fn contention_with_unverified_owner_keeps_the_lock_without_exposing_identity() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let params = fixture.params("verify");
    let (record, mut locks) = store.prepare(&params).unwrap();

    let assert_unverified = || {
        let conflict = store.prepare(&params).err().unwrap();
        assert!(conflict.contains("execution_list"));
        assert!(!conflict.contains(&record.execution_id));
        assert!(!conflict.contains(&record.session_id));
    };

    // Release lifetime ownership while retaining the resource lock.
    release_fixture_locks(vec![locks.pop().unwrap()]);
    assert_unverified();
    let record_path = fixture.0.join(format!("{}.json", record.execution_id));
    assert_eq!(read_record(&record_path).unwrap().state, "queued");
    let lifetime = fixture.0.join(&record.execution_id).join("lifetime.lock");
    fs::remove_file(&lifetime).unwrap();
    assert_unverified();
    assert_eq!(store.get(&record.execution_id).unwrap().state, "queued");

    File::create(lifetime).unwrap();
    assert_eq!(store.get(&record.execution_id).unwrap().state, "failed");
    assert_unverified();
    release_fixture_locks(locks);
    assert!(store.prepare(&params).is_ok());
}

#[test]
fn workflow_acquires_every_worktree_and_pr_before_starting() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let other = fixture.0.join("other");
    fs::create_dir_all(&other).unwrap();
    let params = json!({"name":"composite_run", "arguments":{"repo":fixture.0,"steps":[
        {"tool":"doctor"}, {"tool":"verify", "arguments":{"repo":other,"pr":"https://host/a/b/pull/1"}}
    ]}});
    let (record, locks) = store.prepare(&params).unwrap();
    assert_eq!(record.repositories.len(), 2);
    assert_eq!(record.pull_requests.len(), 1);
    assert!(store
        .prepare(&json!({"name":"test","arguments":{"repo":other}}))
        .is_err());
    release_fixture_locks(locks);
    let (record, _) = store.prepare(&json!({"name":"parallel_run", "arguments":{"repo":fixture.0,"steps":[{"tool":"doctor"},{"tool":"verify_changes_preview"}]}})).unwrap();
    assert!(conflict_keys(&record, &json!({"arguments":{"steps":[{"tool":"doctor"}]}})).is_empty());
}

#[test]
fn records_preserve_terminal_state_and_reject_path_traversal() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (mut record, _) = store.prepare(&fixture.params("doctor")).unwrap();
    record.state = "cancelled".into();
    record.exit_code = Some(130);
    record.duration_ms = 3;
    save_record(&fixture.0, &record).unwrap();
    assert!(store.list(&json!({})).unwrap().is_empty());
    let records = store
        .list(&json!({"includeFinished":true,"repo":fixture.0}))
        .unwrap();
    assert_eq!(records[0].duration_ms, 3);
    assert_eq!(
        store.get(&record.execution_id).unwrap().exit_code,
        Some(130)
    );
    assert!(store.get("../secret").is_err());
    assert!(store.get(&"f".repeat(32)).is_err());
    assert!(canonical_repo("/makevn-nonexistent-repo").is_err());
    assert!(private_directory(&fixture.0.join("linked")).is_ok());
    fs::remove_dir(fixture.0.join("linked")).unwrap();
    symlink(&fixture.0, fixture.0.join("linked")).unwrap();
    assert!(private_directory(&fixture.0.join("linked")).is_err());
}

#[test]
fn admission_contention_is_bounded_without_starting_an_execution() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let admission = registry_admission(&fixture.0).unwrap();
    let start = Instant::now();
    let error = store.prepare(&fixture.params("verify")).err().unwrap();
    assert!(error.contains("admission is busy"));
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(store.list(&json!({})).unwrap().is_empty());
    release_fixture_locks(vec![admission]);
    assert!(store.prepare(&fixture.params("verify")).is_ok());
}

#[test]
fn abandoned_records_are_failed_without_reclaiming_processes() {
    let fixture = Fixture::new();
    let store = fixture.store();
    for state in ["queued", "running", "cancelling"] {
        let (mut record, locks) = store.prepare(&fixture.params("doctor")).unwrap();
        record.state = state.into();
        save_record(&fixture.0, &record).unwrap();
        assert_eq!(store.get(&record.execution_id).unwrap().state, state);
        let _inherited = locks
            .iter()
            .map(|lock| lock.try_clone().unwrap())
            .collect::<Vec<_>>();
        release_fixture_locks(locks);
        let failed = store.get(&record.execution_id).unwrap();
        assert_eq!(failed.state, "failed");
        assert_eq!(failed.exit_code, None);
        assert_eq!(failed.log_paths, record.log_paths);
    }
    assert!(store.list(&json!({})).unwrap().is_empty());
    assert_eq!(
        store.list(&json!({"includeFinished":true})).unwrap().len(),
        3
    );
}

#[test]
fn terminal_records_survive_concurrent_lifetime_release() {
    for _ in 0..300 {
        let fixture = Fixture::new();
        let store = fixture.store();
        let (mut record, locks) = store.prepare(&fixture.params("doctor")).unwrap();
        record.state = "cancelling".into();
        save_record(&fixture.0, &record).unwrap();
        let reader = fixture.store();
        let id = record.execution_id.clone();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let ready = barrier.clone();
        let reading = std::thread::spawn(move || {
            ready.wait();
            loop {
                let current = reader.get(&id).unwrap();
                if current.terminal() {
                    return current;
                }
                std::thread::yield_now();
            }
        });
        barrier.wait();
        record.state = "cancelled".into();
        record.exit_code = Some(130);
        save_record(&fixture.0, &record).unwrap();
        release_fixture_locks(locks);
        let observed = reading.join().unwrap();
        assert_eq!(observed.state, "cancelled");
        assert_eq!(observed.exit_code, Some(130));
        assert_eq!(store.get(&record.execution_id).unwrap().state, "cancelled");
    }
}
