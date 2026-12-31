use super::*;

#[test]
fn only_missing_or_stopped_services_authorize_managed_start() {
    assert_eq!(
        readiness_diagnosis("Docker diagnosis: {\"code\":\"startup_needed\"}"),
        Readiness::StartupNeeded
    );
    assert_eq!(
        readiness_diagnosis("Docker diagnosis: {\"code\":\"services_starting\"}"),
        Readiness::Starting
    );
    for code in [
        "ownership_unverified",
        "services_failed",
        "probe_failed",
        "bind_mount_check_failed",
    ] {
        assert_eq!(
            readiness_diagnosis(&format!("Docker diagnosis: {{\"code\":\"{code}\"}}")),
            Readiness::Blocked
        );
    }
}

#[test]
fn remove_new_containers_and_restore_previous_stopped_state() {
    let before = Containers::from([("running".into(), true), ("stopped".into(), false)]);
    let after = Containers::from([
        ("running".into(), true),
        ("stopped".into(), true),
        ("new-running".into(), true),
        ("new-exited".into(), false),
    ]);
    assert_eq!(
        Cleanup::between(&before, &after),
        Cleanup {
            stop: vec!["new-running".into(), "stopped".into()],
            remove: vec!["new-exited".into(), "new-running".into()],
        }
    );
}

#[test]
fn foreign_compose_records_are_rejected() {
    let record = serde_json::json!({
        "Id": "a".repeat(64),
        "State": {"Running": true},
        "Config": {"Labels": {
            "com.docker.compose.project": "makevn-example",
            "com.docker.compose.project.working_dir": "/other",
            "com.docker.compose.project.config_files": "/other/compose.yml",
            "com.docker.compose.service": "db"
        }}
    });
    let compose = Path::new("/checkout/compose.yml");
    assert!(owned_record(&record, "makevn-example", compose).is_err());
}

#[test]
fn managed_run_waits_then_cleans_up_only_owned_containers_after_test_failure() {
    let repo = std::env::temp_dir().join(crate::mcp_execution::new_id().unwrap());
    fs::create_dir(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    let compose = repo.join("compose.yml");
    let backend = repo.join("backend.sh");
    fs::write(&compose, "services: {}\n").unwrap();
    fs::write(
        &backend,
        r#"
command="$1" repo="$3"
case "$command" in
  docker-ps-required)
    if [[ ! -f "$repo/started" ]]; then
      printf '%s\n' 'Docker diagnosis: {"code":"startup_needed"}'
      exit 1
    fi
    touch "$repo/ready"
    ;;
  docker-up) touch "$repo/started" ;;
  test)
    [[ -f "$repo/ready" ]] || exit 99
    printf '%s\n' "$@" > "$repo/test-args"
    exit 7
    ;;
  *) exit 98 ;;
esac
"#,
    )
    .unwrap();
    let existing = "a".repeat(64);
    let new = "b".repeat(64);
    let project = compose_docker::project_args_for_scope(&repo, &compose, "worktree")[1].clone();
    let record = |id: &str| {
        serde_json::json!({
            "Id": id, "State": {"Running": true}, "Config": {"Labels": {
                "com.docker.compose.project": project,
                "com.docker.compose.project.working_dir": repo,
                "com.docker.compose.project.config_files": compose,
                "com.docker.compose.service": "db"
            }}
        })
    };
    let existing_record = record(&existing);
    let new_record = record(&new);
    let _runner = compose_docker::chain_fixtures::Scoped::install(move |repo, argv| {
        let started = repo.join("started").exists();
        let data = match argv {
            ["docker", "ps", "-aq", "--no-trunc", "--filter", _] if started => {
                format!("{existing}\n{new}")
            }
            ["docker", "ps", "-aq", "--no-trunc", "--filter", _] => existing.clone(),
            ["docker", "inspect", "--", _] => serde_json::json!([existing_record]).to_string(),
            ["docker", "inspect", "--", _, _] => {
                serde_json::json!([existing_record, new_record]).to_string()
            }
            ["docker", action @ ("stop" | "rm"), "--", id] => {
                assert_eq!(*id, new);
                fs::write(repo.join(action), id).unwrap();
                String::new()
            }
            ["docker", "context", "inspect", ..] => "unix:///fake/docker.sock\n".into(),
            _ => panic!("unexpected Docker query: {argv:?}"),
        };
        Some(Output {
            status: ExitStatus::from_raw(0),
            stdout: data.into_bytes(),
            stderr: Vec::new(),
        })
    });

    let code = execute(
        &[
            repo.clone().into_os_string(),
            compose.clone().into_os_string(),
            "worktree".into(),
            backend.into_os_string(),
            "test".into(),
            "--name".into(),
            "OrderIT".into(),
        ],
        &AtomicBool::new(false),
    )
    .unwrap();
    let args = fs::read_to_string(repo.join("test-args")).unwrap();
    assert!(args.contains(&format!(
        "--compose-file\n{}\n--name\nOrderIT\n",
        compose.display()
    )));
    assert!(repo.join("stop").is_file() && repo.join("rm").is_file());
    assert_eq!(code, 7);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn managed_run_respects_readiness_before_startup() {
    let repo = std::env::temp_dir().join(crate::mcp_execution::new_id().unwrap());
    fs::create_dir(&repo).unwrap();
    let compose = repo.join("compose.yml");
    let backend = repo.join("backend.sh");
    fs::write(&compose, "services: {}\n").unwrap();
    fs::write(
        &backend,
        r#"
case "$1" in
  docker-ps-required)
    [[ "$6" != "--wait-seconds" ]] || exit 0
    code="$(cat "$3/diagnosis")"
    [[ "$code" != ready ]] || exit 0
    printf 'Docker diagnosis: {"code":"%s"}\n' "$code"
    exit 1
    ;;
  test) exit 7 ;;
  *) exit 98 ;;
esac
"#,
    )
    .unwrap();
    let _runner = compose_docker::chain_fixtures::Scoped::install(|_, argv| {
        assert!(matches!(argv, ["docker", "context", "inspect", ..]));
        Some(Output {
            status: ExitStatus::from_raw(0),
            stdout: b"unix:///fake/docker.sock\n".to_vec(),
            stderr: Vec::new(),
        })
    });
    let args = [
        repo.clone().into_os_string(),
        compose.into_os_string(),
        "shared".into(),
        backend.into_os_string(),
        "test".into(),
    ];
    let interrupted = AtomicBool::new(false);
    for diagnosis in ["ready", "services_starting"] {
        fs::write(repo.join("diagnosis"), diagnosis).unwrap();
        assert_eq!(execute(&args, &interrupted), Ok(7));
    }
    fs::write(repo.join("diagnosis"), "probe_failed").unwrap();
    assert!(execute(&args, &interrupted)
        .unwrap_err()
        .contains("readiness failed"));
    fs::write(repo.join("diagnosis"), "startup_needed").unwrap();
    assert!(execute(&args, &interrupted)
        .unwrap_err()
        .contains("worktree Compose scope"));
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn cleanup_failure_preserves_verification_failure() {
    assert_eq!(report_verification(Ok(7), Err("cleanup".into())), Ok(7));
    assert_eq!(
        report_verification(Ok(0), Err("cleanup".into())),
        Err("cleanup".into())
    );
    assert_eq!(
        report_verification(Err("verification".into()), Err("cleanup".into())),
        Err("verification\ncleanup".into())
    );
}
