//! Docker/Compose verification chain for the makevn compose-ports flow.

use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// One ports entry a Compose model publishes for a service.
#[derive(Debug, Clone)]
pub(crate) struct PortRequest {
    pub(crate) service: String,
    pub(crate) port: u16,
    pub(crate) protocol: String,
    pub(crate) host: Option<String>,
}

impl PortRequest {
    /// The legacy guard: only tcp and udp host checks are verifiable.
    fn verify_protocol(&self) -> bool {
        self.protocol == "tcp" || self.protocol == "udp"
    }
}

/// A conflict verdict the legacy report renders.
#[derive(Debug)]
pub(crate) struct Conflict {
    pub(crate) reason: String,
    /// The machine report fields the legacy PortConflict carries; the
    /// rejected-proposal JSON keeps the same attribution.
    pub(crate) report: serde_json::Value,
}

impl Conflict {
    fn host(reason: String, port: u16, protocol: &str, address: &str) -> Conflict {
        Conflict {
            report: serde_json::json!({
                "source": "host", "port": port, "protocol": protocol, "host": address,
                "reason": reason,
            }),
            reason,
        }
    }
}

/// The command the chain uses, mirroring compose_command: the standalone
/// binary first, then the docker compose plugin. A standalone entry that
/// does not answer `version --short` with text (an unrelated shim) is
/// not compose and falls back to the plugin probe.
pub(crate) fn compose_command(repo: &Path) -> Option<Vec<String>> {
    if standalone_compose(repo) {
        return Some(vec![String::from("docker-compose")]);
    }
    let version = query(repo, &["docker", "compose", "version"])?;
    version
        .status
        .success()
        .then(|| vec![String::from("docker"), String::from("compose")])
}

fn standalone_compose(repo: &Path) -> bool {
    verbose_standalone(repo).unwrap_or_else(|| standalone_exists())
}

/// Whether the standalone binary answers a version probe with text.
/// `None` when the PATH has no standalone entry at all.
fn verbose_standalone(repo: &Path) -> Option<bool> {
    if !standalone_exists() {
        return None;
    }
    let answer = query(repo, &["docker-compose", "version", "--short"])?;
    Some(answer.status.success() && !String::from_utf8_lossy(&answer.stdout).trim().is_empty())
}

fn standalone_exists() -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("docker-compose"))
            .any(|candidate| candidate.is_file())
    })
}

/// Run one query with the legacy capture shape.
pub(crate) fn query(repo: &Path, argv: &[&str]) -> Option<std::process::Output> {
    #[cfg(test)]
    if let Some(run) = chain_fixtures::installed_runner() {
        return run(repo, argv);
    }
    spawn(repo, argv)
}

fn spawn(repo: &Path, argv: &[&str]) -> Option<std::process::Output> {
    let mut command = Command::new(argv[0]);
    command.args(&argv[1..]);
    // Compose/docker model commands need the repo as cwd; pure queries do
    // not, and a concurrently-removed cwd must not fail the spawn.
    if repo.is_dir() {
        command.current_dir(repo);
    }
    command.output().ok()
}

/// One resolved Compose invocation argument build, mirroring compose_args:
/// project scope first, the candidate env file, and the compose + override
/// files resolved.
pub(crate) fn compose_args(
    repo: &Path,
    compose: &Path,
    override_path: Option<&Path>,
    candidate_env: Option<&Path>,
) -> Vec<String> {
    let mut args = project_args_scope(repo, compose);
    if let Some(env_file) = candidate_env {
        args.push("--env-file".to_owned());
        args.push(env_file.display().to_string());
    }
    args.push("-f".to_owned());
    args.push(resolve_display(compose));
    if let Some(over) = override_path.filter(|path| path.is_file()) {
        args.push("-f".to_owned());
        args.push(resolve_display(over));
    }
    args
}

fn resolve_display(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

pub(crate) fn default_project_scope(repo: &Path) -> &'static str {
    let git_dir = std::fs::read_to_string(repo.join(".git"))
        .ok()
        .and_then(|contents| {
            contents
                .strip_prefix("gitdir: ")
                .map(str::trim)
                .map(str::to_owned)
        })
        .and_then(|path| repo.join(path).canonicalize().ok());
    if git_dir.is_some_and(|path| {
        path.parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "worktrees")
            && path.join("commondir").is_file()
    }) {
        "worktree"
    } else {
        "compose"
    }
}

/// Scope the project by checkout and Compose file.
fn project_args_scope(repo: &Path, compose: &Path) -> Vec<String> {
    let configured = crate::doctor_config::read_assignments(&repo.join(".makevn/config"), "config")
        .ok()
        .flatten()
        .and_then(|entries| {
            entries
                .into_iter()
                .rev()
                .find(|entry| entry.key == "MAKEVN_COMPOSE_PROJECT_SCOPE")
                .map(|entry| entry.value)
        })
        .unwrap_or_else(|| std::env::var("MAKEVN_COMPOSE_PROJECT_SCOPE").unwrap_or_default());
    project_args_for_scope(repo, compose, &configured)
}

