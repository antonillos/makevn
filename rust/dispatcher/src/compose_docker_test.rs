//! Tests for the Docker/Compose verification chain.

use super::chain_fixtures::{fake_chain, Scoped};
use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("makevn-cdocker-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn write_compose(repo: &Path, body: &str) -> PathBuf {
    let path = repo.join("docker-compose.yml");
    std::fs::write(&path, body).unwrap();
    path
}

fn proposal(entries: &[(&str, u16)]) -> BTreeMap<String, u16> {
    entries
        .iter()
        .map(|(name, port)| (name.to_string(), *port))
        .collect()
}

#[test]
fn reports_worktree_port_assignments_without_reporting_invalid_state() {
    let repo = scratch("worktree-port-state");
    let compose = write_compose(&repo, "services: {}\n");
    let compose_path = compose.to_str().unwrap();
    assert_eq!(
        worktree_port_state(&repo, compose_path)["status"],
        "unassigned"
    );
    let digest = digest_hex(
        compose
            .canonicalize()
            .unwrap()
            .as_os_str()
            .as_encoded_bytes(),
    );
    let state_dir = repo.join(".makevn");
    std::fs::create_dir(&state_dir).unwrap();
    let state = state_dir.join(format!("compose-ports-{digest}.json"));
    std::fs::write(&state, r#"{"POSTGRES_HOST_PORT":"25432"}"#).unwrap();
    assert_eq!(
        worktree_port_state(&repo, compose_path),
        json!({"status": "assigned", "source": "worktree", "ports": {"POSTGRES_HOST_PORT": "25432"}}),
    );
    std::fs::write(state, r#"{"POSTGRES_HOST_PORT":"invalid"}"#).unwrap();
    assert_eq!(
        worktree_port_state(&repo, compose_path),
        json!({"status": "invalid", "ports": {}})
    );
    std::fs::remove_dir_all(&repo).unwrap();
}

#[test]
fn sentinels_exclude_every_existing_publication() {
    let ports = sentinel_values(
        &proposal(&[("UNUSED", 30000)]),
        &BTreeSet::from([30000, 65535]),
    )
    .unwrap();
    assert_eq!(ports["UNUSED"], 65534);
}

#[test]
fn resolution_includes_sibling_override() {
    let repo = scratch("override-model");
    let compose = write_compose(&repo, "services: {}\n");
    let override_path = repo.join("docker-compose.override.yml");
    std::fs::write(&override_path, "services: {}\n").unwrap();
    let expected = override_path
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let _runner = Scoped::install(move |_, args| {
        assert!(args
            .windows(2)
            .any(|pair| pair == ["-f", expected.as_str()]));
        Some(std::process::Output {
            status: std::os::unix::process::ExitStatusExt::from_raw(0),
            stdout: b"{\"services\":{}}".to_vec(),
            stderr: Vec::new(),
        })
    });
    let stacks = [StackFiles {
        name: "boot",
        path: Some(compose),
    }];
    resolve_stacks(
        &repo,
        &["docker".into(), "compose".into()],
        &stacks,
        &repo.join(".env"),
    )
    .unwrap();
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn implicit_ipv6_ignores_only_unsupported_address_errors() {
    for error in [
        libc::EAFNOSUPPORT,
        libc::EADDRNOTAVAIL,
        libc::EPROTONOSUPPORT,
    ] {
        assert!(ignore_implicit_ipv6_error("::", None, Some(error)));
        assert!(!ignore_implicit_ipv6_error("::", Some("::"), Some(error)));
    }
    assert!(!ignore_implicit_ipv6_error(
        "::",
        None,
        Some(libc::EADDRINUSE)
    ));
    assert!(!ignore_implicit_ipv6_error(
        "0.0.0.0",
        None,
        Some(libc::EAFNOSUPPORT)
    ));
}

#[test]
fn private_staged_files_are_removed_on_drop() {
    use std::os::unix::fs::PermissionsExt;
    let repo = scratch("private-stage");
    let path;
    {
        let mut staged = crate::doctor_config::staged_file(&repo.join(".env")).unwrap();
        crate::doctor_config::write_staged(&mut staged, b"SECRET=value", 0o600).unwrap();
        path = staged.path().to_path_buf();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(!path.exists());
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn compose_args_follow_the_legacy_shape() {
    let repo = scratch("args");
    let compose = write_compose(
        &repo,
        "services:\n  db:\n    image: postgres:16-alpine\n    ports:\n      - \"25543:5432\"\n",
    );
    let candidate = repo.join(".env");
    let args = compose_args(&repo, &compose, None, Some(&candidate));
    assert_eq!(args[0], "--env-file");
    assert!(args[1].ends_with("/.env"), "{args:?}");
    assert_eq!(args[2], "-f");
    assert!(args[3].ends_with("/docker-compose.yml"), "{args:?}");
    // The override file participates only when it exists.
    let override_path = repo.join("docker-compose.override.yml");
    std::fs::write(&override_path, "services:\n  db: {}\n").unwrap();
    let args = compose_args(&repo, &compose, Some(&override_path), Some(&candidate));
    assert_eq!(args.len(), 6, "{args:?}");
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn fixed_port_requests_read_the_resolved_model() {
    let model = json!({"services": {"db": {"ports": [
        {"mode": "ingress", "host_ip": "127.0.0.1", "target": 5432,
         "published": "25543", "protocol": "tcp"},
        {"mode": "ingress", "target": 5432, "published": "25590", "protocol": "udp"},
        {"mode": "ingress", "target": 5433, "published": 30000, "protocol": "tcp"},
        {"mode": "host", "target": 5434, "published": "0"}
    ]}}});
    let requests = fixed_port_requests(&model);
    assert_eq!(requests.len(), 3, "{requests:?}");
    assert_eq!(requests[0].port, 25543);
    assert_eq!(requests[0].host.as_deref(), Some("127.0.0.1"));
    assert_eq!(requests[1].protocol, "udp");
    assert_eq!(requests[2].port, 30000, "{requests:?}");
}

#[test]
fn addresses_overlap_mirrors_the_legacy_rule() {
    assert!(addresses_overlap(None, "10.0.0.1"));
    assert!(addresses_overlap(Some(""), "10.0.0.1"));
    assert!(addresses_overlap(Some("0.0.0.0"), "127.0.0.1"));
    assert!(addresses_overlap(Some("127.0.0.1"), "127.0.0.1"));
    assert!(!addresses_overlap(Some("127.0.0.1"), "10.0.0.2"));
    assert!(!addresses_overlap(Some("::1"), "127.0.0.1"));
    assert!(addresses_overlap(
        Some("host.docker.internal"),
        "host.docker.internal"
    ));
    assert!(!addresses_overlap(Some("host.docker.internal"), "other"));
}

#[test]
fn effective_ports_resolves_identical_cross_stack_bindings_once() {
    let request = |service: &str| PortRequest {
        service: String::from(service),
        port: 65432,
        protocol: String::from("tcp"),
        host: None,
    };
    let mut stacks = std::collections::BTreeMap::new();
    stacks.insert(String::from("boot"), vec![request("db")]);
    stacks.insert(String::from("Karate"), vec![request("db")]);
    let mut proposal = std::collections::BTreeMap::new();
    proposal.insert(String::from("KAFKA_PORT"), 65432u16);
    let matches = super::effective_ports(&stacks, &proposal).unwrap();
    // The legacy set semantics collapse the same binding across stacks,
    // so one container record reports one conflict, not two.
    assert_eq!(matches.len(), 1, "{matches:?}");
    // Different services stay distinct requests.
    stacks.insert(String::from("Karate"), vec![request("kafka")]);
    let matches = super::effective_ports(&stacks, &proposal).unwrap();
    assert_eq!(matches.len(), 2, "{matches:?}");
}

#[test]
fn effective_ports_rejects_off_model_and_duplicates() {
    let mut stacks = BTreeMap::new();
    stacks.insert(
        String::from("boot"),
        vec![PortRequest {
            service: String::from("db"),
            port: 25543,
            protocol: String::from("tcp"),
            host: Some(String::from("127.0.0.1")),
        }],
    );
    let ok = effective_ports(&stacks, &proposal(&[("BOOT_PORT", 25543)])).unwrap();
    assert_eq!(ok.len(), 1);
    let error = effective_ports(&stacks, &proposal(&[("BOOT_PORT", 50000)])).unwrap_err();
    assert!(
        error.contains("not published by the selected Compose stacks"),
        "{error}"
    );
    // Same-stack duplicates conflict; cross-stack matches are fine.
    stacks.insert(
        String::from("boot"),
        vec![
            PortRequest {
                service: String::from("db"),
                port: 25543,
                protocol: String::from("tcp"),
                host: Some(String::from("127.0.0.1")),
            },
            PortRequest {
                service: String::from("web"),
                port: 25543,
                protocol: String::from("tcp"),
                host: None,
            },
        ],
    );
    let error = effective_ports(&stacks, &proposal(&[("BOOT_PORT", 25543)])).unwrap_err();
    assert!(error.contains("both publish"), "{error}");
}

#[test]
fn published_conflicts_match_the_legacy_binding_shapes() {
    let records = vec![json!({
        "Name": "/stack-db-1",
        "NetworkSettings": {"Ports": {
            "5432/tcp": [{"HostIp": "127.0.0.1", "HostPort": "25543"}],
            "5433/udp": [{"HostIp": "0.0.0.0", "HostPort": "25590"}]
        }}
    })];
    let requests = vec![PortRequest {
        service: String::from("db"),
        port: 25543,
        protocol: String::from("tcp"),
        host: Some(String::from("127.0.0.1")),
    }];
    let conflicts = published_conflicts(&requests, &records);
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert!(conflicts[0].reason.contains("25543"), "{conflicts:?}");
    // An overlapping wildcard bind also conflicts.
    let wildcard = vec![PortRequest {
        service: String::from("db"),
        port: 25590,
        protocol: String::from("udp"),
        host: None,
    }];
    let conflicts = published_conflicts(&wildcard, &records);
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
}

#[test]
fn host_conflicts_detect_an_occupied_port() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let request = PortRequest {
        service: String::from("app"),
        port,
        protocol: String::from("tcp"),
        host: Some(String::from("127.0.0.1")),
    };
    let conflicts = host_conflicts(Path::new("/"), &request);
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert!(conflicts[0].reason.contains("unavailable"), "{conflicts:?}");
    drop(listener);
    // A free port produces no conflict.
    let free = PortRequest {
        service: String::from("app"),
        port: 49999,
        protocol: String::from("tcp"),
        host: Some(String::from("127.0.0.1")),
    };
    assert!(host_conflicts(Path::new("/"), &free).is_empty());
}

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn require_local_socket_honors_the_legacy_env_branches() {
    let _lock = env_lock();
    let repo = scratch("socket-env");
    std::env::remove_var("DOCKER_CONTEXT");
    std::env::remove_var("DOCKER_HOST");
    assert!(super::require_local_socket(&repo).is_ok());

    // A unix:// DOCKER_HOST with an inspect failure is accepted directly.
    std::env::set_var("DOCKER_HOST", "unix:///nonexistent/made-up.sock");
    assert!(super::require_local_socket(&repo).is_ok());

    // A non-unix endpoint produces an error through any branch.
    std::env::set_var("DOCKER_HOST", "tcp://127.0.0.1:2375");
    let result = super::require_local_socket(&repo);
    assert!(result.is_err(), "{result:?}");

    // And when the engine answers, a unix endpoint passes.
    std::env::set_var("DOCKER_HOST", "unix:///tmp/colima/docker.sock");
    std::env::set_var("DOCKER_CONTEXT", "default");
    let fixture = super::chain_fixtures::Scoped::install(super::chain_fixtures::fake_chain(
        &serde_json::json!({}),
        &[],
    ));
    assert!(super::require_local_socket(&repo).is_ok());
    drop(fixture);

    std::env::remove_var("DOCKER_HOST");
    std::env::remove_var("DOCKER_CONTEXT");
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn require_local_socket_inspects_a_named_context() {
    let _lock = env_lock();
    let repo = scratch("socket-context");
    std::env::set_var("DOCKER_HOST", "unix:///tmp/colima/docker.sock");
    std::env::set_var("DOCKER_CONTEXT", "default");
    let fixture = super::chain_fixtures::Scoped::install(super::chain_fixtures::fake_chain(
        &serde_json::json!({}),
        &[],
    ));
    assert!(super::require_local_socket(&repo).is_ok());
    drop(fixture);
    std::env::remove_var("DOCKER_HOST");
    std::env::remove_var("DOCKER_CONTEXT");
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn fail_reports_a_docker_conflict_before_the_sentinel() {
    let repo = scratch("chain-conflict");
    let compose = write_compose(
        &repo,
        "services:\n  db:\n    image: postgres:16-alpine\n    ports:\n      - \"${BOOT_PORT:-36512}:5432\"\n",
    );
    std::fs::write(repo.join(".env"), b"BOOT_PORT=36512\n").ok();
    let records = vec![json!({
        "Name": "/other-db-1",
        "NetworkSettings": {"Ports": {"9999/tcp": [{"HostIp": "0.0.0.0", "HostPort": "36512"}]}}
    })];
    let model = json!({"services": {"db": {"ports": [
        {"mode": "ingress", "target": 5432, "published": "${BOOT_PORT}", "protocol": "tcp"}
    ]}}});
    let _fake = Scoped::install(fake_chain(&model, &records));
    let stacks = vec![StackFiles {
        name: "boot",
        path: Some(compose.clone()),
    }];
    let result = verify_chain(
        &repo,
        &stacks,
        &repo.join(".env"),
        &proposal(&[("BOOT_PORT", 36512)]),
        b"BOOT_PORT=36512\n",
    );
    let conflicts = result.expect("conflicts");
    assert!(
        conflicts[0]
            .reason
            .contains("published by Docker container"),
        "{conflicts:?}"
    );
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn doctor_diagnostics_walks_bind_volumes_and_published_ports() {
    let repo = scratch("doctor-diagnostics");
    let compose = write_compose(
        &repo,
        "services:\n  db:\n    image: postgres:16-alpine\n    ports:\n      - \"${BOOT_PORT:-36514}:5432\"\n    volumes:\n      - ./data:/var/lib/postgresql/data\n",
    );
    let compose_name = compose.display().to_string();
    let model = json!({"services": {"db": {"ports": [
        {"target": 5432, "published": "${BOOT_PORT}", "protocol": "tcp"}
    ], "volumes": [
        {"type": "bind", "source": "PLACEHOLDER", "target": "/var/lib/postgresql/data"}
    ]}}});
    let _fake = Scoped::install(fake_chain(&model, &[]));
    // Missing host source warns; the fixture model publishes nothing
    // because BOOT_PORT is empty in the composed model.
    let diagnostics = doctor_stack_diagnostics(&repo, &compose_name);
    assert_eq!(diagnostics["status"], "checked", "{diagnostics}");
    let ports = diagnostics["compose"]["publishedPorts"].as_array().unwrap();
    assert_eq!(ports.len(), 0, "{ports:?}");
    let checks = diagnostics["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0]["status"], "warning", "{checks:?}");

    // An empty host source directory is an empty_source check.
    std::fs::create_dir_all(compose.parent().unwrap().join("data")).unwrap();
    let mut empty_model = model.clone();
    empty_model["services"]["db"]["volumes"][0]["source"] =
        json!(compose.parent().unwrap().join("data").display().to_string());
    let _empty_fake = Scoped::install(fake_chain(&empty_model, &[]));
    let empty = doctor_stack_diagnostics(&repo, &compose_name);
    assert_eq!(
        empty["checks"][0]["status"],
        json!("empty_source"),
        "{empty}"
    );

    // An existing nonempty source keeps the check unverified.
    std::fs::write(compose.parent().unwrap().join("data/init.sql"), b"1\n").unwrap();
    let present = doctor_stack_diagnostics(&repo, &compose_name);
    assert_eq!(present["checks"][0]["status"], json!("unverified"));

    // Unavailable selections report unavailable without checks.
    for compose_value in ["", "none", "not found", "/nonexistent/compose.yml"] {
        let unavailable = doctor_stack_diagnostics(&repo, compose_value);
        assert_eq!(unavailable["status"], json!("unavailable"), "{unavailable}");
        assert_eq!(unavailable["checks"], json!([]), "{unavailable}");
    }
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn doctor_diagnostics_reports_the_compose_model_ports() {
    let repo = scratch("doctor-ports");
    let compose = write_compose(
        &repo,
        "services:\n  db:\n    image: postgres:16-alpine\n    ports:\n      - \"36521:5432\"\n",
    );
    let compose_name = compose.display().to_string();
    let model = json!({"services": {"db": {"ports": [
        {"target": 5432, "published": "36521", "protocol": "tcp"}
    ]}}});
    let _fake = Scoped::install(fake_chain(&model, &[]));
    let diagnostics = doctor_stack_diagnostics(&repo, &compose_name);
    let ports = diagnostics["compose"]["publishedPorts"].as_array().unwrap();
    assert_eq!(ports.len(), 1, "{ports:?}");
    assert_eq!(ports[0]["service"], json!("db"));
    assert_eq!(ports[0]["port"], json!(36521));
    assert_eq!(ports[0]["protocol"], json!("tcp"));
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn source_samples_bounded_and_missing() {
    let repo = scratch("samples");
    // Missing path -> None.
    assert!(source_samples(&repo.join("absent").display().to_string()).is_none());
    // A file samples as a single empty entry.
    let file = repo.join("file.txt");
    std::fs::write(&file, b"x").unwrap();
    assert_eq!(
        source_samples(&file.display().to_string()),
        Some(vec![String::new()])
    );
    // A directory sample is bounded to eight entries.
    let directory = repo.join("sampled");
    std::fs::create_dir_all(&directory).unwrap();
    for index in 0..12 {
        std::fs::write(directory.join(format!("{index}")), b"x").unwrap();
    }
    let samples = source_samples(&directory.display().to_string()).unwrap();
    assert_eq!(samples.len(), 8, "{samples:?}");
    std::fs::remove_dir_all(&repo).ok();
}
