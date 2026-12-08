//! Tests for the Docker/Compose verification chain.

use super::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

fn has_live_docker() -> bool {
    Command::new("docker")
        .args(["ps", "-q"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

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
    let conflicts = host_conflicts(&request);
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
    assert!(host_conflicts(&free).is_empty());
}

#[test]
fn debug_docker_context_query() {
    let repo = scratch("dbg");
    let argv = vec![
        "docker",
        "context",
        "inspect",
        "--format",
        "{{.Endpoints.docker.Host}}",
    ];
    let output = query(&repo, &argv);
    println!(
        "query result: {:?}",
        output.map(|o| (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string()
        ))
    );
    println!("host_env: {:?}", std::env::var("DOCKER_HOST"));
    println!("cwd exists: {}", repo.exists());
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
    std::env::set_var(
        "DOCKER_HOST",
        "unix:///Users/antonio.saco/.colima/default/docker.sock",
    );
    if super::query(&repo, &["docker", "context", "inspect"])
        .map(|output| output.status.success())
        .unwrap_or(false)
    {
        assert!(super::require_local_socket(&repo).is_ok());
    }

    std::env::remove_var("DOCKER_HOST");
    std::env::remove_var("DOCKER_CONTEXT");
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn require_local_socket_inspects_a_named_context() {
    let _lock = env_lock();
    let repo = scratch("socket-context");
    std::env::set_var(
        "DOCKER_HOST",
        "unix:///Users/antonio.saco/.colima/default/docker.sock",
    );
    std::env::set_var("DOCKER_CONTEXT", "default");
    if super::query(&repo, &["docker", "context", "inspect"])
        .map(|output| output.status.success())
        .unwrap_or(false)
    {
        assert!(super::require_local_socket(&repo).is_ok());
    }
    std::env::remove_var("DOCKER_HOST");
    std::env::remove_var("DOCKER_CONTEXT");
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
#[ignore = "requires a local Docker engine; run with --ignored"]
fn verify_chain_reports_a_docker_conflict_before_the_sentinel() {
    if !has_live_docker() {
        return;
    }
    let repo = scratch("chain-conflict");
    std::fs::write(
        repo.join("docker-compose.yml"),
        "services:\n  db:\n    image: postgres:16-alpine\n    ports:\n      - \"${BOOT_PORT:-36512}:5432\"\n",
    )
    .unwrap();
    let stacks = vec![StackFiles {
        name: "boot",
        path: Some(repo.join("docker-compose.yml")),
    }];
    // A container already publishes the proposed port.
    let container = Command::new("docker")
        .args([
            "run",
            "-d",
            "--rm",
            "-p",
            "36512:9999",
            "alpine:3",
            "sleep",
            "60",
        ])
        .output()
        .expect("container");
    assert!(
        container.status.success(),
        "{}",
        String::from_utf8_lossy(&container.stderr)
    );
    let id = String::from_utf8_lossy(&container.stdout).trim().to_owned();
    let proposal = proposal(&[("BOOT_PORT", 36512)]);
    let result = verify_chain(
        &repo,
        &stacks,
        &repo.join(".env"),
        &proposal,
        b"BOOT_PORT=36512\n",
    );
    let _ = Command::new("docker").args(["rm", "-f", &id]).output();
    let conflicts = result.expect("conflicts");
    assert!(
        conflicts[0]
            .reason
            .contains("published by Docker container"),
        "{conflicts:?}"
    );
    std::fs::remove_dir_all(&repo).ok();
}