pub(crate) fn project_args_for_scope(repo: &Path, compose: &Path, configured: &str) -> Vec<String> {
    let scope = if configured.is_empty() {
        default_project_scope(repo)
    } else {
        configured
    };
    if scope != "worktree" {
        return Vec::new();
    }
    let repo_display = std::fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf());
    let compose_display = std::fs::canonicalize(compose).unwrap_or_else(|_| compose.to_path_buf());
    let mut identity = repo_display.as_os_str().as_encoded_bytes().to_vec();
    identity.push(0);
    identity.extend_from_slice(compose_display.as_os_str().as_encoded_bytes());
    let digest = digest_hex(&identity);
    vec![String::from("-p"), format!("makevn-{digest}")]
}

pub(crate) fn print_runtime_scope(args: &[OsString]) -> Result<(), String> {
    match args {
        [repo] => println!("{}", default_project_scope(Path::new(repo))),
        [repo, compose] => {
            let configured = std::env::var("MAKEVN_COMPOSE_PROJECT_SCOPE").unwrap_or_default();
            for arg in project_args_for_scope(Path::new(repo), Path::new(compose), &configured) {
                println!("{arg}");
            }
        }
        _ => {
            return Err(String::from(
                "Expected a repository path and optional Compose file.",
            ))
        }
    }
    Ok(())
}

pub(crate) fn worktree_port_state(repo: &Path, compose: &str) -> serde_json::Value {
    let Some(path) = Path::new(compose)
        .canonicalize()
        .ok()
        .filter(|p| p.is_file())
    else {
        return serde_json::Value::Null;
    };
    let state = worktree_port_file(repo, &path);
    let Ok(bytes) = std::fs::read(state) else {
        return serde_json::json!({"status": "unassigned", "ports": {}});
    };
    let ports = serde_json::from_slice::<BTreeMap<String, String>>(&bytes)
        .ok()
        .filter(|ports| {
            ports.iter().all(|(name, port)| {
                name.ends_with("_HOST_PORT")
                    && name.bytes().all(|byte| {
                        byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                    })
                    && port.parse::<u16>().is_ok_and(|port| port != 0)
            })
        });
    match ports {
        Some(ports) => {
            serde_json::json!({"status": "assigned", "source": "worktree", "ports": ports})
        }
        None => serde_json::json!({"status": "invalid", "ports": {}}),
    }
}

pub(crate) fn worktree_port_file(repo: &Path, compose: &Path) -> PathBuf {
    let path = compose
        .canonicalize()
        .unwrap_or_else(|_| compose.to_path_buf());
    let digest = digest_hex(path.as_os_str().as_encoded_bytes());
    repo.join(".makevn")
        .join(format!("compose-ports-{digest}.json"))
}

