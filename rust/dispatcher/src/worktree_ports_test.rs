use super::*;
use serde_json::json;

#[test]
fn published_port_is_reusable_only_by_its_own_worktree_service() {
    let compose = Path::new("/worktree/compose.yml");
    let request = PortRequest {
        service: "db".into(),
        port: 34567,
        protocol: "tcp".into(),
        host: Some("127.0.0.1".into()),
    };
    let record = json!({
        "Name": "/makevn-db-1",
        "Config": {"Labels": {
            "com.docker.compose.project": "makevn",
            "com.docker.compose.service": "db",
            "com.docker.compose.project.config_files": "/worktree/compose.yml,/worktree/override.yml",
            "com.docker.compose.project.working_dir": "/worktree"
        }},
        "NetworkSettings": {"Ports": {
            "5432/tcp": [{"HostIp": "127.0.0.1", "HostPort": "34567"}]
        }}
    });
    let records = [record];
    let requests = [request];
    let repo = Path::new("/worktree");
    assert!(available(
        repo, 34567, &requests, &records, "makevn", compose
    ));
    assert!(!available(
        repo, 34567, &requests, &records, "other", compose
    ));
    assert!(!available(
        repo,
        34567,
        &requests,
        &records,
        "makevn",
        Path::new("/other/compose.yml")
    ));
}

#[test]
fn saved_port_is_reassigned_when_compose_publishes_it_as_a_fixed_port() {
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let saved = probe.local_addr().unwrap().port();
    drop(probe);

    let published = BTreeMap::from([(
        "DB_PORT".into(),
        vec![PortRequest {
            service: "db".into(),
            port: saved,
            protocol: "tcp".into(),
            host: Some("127.0.0.1".into()),
        }],
    )]);
    let previous = Settings::from([("DB_PORT".into(), saved.to_string())]);
    let assigned = allocate_ports(
        Path::new("/worktree"),
        &published,
        BTreeSet::from([saved]),
        &previous,
        &[],
        "makevn",
        Path::new("/worktree/compose.yml"),
    )
    .unwrap();
    assert_ne!(assigned["DB_PORT"], previous["DB_PORT"]);
}

#[test]
fn rejects_malformed_operations_and_invalid_lock_descriptors() {
    assert!(run(&[]).unwrap_err().contains("Expected a mode"));
    let args = ["unknown", ".", "compose.yml"].map(OsString::from);
    assert!(run(&args)
        .unwrap_err()
        .contains("Invalid isolated Compose port operation"));
    assert!(lock(&"invalid".into())
        .unwrap_err()
        .contains("Invalid Compose startup lock descriptor"));
    assert!(lock(&"-1".into())
        .unwrap_err()
        .contains("Could not lock Compose startup"));
}

#[test]
fn running_port_verification_checks_saved_assignment_and_every_owned_replica() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{ExitStatus, Output};

    let repo = std::env::temp_dir().join(crate::mcp_execution::new_id().unwrap());
    fs::create_dir(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    let compose = repo.join("compose.yml");
    let over = repo.join("absent.yml");
    let executable = repo.join("compose");
    fs::write(&compose, "ports: [\"${MAKEVN_TEST_DB_HOST_PORT}:5432\"]\n").unwrap();
    fs::write(
        &executable,
        r#"#!/bin/sh
if [ -f no-ports ]; then
    printf '{"services":{}}\n'
else
    printf '{"services":{"db":{"ports":[{"published":"%s","target":5432}]}}}\n' "$MAKEVN_TEST_DB_HOST_PORT"
fi
"#,
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let executable = executable.into_os_string();
    let (_, project) =
        compose_command(&repo, &compose, &over, &executable, &OsString::new()).unwrap();
    let mut record = json!({
        "Config": {"Labels": {
            "com.docker.compose.project": project,
            "com.docker.compose.service": "db",
            "com.docker.compose.project.config_files": compose,
            "com.docker.compose.project.working_dir": repo
        }},
        "NetworkSettings": {"Ports": {
            "5432/tcp": [{"HostIp": "0.0.0.0", "HostPort": "34567"}]
        }}
    });
    let bound = record.clone();
    record["NetworkSettings"]["Ports"] = json!({});
    let _runner = compose_docker::chain_fixtures::Scoped::install(move |repo, argv| {
        let stdout = match argv {
            ["docker", "ps", "-q"] => b"id\n".to_vec(),
            ["docker", "inspect", "id"] if repo.join("unbound").exists() => {
                serde_json::to_vec(&[&bound, &record]).unwrap()
            }
            ["docker", "inspect", "id"] => serde_json::to_vec(&[&bound]).unwrap(),
            ["docker", "context", "inspect", ..] => b"unix:///fake/docker.sock\n".to_vec(),
            _ => panic!("unexpected Docker query: {argv:?}"),
        };
        Some(Output {
            status: ExitStatus::from_raw(0),
            stdout,
            stderr: Vec::new(),
        })
    });

    assert!(verify_running(&repo, &compose, &over, &executable)
        .unwrap_err()
        .contains("Missing isolated port assignment for MAKEVN_TEST_DB_HOST_PORT"));
    let state = compose_docker::worktree_port_file(&repo, &compose);
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    fs::write(state, r#"{"MAKEVN_TEST_DB_HOST_PORT":"34567"}"#).unwrap();
    verify_running(&repo, &compose, &over, &executable).unwrap();
    fs::write(repo.join("unbound"), "").unwrap();
    assert!(verify_running(&repo, &compose, &over, &executable)
        .unwrap_err()
        .contains("does not publish the configured tcp port 34567"));
    fs::write(&compose, "services: {}\n").unwrap();
    fs::write(repo.join("no-ports"), "").unwrap();
    verify_running(&repo, &compose, &over, &executable).unwrap();
    fs::remove_dir_all(repo).unwrap();
}
