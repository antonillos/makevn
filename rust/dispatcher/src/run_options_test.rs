use super::*;

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn explicit_false_and_offline_survive_frontend_extraction() {
    let (options, forwarded) = RunOptions::extract(
        "verify-it",
        args(&[
            "--local-containers",
            "false",
            "--offline",
            "--managed-it",
            "--",
            "-Dexample=x",
        ]),
    )
    .unwrap();
    assert_eq!(options.local_containers, Some(false));
    assert!(options.offline);
    assert!(options.managed_it);
    assert_eq!(forwarded, args(&["--", "-Dexample=x"]));
}

#[test]
fn rejects_unsupported_options_and_values() {
    assert!(RunOptions::extract("doctor", args(&["--offline"])).is_err());
    assert!(RunOptions::extract("verify-ut", args(&["--managed-it"])).is_err());
    assert!(RunOptions::extract("test", args(&["--local-repository=custom"])).is_err());
    assert!(RunOptions::extract("test", args(&["--local-containers", "yes"])).is_err());
}

#[test]
fn a_value_matching_a_run_flag_still_belongs_to_its_option() {
    let input = args(&["--name", "--offline", "--", "--local-containers=false"]);
    let (options, forwarded) = RunOptions::extract("test", input.clone()).unwrap();
    assert_eq!(options, RunOptions::default());
    assert_eq!(forwarded, input);
}

#[test]
fn maven_flags_preserve_environment_paths_and_passthrough() {
    let invocation = args(&[
        "env",
        "OTHER=value",
        "LOCAL_CONTAINERS=true",
        "/checkout with spaces/mvnw",
        "-Dmaven.repo.local=old",
        "verify",
        "--",
        "profile",
    ]);
    assert_eq!(
        apply_maven_arguments(
            &invocation,
            true,
            Some("/worktree cache".into()),
            Some("false".into())
        ),
        args(&[
            "env",
            "OTHER=value",
            "LOCAL_CONTAINERS=false",
            "/checkout with spaces/mvnw",
            "-Dmaven.repo.local=old",
            "verify",
            "--offline",
            "-Dmaven.repo.local=/worktree cache",
            "--",
            "profile",
        ]),
    );
    let unrelated = args(&["bash", "-lc", "custom script"]);
    assert_eq!(
        apply_maven_arguments(&unrelated, true, Some("cache".into()), None),
        unrelated
    );
}

#[test]
fn repositories_persist_or_disappear_with_their_owning_run() {
    let temp = std::env::temp_dir().join(crate::mcp_execution::new_id().unwrap());
    std::fs::create_dir(&temp).unwrap();
    let mut command = Command::new("mvn");
    let (worktree, _) =
        RunOptions::extract("test", args(&["--local-repository=worktree"])).unwrap();
    assert!(worktree
        .configure(&mut command, &temp, false)
        .unwrap()
        .is_none());
    let worktree_cache = temp.join(".makevn/maven-repository");
    assert!(worktree_cache.is_dir());

    let (isolated, _) =
        RunOptions::extract("test", args(&["--local-repository=isolated"])).unwrap();
    let first = isolated
        .configure(&mut command, &temp, false)
        .unwrap()
        .unwrap();
    let second = isolated
        .configure(&mut command, &temp, false)
        .unwrap()
        .unwrap();
    assert_ne!(first.0, second.0);
    let first_path = first.0.clone();
    assert!(first_path.is_dir());
    drop(first);
    assert!(!first_path.exists());
    assert!(second.0.is_dir());
    assert!(worktree_cache.is_dir());
    drop(second);
    std::fs::remove_dir_all(&temp).unwrap();
}