fn digest_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize()[..10]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The legacy doctor diagnostics for one stack (bind_mounts.py doctor
/// mode): resolved model, bind-mount samples, and the published ports the
/// summary prints. Read-only; no container or volume provisioning.
pub(crate) fn doctor_stack_diagnostics(repo: &Path, compose: &str) -> serde_json::Value {
    let unavailable = serde_json::json!({"status": "unavailable", "checks": []});
    if compose.is_empty()
        || compose == "none"
        || compose == "not found"
        || !Path::new(compose).is_file()
    {
        return unavailable;
    }
    let Some(command) = compose_command(repo) else {
        return serde_json::json!({
            "status": "unavailable", "checks": [],
            "note": "No usable Docker Compose command found.",
        });
    };
    let Some(model) = resolved_doctor_model(repo, &command, compose, doctor_env_file(repo)) else {
        return unavailable;
    };
    let checks = volume_checks(&model);
    let status = if checks
        .iter()
        .any(|check| check["status"].as_str() == Some("error"))
    {
        "error"
    } else {
        "checked"
    };
    serde_json::json!({
        "status": status,
        "checks": checks,
        "compose": {"publishedPorts": published_ports_json(&model)},
    })
}

/// One resolved Compose model, None when the resolution or the parse fails.
fn resolved_doctor_model(
    repo: &Path,
    command: &[String],
    compose: &str,
    env_file: Option<std::path::PathBuf>,
) -> Option<serde_json::Value> {
    let compose_path = Path::new(compose);
    let override_path = compose_path.with_file_name("docker-compose.override.yml");
    let mut argv = command.to_vec();
    argv.extend(compose_args(
        repo,
        compose_path,
        Some(&override_path),
        env_file.as_deref(),
    ));
    argv.extend([
        String::from("config"),
        String::from("--format"),
        String::from("json"),
    ]);
    let output = query(repo, &argv.iter().map(String::as_str).collect::<Vec<_>>())?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice::<serde_json::Value>(&output.stdout).ok()
}

/// The legacy bind-mount checks for a resolved model (doctor mode): one
/// record per bind volume with bounded host-side samples.
fn volume_checks(model: &serde_json::Value) -> Vec<Value> {
    model["services"]
        .as_object()
        .map(|services| services.iter())
        .into_iter()
        .flatten()
        .flat_map(|(service, definition)| {
            definition["volumes"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .filter_map(|volume| volume_check(service, volume))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// One bind-volume check, None for non-bind or incomplete entries.
fn volume_check(service: &str, volume: &Value) -> Option<Value> {
    if volume["type"].as_str() != Some("bind") {
        return None;
    }
    let (Some(source), Some(target)) = (volume["source"].as_str(), volume["target"].as_str())
    else {
        return None;
    };
    if source.is_empty() || target.is_empty() {
        return None;
    }
    let mut check = serde_json::json!({
        "service": service, "source": source, "target": target,
        "status": "unverified",
    });
    match source_samples(source) {
        None => {
            check["status"] = serde_json::json!("warning");
            check["reason"] = serde_json::json!("Host source is missing or unreadable from this client; daemon visibility is unverified, not a confirmed mount failure. Remote daemon paths may differ.");
        }
        Some(samples) if samples.is_empty() => {
            check["status"] = serde_json::json!("empty_source");
            check["reason"] = serde_json::json!("Host source directory is empty; no entries are available for visibility comparison. This does not establish missing initialization data or a mount failure.");
        }
        Some(_) => {}
    }
    Some(check)
}

/// The published ports in the legacy diagnostics shape.
fn published_ports_json(model: &serde_json::Value) -> Vec<Value> {
    fixed_port_requests(model)
        .into_iter()
        .map(|request| {
            serde_json::json!({
                "service": request.service,
                "port": request.port,
                "protocol": request.protocol,
                "host": request.host,
            })
        })
        .collect()
}

/// The configured environment file the doctor diagnostics resolve with.
fn doctor_env_file(repo: &Path) -> Option<std::path::PathBuf> {
    let configured = crate::doctor_config::read_assignments(&repo.join(".makevn/config"), "config")
        .ok()
        .flatten()
        .and_then(|entries| {
            entries
                .iter()
                .filter(|entry| entry.key == "MAKEVN_COMPOSE_ENV_FILE")
                .next_back()
                .map(|entry| entry.value.clone())
        })
        .unwrap_or_default();
    if configured.is_empty() {
        return None;
    }
    let path = repo.join(configured);
    path.is_file().then_some(path)
}

/// The bounded host-source samples bind_mounts.py checks.
fn source_samples(source: &str) -> Option<Vec<String>> {
    let path = Path::new(source);
    if !path.exists() {
        return None;
    }
    if path.is_file() {
        return Some(vec![String::new()]);
    }
    let mut samples = Vec::new();
    let mut entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => return None,
    };
    for _ in 0..8 {
        let Some(entry) = entries.next() else { break };
        if let Ok(entry) = entry {
            samples.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    Some(samples)
}

/// The fixed port requests of a resolved Compose model.
pub(crate) fn fixed_port_requests(model: &serde_json::Value) -> Vec<PortRequest> {
    model
        .get("services")
        .and_then(Value::as_object)
        .map(|services| {
            services
                .iter()
                .flat_map(|(service, definition)| service_ports(service, definition))
                .collect()
        })
        .unwrap_or_default()
}

fn service_ports(service: &str, definition: &Value) -> Vec<PortRequest> {
    definition
        .get("ports")
        .and_then(Value::as_array)
        .map(|ports| {
            ports
                .iter()
                .filter_map(|port| fixed_request(service, port))
                .collect()
        })
        .unwrap_or_default()
}

fn fixed_request(service: &str, port: &Value) -> Option<PortRequest> {
    // The legacy check stringifies first, so `"25543"` and `25543` both count
    // as fixed publishes, and `0` (or `"0"`) means dynamic and skips.
    let published = match port.get("published") {
        Some(Value::String(text)) => text.parse::<u32>().ok(),
        Some(number) => number
            .as_u64()
            .and_then(|value| u16::try_from(value).ok())
            .map(u32::from),
        None => None,
    }?;
    let value = u16::try_from(published).ok().filter(|value| *value != 0)?;
    Some(PortRequest {
        service: service.to_owned(),
        port: value,
        protocol: port
            .get("protocol")
            .and_then(Value::as_str)
            .unwrap_or("tcp")
            .to_owned(),
        host: port
            .get("host_ip")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// Resolve the Compose model the current env file candidate yields.
pub(crate) fn resolved_model(
    repo: &Path,
    command: &[String],
    compose: &Path,
    override_path: Option<&Path>,
    candidate_env: &Path,
) -> Result<serde_json::Value, String> {
    let mut argv = command.to_vec();
    argv.extend(compose_args(
        repo,
        compose,
        override_path,
        Some(candidate_env),
    ));
    argv.extend([
        String::from("config"),
        String::from("--format"),
        String::from("json"),
    ]);
    let output = query(repo, &argv.iter().map(String::as_str).collect::<Vec<_>>())
        .ok_or_else(|| String::from("Docker Compose is unavailable."))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "The Compose model could not be resolved: {}",
            detail.lines().next().unwrap_or_default()
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Compose returned an invalid model: {error}"))
}

/// Whether two address strings overlap like the legacy addresses_overlap.
pub(crate) fn addresses_overlap(requested: Option<&str>, bound: &str) -> bool {
    let Some(requested) = requested.filter(|value| !value.is_empty()) else {
        return true;
    };
    if let (Ok(requested), Ok(bound)) = (
        requested.parse::<std::net::IpAddr>(),
        bound.parse::<std::net::IpAddr>(),
    ) {
        // Legacy addresses_overlap: only same-family wildcards overlap.
        let same_family = requested.is_ipv4() == bound.is_ipv4();
        return same_family
            && (requested == bound || requested.is_unspecified() || bound.is_unspecified());
    }
    requested == bound
}

/// Conflicts among the running containers' published bindings.
pub(crate) fn published_conflicts<'a>(
    requests: &[PortRequest],
    records: impl IntoIterator<Item = &'a serde_json::Value>,
) -> Vec<Conflict> {
    let mut conflicts = Vec::new();
    for record in records {
        collect_record_conflicts(record, requests, &mut conflicts);
    }
    conflicts
}

/// Every request one container record's bindings collide with.
fn collect_record_conflicts(
    record: &serde_json::Value,
    requests: &[PortRequest],
    conflicts: &mut Vec<Conflict>,
) {
    let container = record["Name"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches('/');
    let labels = record["Config"]["Labels"].as_object();
    let bindings = match record["NetworkSettings"]["Ports"].as_object() {
        Some(bindings) => bindings,
        None => return,
    };
    for (container_port, endpoints) in bindings {
        let protocol = container_port.split('/').nth(1).unwrap_or("tcp");
        let endpoints = endpoints.as_array().map(Vec::as_slice).unwrap_or_default();
        for endpoint in endpoints {
            collect_endpoint_conflicts(container, protocol, labels, endpoint, requests, conflicts);
        }
    }
}

/// Requests one published endpoint collides with.
fn collect_endpoint_conflicts(
    container: &str,
    protocol: &str,
    labels: Option<&serde_json::Map<String, serde_json::Value>>,
    endpoint: &serde_json::Value,
    requests: &[PortRequest],
    conflicts: &mut Vec<Conflict>,
) {
    let host_port = endpoint["HostPort"].as_str();
    let host_ip = endpoint["HostIp"].as_str().unwrap_or_default();
    for request in requests {
        if protocol != request.protocol
            || host_port != Some(&request.port.to_string())
            || !addresses_overlap(request.host.as_deref(), host_ip)
        {
            continue;
        }
        conflicts.push(docker_conflict(
            request, container, protocol, labels, endpoint,
        ));
    }
}

/// One container binding's conflict verdict with the legacy human reason
/// and the machine report attribution.
fn docker_conflict(
    request: &PortRequest,
    container: &str,
    protocol: &str,
    labels: Option<&serde_json::Map<String, serde_json::Value>>,
    endpoint: &serde_json::Value,
) -> Conflict {
    let label = |key: &str| {
        labels
            .and_then(|labels| labels.get(key))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let owner = label("com.docker.compose.service");
    let project = label("com.docker.compose.project");
    let working_dir = label("com.docker.compose.project.working_dir");
    let worktree = owning_worktree(&working_dir);
    let owner_context: Vec<&str> = [
        owner.as_str(),
        project.as_str(),
        worktree.as_deref().unwrap_or(working_dir.as_str()),
    ]
    .into_iter()
    .filter(|item| !item.is_empty())
    .collect();
    let suffix = if owner_context.is_empty() {
        String::new()
    } else {
        format!(" ({})", owner_context.join(", "))
    };
    let host_port = endpoint["HostPort"].as_str().unwrap_or_default();
    let host_ip = endpoint["HostIp"].as_str().unwrap_or_default();
    let reason = format!(
        "{} port {} is published by Docker container {}{}. at {}:{}.",
        protocol.to_uppercase(),
        request.port,
        container,
        suffix,
        host_ip,
        host_port,
    );
    let report = serde_json::json!({
        "service": request.service,
        "port": request.port,
        "protocol": protocol,
        "requestedHost": request.host,
        "boundHost": host_ip,
        "container": container,
        "project": project,
        "workingDir": working_dir,
        "source": "docker",
        "ownerService": owner,
        "worktree": worktree,
        "reason": reason,
    });
    Conflict { reason, report }
}

/// The legacy owning_worktree: the first ancestor with a .git entry.
fn owning_worktree(directory: &str) -> Option<String> {
    if !directory.starts_with('/') {
        return None;
    }
    let mut current = std::path::PathBuf::from(directory);
    loop {
        if current.join(".git").exists() {
            return Some(current.to_string_lossy().into_owned());
        }
        current = current.parent()?.to_path_buf();
    }
}

/// Conflicts for one proposed binding measured through host probes.
/// The legacy protocol guard: an unverifiable proposal fails the whole
/// validation with the Python ValueError wording, before any probing.
pub(crate) fn verify_host_protocol(request: &PortRequest) -> Result<(), String> {
    if request.verify_protocol() {
        return Ok(());
    }
    Err(format!(
        "Cannot verify {} host port {}.",
        request.protocol.to_uppercase(),
        request.port,
    ))
}

pub(crate) fn host_conflicts(repo: &std::path::Path, request: &PortRequest) -> Vec<Conflict> {
    propose_binds(request.host.as_deref())
        .iter()
        .filter_map(|bind| probe(bind, request))
        .map(|mut conflict| {
            conflict.attach_owner_processes(repo);
            conflict
        })
        .collect()
}

fn propose_binds(host: Option<&str>) -> Vec<String> {
    match host {
        Some(value) if !value.is_empty() => vec![value.to_owned()],
        _ => vec![String::from("0.0.0.0"), String::from("::")],
    }
}

fn probe(bind: &str, request: &PortRequest) -> Option<Conflict> {
    let address = bind.parse().ok()?;
    let endpoint = std::net::SocketAddr::new(address, request.port);
    let bind_error = bind_without_reuse(endpoint, &request.protocol)?;
    if ignore_implicit_ipv6_error(bind, request.host.as_deref(), bind_error.raw_os_error()) {
        return None;
    }
    let detail = match bind_error.kind() {
        std::io::ErrorKind::AddrInUse => "address already in use".to_owned(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        other => format!("system error {other:?}"),
    };
    Some(Conflict::host(
        format!(
            "{} port {} is unavailable on {}: {}.",
            request.protocol.to_uppercase(),
            request.port,
            bind,
            detail,
        ),
        request.port,
        &request.protocol,
        bind,
    ))
}

impl Conflict {
    /// The legacy diagnostic suffix: which processes hold the port, from
    /// lsof; failures keep the plain reason, matching the Python helper.
    fn attach_owner_processes(&mut self, repo: &std::path::Path) {
        let Some(report) = self.report.as_object_mut() else {
            return;
        };
        let port = report.get("port").and_then(Value::as_u64).unwrap_or(0);
        let protocol = report
            .get("protocol")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let owners = owner_processes(repo, port, &protocol);
        report.insert(String::from("processes"), serde_json::json!(owners));
        if owners.is_empty() {
            return;
        }
        let suffix = owners
            .iter()
            .map(|owner| format!("{} (PID {})", owner["command"], owner["pid"]))
            .collect::<Vec<_>>()
            .join(", ");
        self.reason
            .push_str(&format!(" Host processes on that port: {suffix}."));
    }
}

/// The legacy listening_processes: lsof p/c record pairs by port.
fn owner_processes(repo: &std::path::Path, port: u64, protocol: &str) -> Vec<serde_json::Value> {
    let mut owned: Vec<String> = vec![
        String::from("lsof"),
        String::from("-nP"),
        format!("-i{}:{port}", protocol.to_uppercase()),
        String::from("-Fpc"),
    ];
    if protocol == "tcp" {
        owned.push(String::from("-sTCP:LISTEN"));
    }
    let argv: Vec<&str> = owned.iter().map(String::as_str).collect();
    let Some(result) = query(repo, &argv) else {
        return Vec::new();
    };
    if !result.status.success() {
        return Vec::new();
    }
    let mut owners = Vec::new();
    let mut pid: Option<u64> = None;
    for line in String::from_utf8_lossy(&result.stdout).lines() {
        if let Some(number) = line
            .strip_prefix('p')
            .filter(|rest| rest.bytes().all(|b| b.is_ascii_digit()))
        {
            pid = number.parse().ok();
        } else if let Some(command) = line.strip_prefix('c') {
            if let Some(pid) = pid.take() {
                owners.push(serde_json::json!({"pid": pid, "command": command}));
            }
        }
    }
    owners
}

/// Bind a probe socket without SO_REUSEADDR, mirroring the legacy Python
/// `socket.bind`: std's listener enables SO_REUSEADDR, which silently
/// accepts wildcard binds over listeners that hold a specific address and
/// would conflict for Compose.
fn bind_without_reuse(endpoint: std::net::SocketAddr, protocol: &str) -> Option<std::io::Error> {
    let domain = match endpoint {
        std::net::SocketAddr::V4(_) => libc::AF_INET,
        std::net::SocketAddr::V6(_) => libc::AF_INET6,
    };
    let kind = if protocol == "tcp" {
        libc::SOCK_STREAM
    } else {
        libc::SOCK_DGRAM
    };
    unsafe {
        let fd = libc::socket(domain, kind, 0);
        if fd < 0 {
            return Some(std::io::Error::last_os_error());
        }
        let address = socket_address(endpoint);
        let bound = libc::bind(
            fd,
            (&raw const address).cast::<libc::sockaddr>(),
            socket_length(endpoint),
        );
        let error = if bound < 0 {
            Some(std::io::Error::last_os_error())
        } else {
            None
        };
        libc::close(fd);
        error
    }
}

/// The sockaddr storage `libc::bind` consumes for one endpoint.
fn socket_address(endpoint: std::net::SocketAddr) -> libc::sockaddr_storage {
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    match endpoint {
        std::net::SocketAddr::V4(address) => {
            let sin = libc::sockaddr_in {
                #[cfg(any(
                    target_os = "macos",
                    target_os = "ios",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd",
                    target_os = "dragonfly"
                ))]
                sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: address.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(address.ip().octets()),
                },
                sin_zero: [0; 8],
            };
            unsafe {
                std::ptr::copy_nonoverlapping(
                    &sin,
                    (&raw mut storage).cast::<libc::sockaddr_in>(),
                    1,
                );
            }
        }
        std::net::SocketAddr::V6(address) => {
            let sin6 = libc::sockaddr_in6 {
                #[cfg(any(
                    target_os = "macos",
                    target_os = "ios",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd",
                    target_os = "dragonfly"
                ))]
                sin6_len: std::mem::size_of::<libc::sockaddr_in6>() as u8,
                sin6_family: libc::AF_INET6 as libc::sa_family_t,
                sin6_port: address.port().to_be(),
                sin6_flowinfo: address.flowinfo(),
                sin6_addr: libc::in6_addr {
                    s6_addr: address.ip().octets(),
                },
                sin6_scope_id: address.scope_id(),
            };
            unsafe {
                std::ptr::copy_nonoverlapping(
                    &sin6,
                    (&raw mut storage).cast::<libc::sockaddr_in6>(),
                    1,
                );
            }
        }
    }
    storage
}

fn socket_length(endpoint: std::net::SocketAddr) -> libc::socklen_t {
    match endpoint {
        std::net::SocketAddr::V4(_) => std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        std::net::SocketAddr::V6(_) => std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t,
    }
}

fn ignore_implicit_ipv6_error(bind: &str, host: Option<&str>, error: Option<i32>) -> bool {
    bind == "::"
        && host.is_none_or(str::is_empty)
        && matches!(
            error,
            Some(libc::EAFNOSUPPORT | libc::EADDRNOTAVAIL | libc::EPROTONOSUPPORT)
        )
}

/// The binding requests the proposed ports must cover, like effective_ports:
/// duplicates inside one stack with overlapping addresses conflict first.
pub(crate) fn effective_ports(
    stacks: &BTreeMap<String, Vec<PortRequest>>,
    proposal: &BTreeMap<String, u16>,
) -> Result<Vec<PortRequest>, String> {
    let wanted: BTreeSet<u16> = proposal.values().copied().collect();
    let matches = matched_requests(stacks, &wanted)?;
    ensure_published(&matches, &wanted)?;
    Ok(sorted_matches(matches))
}

/// The model requests the proposal needs, rejecting in-stack duplicates.
fn matched_requests(
    stacks: &BTreeMap<String, Vec<PortRequest>>,
    wanted: &BTreeSet<u16>,
) -> Result<Vec<PortRequest>, String> {
    let mut matches = Vec::new();
    for (name, stack) in stacks {
        for (index, request) in stack.iter().enumerate() {
            if !wanted.contains(&request.port) {
                continue;
            }
            if let Some(earlier) = earlier_duplicate(stack[..index].iter(), request) {
                return Err(format!(
                    "{} services {} and {} both publish {} port {}.",
                    name,
                    request.service,
                    earlier.service,
                    request.protocol.to_uppercase(),
                    request.port,
                ));
            }
            matches.push(request.clone());
        }
    }
    Ok(matches)
}

/// The first earlier same-stack binding the request duplicates.
fn earlier_duplicate<'a>(
    earlier: impl Iterator<Item = &'a PortRequest>,
    request: &PortRequest,
) -> Option<&'a PortRequest> {
    earlier.into_iter().find(|other| {
        other.port == request.port
            && other.protocol == request.protocol
            && (addresses_overlap(
                request.host.as_deref(),
                other.host.as_deref().unwrap_or_default(),
            ) || addresses_overlap(
                other.host.as_deref(),
                request.host.as_deref().unwrap_or_default(),
            ))
    })
}

/// The legacy missing-ports check.
fn ensure_published(matches: &[PortRequest], wanted: &BTreeSet<u16>) -> Result<(), String> {
    let missing: Vec<u16> = wanted
        .iter()
        .filter(|port| !matches.iter().any(|request| request.port == **port))
        .copied()
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "The proposed ports are not published by the selected Compose stacks: {}",
        missing
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    ))
}

