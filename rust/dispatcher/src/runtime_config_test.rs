use super::*;

#[test]
fn explicit_empty_overrides_environment_and_repository() {
    let containers = EffectiveContainers::resolve([
        ("run", Some(String::new())),
        ("environment", Some("true".into())),
        ("repository", Some("false".into())),
        ("profile", None),
    ]);
    assert_eq!(containers.source, "run");
    assert_eq!(containers.value.as_deref(), Some(""));
    assert_eq!(
        containers.diagnostic()["candidates"]["profile"],
        Value::Null
    );
    assert!(containers.conflict);
}

#[test]
fn equivalent_spellings_do_not_conflict() {
    let containers = EffectiveContainers::resolve([
        ("run", None),
        ("environment", Some("NO".into())),
        ("repository", Some("0".into())),
        ("profile", Some("false".into())),
    ]);
    assert_eq!(containers.source, "environment");
    assert!(!containers.conflict);
}

#[test]
fn readiness_fingerprint_detects_changes_even_without_compose() {
    let repo = std::env::temp_dir().join(crate::mcp_execution::new_id().unwrap());
    fs::create_dir(&repo).unwrap();
    let before = doctor(&repo, "none", "");
    fs::write(repo.join(".env"), "PORT=4321").unwrap();
    let after = doctor(&repo, "none", "");
    fs::remove_dir_all(repo).unwrap();
    assert_eq!(before["readiness"]["status"], "disabled");
    assert_ne!(
        before["readiness"]["fingerprint"],
        after["readiness"]["fingerprint"]
    );
}

#[test]
fn readiness_fingerprint_tracks_compose_override_and_explicit_env_file() {
    let repo = std::env::temp_dir().join(crate::mcp_execution::new_id().unwrap());
    fs::create_dir(&repo).unwrap();
    let compose = repo.join("compose.yml");
    let over = repo.join("docker-compose.override.yml");
    let docker_env = Path::new("compose.env");
    fs::write(&compose, "services: {}\n").unwrap();
    fs::write(&over, "x-port: ${MAKEVN_TEST_OVERRIDE_PORT}\n").unwrap();

    let (files, keys) = readiness_inputs(&repo, &compose, docker_env).unwrap();
    assert!(files.contains(&over.canonicalize().unwrap()));
    assert!(files.contains(&repo.join(docker_env)));
    assert!(keys.contains("MAKEVN_TEST_OVERRIDE_PORT"));
    let initial = fingerprint(&repo, &compose, docker_env).unwrap();
    fs::write(repo.join(docker_env), "PORT=2345\n").unwrap();
    let env_changed = fingerprint(&repo, &compose, docker_env).unwrap();
    assert_ne!(initial, env_changed);
    fs::remove_file(over).unwrap();
    assert_ne!(
        env_changed,
        fingerprint(&repo, &compose, docker_env).unwrap()
    );

    let runtime_args = [
        OsString::from("fingerprint"),
        repo.clone().into_os_string(),
        compose.into_os_string(),
        docker_env.as_os_str().to_owned(),
    ];
    run(&runtime_args).unwrap();
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn runtime_modes_report_invalid_invocations_and_accept_a_stack_key() {
    assert!(run(&[]).unwrap_err().contains("Invalid internal"));
    assert!(run(&["lock".into(), "wrong".into()])
        .unwrap_err()
        .contains("Invalid Compose startup lock descriptor"));
    assert!(run(&["managed-it".into()])
        .unwrap_err()
        .contains("Invalid managed IT invocation"));
    run(&["stack-key".into(), ".".into()]).unwrap();
}
