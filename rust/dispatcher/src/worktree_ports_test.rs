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