fn sorted_matches(mut matches: Vec<PortRequest>) -> Vec<PortRequest> {
    // The legacy effective_ports collects request tuples into a set, so
    // the same service binding presented by several stacks resolves once.
    let mut seen = std::collections::BTreeSet::new();
    matches.retain(|request| {
        seen.insert(format!(
            "{}\u{0}{}\u{0}{}\u{0}{}",
            request.service,
            request.port,
            request.protocol,
            request.host.as_deref().unwrap_or_default()
        ))
    });
    matches.sort_by_key(|request| {
        format!(
            "{}:{}:{}",
            request.port,
            request.protocol,
            request.host.clone().unwrap_or_default()
        )
    });
    matches
}

/// The running containers' published bindings (the legacy docker ps +
/// docker inspect fetch behind docker_port_conflicts).
pub(crate) fn running_records(repo: &Path) -> Result<Vec<serde_json::Value>, String> {
    let ids = listed_container_ids(repo)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut argv: Vec<String> = vec![String::from("docker"), String::from("inspect")];
    argv.extend(ids);
    let str_argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let records = query(repo, &str_argv)
        .ok_or_else(|| String::from("Docker port bindings could not be verified."))?;
    if !records.status.success() {
        return Err(String::from("Docker port bindings could not be verified."));
    }
    serde_json::from_slice(&records.stdout)
        .map_err(|error| format!("Docker returned invalid container records: {error}"))
}

/// The running container ids, empty when no engine answers.
fn listed_container_ids(repo: &Path) -> Result<Vec<String>, String> {
    let listed = query(repo, &["docker", "ps", "-q"])
        .ok_or_else(|| String::from("Running Docker containers could not be checked."))?;
    if !listed.status.success() {
        return Err(String::from(
            "Running Docker containers could not be checked.",
        ));
    }
    Ok(String::from_utf8_lossy(&listed.stdout)
        .split_whitespace()
        .map(str::to_owned)
        .collect())
}

/// The legacy require_local_docker: verify the endpoint is a local socket
/// when a context or host is configured; the default engine is accepted.
pub(crate) fn require_local_socket(repo: &Path) -> Result<(), String> {
    let configured = docker_endpoint_envs();
    if configured.is_none() {
        return Ok(());
    }
    verified_local_endpoint(repo, configured.as_ref())
}

/// The configured `DOCKER_CONTEXT`/`DOCKER_HOST` pair, when anything is set.
enum EndpointSource {
    Context(String),
    Host(String),
}

fn docker_endpoint_envs() -> Option<EndpointSource> {
    let context = std::env::var("DOCKER_CONTEXT")
        .ok()
        .filter(|value| !value.is_empty());
    if let Some(context) = context {
        return Some(EndpointSource::Context(context));
    }
    let host = std::env::var("DOCKER_HOST")
        .ok()
        .filter(|value| !value.is_empty());
    host.map(EndpointSource::Host)
}

/// The context-inspect query for one configured source.
fn inspect_argv(source: Option<&EndpointSource>) -> Vec<String> {
    let mut argv: Vec<String> = vec![
        String::from("docker"),
        String::from("context"),
        String::from("inspect"),
        String::from("--format"),
        String::from("{{.Endpoints.docker.Host}}"),
    ];
    if let Some(EndpointSource::Context(context)) = source {
        argv.push(context.clone());
    }
    argv
}

fn verified_local_endpoint(repo: &Path, source: Option<&EndpointSource>) -> Result<(), String> {
    let argv = inspect_argv(source);
    let str_argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let output = query(repo, &str_argv)
        .ok_or_else(|| String::from("Docker context could not be verified."))?;
    if !output.status.success() {
        // With DOCKER_HOST alone the CLI refuses to inspect the default
        // context (rc 8, empty stderr); the requirement is still verifiable
        // from the configured endpoint itself.
        if let Some(EndpointSource::Host(host)) = source {
            if host.starts_with("unix://") {
                return Ok(());
            }
        }
        return Err(String::from("Docker context could not be verified."));
    }
    let endpoint = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if endpoint.starts_with("unix://") {
        Ok(())
    } else {
        Err(String::from(
            "Compose port configuration requires a local Docker socket to verify host ports.",
        ))
    }
}

/// The stack files the legacy proposal resolves: boot and e2e compose from
/// the doctor snapshot.
pub(crate) struct StackFiles {
    pub(crate) name: &'static str,
    pub(crate) path: Option<PathBuf>,
}

/// The two stacks a doctor snapshot exposes, mapped to chain inputs.
pub(crate) fn stack_files_for(boot: &str, e2e: &str) -> Vec<StackFiles> {
    vec![stack_file(boot, "boot"), stack_file(e2e, "Karate")]
}

fn stack_file(value: &str, name: &'static str) -> StackFiles {
    let usable = !value.is_empty()
        && value != "none"
        && value != "not found"
        && !value.starts_with("ambiguous");
    StackFiles {
        name,
        path: usable.then(|| PathBuf::from(value)),
    }
}

/// The complete legacy verification: local socket, resolved models,
/// effective ports, sentinel proof, Docker bindings, then host probes.
pub(crate) fn verify_chain(
    repo: &Path,
    stacks: &[StackFiles],
    candidate_env: &Path,
    proposal: &BTreeMap<String, u16>,
    content: &[u8],
) -> Result<Vec<Conflict>, String> {
    let command = prepare_chain(repo)?;
    let resolved = resolve_stacks(repo, &command, stacks, candidate_env)?;
    let published = effective_ports(&resolved, proposal)?;
    let records = running_records(repo)?;
    let conflicts = conflict_report(repo, &published, &records)?;
    finalize_chain(
        repo,
        &command,
        stacks,
        candidate_env,
        proposal,
        content,
        conflicts,
        &resolved,
    )
}

/// The prerequisite steps: the local-socket guard and the Compose command.
fn prepare_chain(repo: &Path) -> Result<Vec<String>, String> {
    require_local_socket(repo)?;
    compose_command(repo).ok_or_else(|| String::from("Docker Compose is unavailable."))
}

/// The legacy tail: resolve the sentinel proof only when no conflict was
/// found, then hand the conflict list back either way.
#[allow(clippy::too_many_arguments)]
fn finalize_chain(
    repo: &Path,
    command: &[String],
    stacks: &[StackFiles],
    candidate_env: &Path,
    proposal: &BTreeMap<String, u16>,
    content: &[u8],
    conflicts: Vec<Conflict>,
    resolved: &BTreeMap<String, Vec<PortRequest>>,
) -> Result<Vec<Conflict>, String> {
    if !conflicts.is_empty() {
        return Ok(conflicts);
    }
    sentinel_proof(
        repo,
        command,
        stacks,
        candidate_env,
        proposal,
        content,
        resolved,
    )?;
    Ok(conflicts)
}

/// The running-container and host-listener conflicts the legacy reports.
fn conflict_report(
    repo: &Path,
    published: &[PortRequest],
    records: &[serde_json::Value],
) -> Result<Vec<Conflict>, String> {
    let mut conflicts = published_conflicts(published, records);
    if !conflicts.is_empty() {
        return Ok(conflicts);
    }
    for request in published {
        if records.iter().any(|record| covers_binding(record, request)) {
            continue;
        }
        verify_host_protocol(request)?;
        conflicts.extend(host_conflicts(repo, request));
    }
    Ok(conflicts)
}

/// The legacy sentinel proof: re-resolve the stack models with distinct
/// high sentinel ports substituted into the candidate file, proving every
/// proposed variable controls a published binding.
fn sentinel_proof(
    repo: &Path,
    command: &[String],
    stacks: &[StackFiles],
    candidate_env: &Path,
    proposal: &BTreeMap<String, u16>,
    content: &[u8],
    resolved: &BTreeMap<String, Vec<PortRequest>>,
) -> Result<(), String> {
    let excluded = resolved
        .values()
        .flatten()
        .map(|request| request.port)
        .collect();
    let sentinels = sentinel_values(proposal, &excluded)?;
    let original = std::str::from_utf8(content).map_err(|error| error.to_string())?;
    let sentinel_bytes =
        crate::doctor_setup::compose_ports_file_text(original, &sentinel_json(&sentinels))
            .map_err(|error| error.message().to_owned())?;
    let mut scratch =
        crate::doctor_config::staged_file(candidate_env).map_err(|error| error.message())?;
    crate::doctor_config::write_staged(&mut scratch, sentinel_bytes.as_bytes(), 0o600)?;
    let resolved = resolve_stacks(repo, command, stacks, scratch.path())?;
    let proven = effective_ports(&resolved, &sentinels)
        .map_err(|error| format!("Sentinel resolution rejected: {error}"));
    proven.map(|_| ())
}

fn resolve_stacks(
    repo: &Path,
    command: &[String],
    stacks: &[StackFiles],
    candidate_env: &Path,
) -> Result<BTreeMap<String, Vec<PortRequest>>, String> {
    let mut resolved = BTreeMap::new();
    for stack in stacks {
        let Some(compose) = stack.path.as_ref() else {
            continue;
        };
        if !compose.is_file() {
            return Err(format!(
                "Resolve the {} Compose selection before configuring ports.",
                stack.name,
            ));
        }
        let override_path = compose.with_file_name("docker-compose.override.yml");
        let model = resolved_model(repo, command, compose, Some(&override_path), candidate_env)?;
        resolved.insert(stack.name.to_owned(), fixed_port_requests(&model));
    }
    Ok(resolved)
}

fn sentinel_json(
    values: &std::collections::BTreeMap<String, u16>,
) -> serde_json::Map<String, serde_json::Value> {
    values
        .iter()
        .map(|(name, port)| (name.clone(), serde_json::json!(port)))
        .collect()
}

/// The legacy sentinel assignment: distinct ports above the excluded set.
fn sentinel_values(
    proposal: &std::collections::BTreeMap<String, u16>,
    published: &BTreeSet<u16>,
) -> Result<std::collections::BTreeMap<String, u16>, String> {
    let excluded: BTreeSet<u16> = proposal
        .values()
        .copied()
        .chain(published.iter().copied())
        .collect();
    let mut sentinels = std::collections::BTreeMap::new();
    let mut candidates = (1..=u16::MAX).rev().filter(|port| !excluded.contains(port));
    for name in proposal.keys() {
        let candidate = candidates
            .next()
            .ok_or_else(|| String::from("Too many Compose port variables in one proposal."))?;
        sentinels.insert(name.clone(), candidate);
    }
    if sentinels.len() != proposal.len() {
        return Err(String::from(
            "Too many Compose port variables in one proposal.",
        ));
    }
    Ok(sentinels)
}

/// Whether one container record already publishes the proposed binding.
fn covers_binding(record: &serde_json::Value, request: &PortRequest) -> bool {
    let bindings = record["NetworkSettings"]["Ports"].as_object();
    let Some(bindings) = bindings else {
        return false;
    };
    bindings.iter().any(|(container_port, endpoints)| {
        container_port.split('/').nth(1).unwrap_or("tcp") == request.protocol
            && endpoints
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .any(|endpoint| endpoint["HostPort"].as_str() == Some(&request.port.to_string()))
    })
}

#[cfg(test)]
#[path = "compose_docker_fixtures.rs"]
pub(crate) mod chain_fixtures;
#[cfg(test)]
#[path = "compose_docker_test.rs"]
mod tests;
