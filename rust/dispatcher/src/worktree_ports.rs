//! Allocate and persist isolated Compose ports before the engine starts.

use crate::compose_docker::{
    self, addresses_overlap, compose_args, fixed_port_requests, host_conflicts,
    published_conflicts, PortRequest,
};
use regex::Regex;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

type Settings = BTreeMap<String, String>;
const APP_PORT: &str = "MAKEVN_APP_HOST_PORT";
static PORT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z_][A-Z0-9_]*_HOST_PORT$").unwrap());
static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}").unwrap());
static COMPOSE_PORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{([A-Z_][A-Z0-9_]*_HOST_PORT)(?:[:?+\-]|\})").unwrap());

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    let command = args
        .first()
        .and_then(|arg| arg.to_str())
        .unwrap_or_default();
    let (repo, compose) = match args {
        [_, repo, compose, ..] => (Path::new(repo), Path::new(compose)),
        _ => {
            return Err(String::from(
                "Expected a mode, repository and Compose file.",
            ))
        }
    };
    let assignment = match (command, args) {
        ("report", [_, _, _]) => return report(repo, compose),
        ("prepare", [_, _, _, over, executable, profile, fd]) => {
            lock(fd)?;
            prepare(repo, compose, Path::new(over), executable, profile)?
        }
        ("load-locked", [_, _, _, fd]) => {
            lock(fd)?;
            load_ports(repo, compose)?
        }
        ("load-compose", [_, _, _]) => load_ports(repo, compose)?,
        ("load", [_, _, _]) => {
            let ports = load_ports(repo, compose)?;
            let mut env = client_environment(&client_settings(repo)?, &ports)?;
            env.extend(ports);
            env
        }
        _ => return Err(String::from("Invalid isolated Compose port operation.")),
    };
    for (name, value) in assignment {
        println!("{name}={value}");
    }
    Ok(())
}

fn report(repo: &Path, compose: &Path) -> Result<(), String> {
    let ports = load_ports(repo, compose)?;
    let args = compose_args(repo, compose, None, None);
    let project = args
        .windows(2)
        .find(|pair| pair[0] == "-p")
        .map(|pair| pair[1].as_str());
    let published: Vec<_> = compose_docker::running_records(repo)?
        .into_iter()
        .filter(|record| {
            project.is_some_and(|name| {
                record["Config"]["Labels"]["com.docker.compose.project"] == name
            })
        })
        .map(|record| {
            serde_json::json!({
                "service": record["Config"]["Labels"]["com.docker.compose.service"],
                "bindings": record["NetworkSettings"]["Ports"]
            })
        })
        .collect();
    println!(
        "Compose worktree ports: {}",
        serde_json::json!({
            "project": project, "composeFile": compose, "assigned": ports, "published": published
        })
    );
    Ok(())
}

fn lock(fd: &OsString) -> Result<(), String> {
    let descriptor = fd
        .to_str()
        .and_then(|value| value.parse::<i32>().ok())
        .ok_or_else(|| String::from("Invalid Compose startup lock descriptor."))?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        // The shell retains its copy of this descriptor until lifecycle work finishes.
        if unsafe { libc::flock(descriptor, libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::WouldBlock {
            return Err(format!("Could not lock Compose startup: {error}"));
        }
        if Instant::now() >= deadline {
            return Err(String::from(
                "Another MakeVN Compose startup still holds the port allocation lock.",
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn read_json<T: Default + DeserializeOwned>(path: &Path) -> Result<T, String> {
    match fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn load_ports(repo: &Path, compose: &Path) -> Result<Settings, String> {
    let ports: Settings = read_json(&compose_docker::worktree_port_file(repo, compose))?;
    if ports.iter().all(|(name, port)| {
        PORT_NAME.is_match(name)
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|port| port != 0)
    }) {
        Ok(ports)
    } else {
        Err(String::from("Invalid MakeVN isolated Compose port state."))
    }
}

fn client_settings(repo: &Path) -> Result<Settings, String> {
    read_json(&repo.join(".makevn/worktree-clients.json"))
}

fn client_environment(settings: &Settings, ports: &Settings) -> Result<Settings, String> {
    if ports.is_empty() {
        return Ok(Settings::new());
    }
    settings
        .iter()
        .map(|(name, template)| {
            let supported = matches!(
                name.as_str(),
                "MAKEVN_APP_HEALTH_URL"
                    | "MAKEVN_KAFKA_BOOTSTRAP_SERVERS"
                    | "SERVER_PORT"
                    | "SPRING_DATASOURCE_URL"
                    | "SPRING_KAFKA_BOOTSTRAP_SERVERS"
            ) || name.strip_prefix("KARATE_").is_some_and(|suffix| {
                !suffix.is_empty()
                    && suffix.bytes().all(|byte| {
                        byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                    })
            });
            if !supported || template.contains(['\n', '\r', '\0']) {
                return Err(format!("Invalid worktree client setting: {name}"));
            }
            for capture in REFERENCE.captures_iter(template) {
                if !ports.contains_key(&capture[1]) {
                    return Err(format!(
                        "Worktree client setting {name} references unavailable port {}.",
                        &capture[1]
                    ));
                }
            }
            let value = REFERENCE.replace_all(template, |capture: &regex::Captures<'_>| {
                ports[&capture[1]].clone()
            });
            Ok((name.clone(), value.into_owned()))
        })
        .collect()
}

fn candidate_variables(compose: &Path, over: &Path) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    for path in [compose, over].into_iter().filter(|path| path.is_file()) {
        let content =
            fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        for capture in COMPOSE_PORT.captures_iter(&content) {
            if !content[..capture.get(0).unwrap().start()].ends_with('$') {
                names.insert(capture[1].to_owned());
            }
        }
    }
    Ok(names)
}

fn bindings(repo: &Path, command: &[String], ports: &Settings) -> Result<Vec<PortRequest>, String> {
    let mut process = Command::new(&command[0]);
    process
        .args(&command[1..])
        .args(["config", "--format", "json"])
        .current_dir(repo)
        .envs(ports);
    let output = crate::docker_resources::capture_compose_config(process).map_err(|error| {
        format!("Compose could not resolve the isolated ports: {error}. Check the selected files, required environment variables and support for config --format json.")
    })?;
    let model = serde_json::from_slice(&output)
        .map_err(|error| format!("Compose returned an invalid model: {error}"))?;
    Ok(fixed_port_requests(&model))
}

fn discover(
    repo: &Path,
    command: &[String],
    names: BTreeSet<String>,
    previous: &Settings,
) -> Result<(BTreeMap<String, Vec<PortRequest>>, BTreeSet<u16>), String> {
    let mut initial: Settings = names
        .iter()
        .zip((49152..=65000u16).rev())
        .map(|(name, port)| (name.clone(), port.to_string()))
        .collect();
    if initial.len() != names.len() {
        return Err(String::from("Too many Compose port variables."));
    }
    initial.extend(previous.clone());
    let excluded: BTreeSet<_> = bindings(repo, command, &initial)?
        .into_iter()
        .map(|request| request.port)
        .collect();
    let probes: BTreeMap<_, _> = names
        .into_iter()
        .zip(
            (49152..=65000u16)
                .rev()
                .filter(|port| !excluded.contains(port)),
        )
        .collect();
    let overrides = probes
        .iter()
        .map(|(name, port)| (name.clone(), port.to_string()))
        .collect();
    let probe_model = bindings(repo, command, &overrides)?;
    let published = probes
        .into_iter()
        .filter_map(|(name, port)| {
            let requests: Vec<_> = probe_model
                .iter()
                .filter(|request| request.port == port)
                .cloned()
                .collect();
            (!requests.is_empty()).then_some((name, requests))
        })
        .collect();
    Ok((published, excluded))
}

fn owns_request(record: &Value, request: &PortRequest, project: &str, compose: &Path) -> bool {
    let labels = &record["Config"]["Labels"];
    labels["com.docker.compose.project"] == project
        && labels["com.docker.compose.service"] == request.service
        && labels["com.docker.compose.project.config_files"]
            .as_str()
            .is_some_and(|files| files.split(',').any(|file| Path::new(file) == compose))
        && labels["com.docker.compose.project.working_dir"]
            .as_str()
            .map(Path::new)
            == compose.parent()
}

fn available(
    port: u16,
    requests: &[PortRequest],
    running: &[Value],
    project: &str,
    compose: &Path,
) -> bool {
    requests.iter().all(|request| {
        let request = PortRequest {
            port,
            ..request.clone()
        };
        let (owned, other): (Vec<_>, Vec<_>) = running
            .iter()
            .partition(|record| owns_request(record, &request, project, compose));
        if !published_conflicts(std::slice::from_ref(&request), other).is_empty() {
            return false;
        }
        port_is_bound(&owned, &request) || host_conflicts(&request).is_empty()
    })
}

fn port_is_bound(records: &[&Value], request: &PortRequest) -> bool {
    let port = request.port.to_string();
    records
        .iter()
        .filter_map(|record| record["NetworkSettings"]["Ports"].as_object())
        .flat_map(|ports| ports.iter())
        .filter(|(container, _)| container.split('/').nth(1) == Some(&request.protocol))
        .filter_map(|(_, endpoints)| endpoints.as_array())
        .flatten()
        .any(|endpoint| {
            endpoint["HostPort"] == port
                && endpoint["HostIp"]
                    .as_str()
                    .is_some_and(|host| addresses_overlap(request.host.as_deref(), host))
        })
}

fn select_port(
    previous: Option<&String>,
    requests: &[PortRequest],
    excluded: &BTreeSet<u16>,
    running: &[Value],
    project: &str,
    compose: &Path,
) -> Result<u16, String> {
    if let Some(port) = previous
        .and_then(|value| value.parse().ok())
        .filter(|port| available(*port, requests, running, project, compose))
    {
        return Ok(port);
    }
    for _ in 0..32 {
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|probe| probe.local_addr())
            .map_err(|error| format!("Could not request an isolated port: {error}"))?
            .port();
        if !excluded.contains(&port) && available(port, requests, running, project, compose) {
            return Ok(port);
        }
    }
    Err(String::from(
        "Could not allocate an available isolated Compose port.",
    ))
}

fn prepare(
    repo: &Path,
    compose: &Path,
    over: &Path,
    executable: &OsString,
    profile: &OsString,
) -> Result<Settings, String> {
    let settings = client_settings(repo)?;
    let previous = load_ports(repo, compose)?;
    let names = candidate_variables(compose, over)?;
    let state = compose_docker::worktree_port_file(repo, compose);
    let original = match fs::read(&state) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(format!("{}: {error}", state.display())),
    };
    let app_port = settings
        .values()
        .any(|template| template.contains("${MAKEVN_APP_HOST_PORT}"));
    if names.is_empty() && !app_port && settings.is_empty() && previous.is_empty() {
        return Ok(Settings::new());
    }
    compose_docker::require_local_socket(repo)?;
    let compose = compose.canonicalize().map_err(|error| error.to_string())?;
    let env = std::env::var_os("MAKEVN_COMPOSE_ENV_FILE")
        .filter(|value| !value.is_empty())
        .map(|value| repo.join(value));
    if let Some(path) = env.as_ref().filter(|path| !path.is_file()) {
        return Err(format!(
            "Compose environment file does not exist: {}",
            path.display()
        ));
    }
    let mut command: Vec<String> = executable
        .to_string_lossy()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if command.is_empty() {
        return Err(String::from("Docker Compose command is missing."));
    }
    let args = compose_args(repo, &compose, Some(over), env.as_deref());
    let project = args
        .windows(2)
        .find(|pair| pair[0] == "-p")
        .map(|pair| pair[1].clone())
        .unwrap_or_default();
    command.extend(args);
    if !profile.is_empty() {
        command.extend([
            "--profile".to_owned(),
            profile.to_string_lossy().into_owned(),
        ]);
    }
    let (mut published, mut excluded) = discover(repo, &command, names, &previous)?;
    let running = compose_docker::running_records(repo)?;
    if app_port && !published.contains_key(APP_PORT) {
        published.insert(
            APP_PORT.into(),
            vec![PortRequest {
                service: String::new(),
                port: 0,
                protocol: "tcp".into(),
                host: Some("127.0.0.1".into()),
            }],
        );
    }
    excluded.extend(
        previous
            .values()
            .filter_map(|value| value.parse::<u16>().ok()),
    );
    let mut ports = Settings::new();
    for (name, requests) in &published {
        let port = select_port(
            previous.get(name),
            requests,
            &excluded,
            &running,
            &project,
            &compose,
        )?;
        excluded.insert(port);
        ports.insert(name.clone(), port.to_string());
    }
    let mut environment = client_environment(&settings, &ports)?;
    environment.extend(ports.clone());
    if ports != previous {
        let verified: BTreeSet<_> = bindings(repo, &command, &ports)?
            .into_iter()
            .map(|request| request.port.to_string())
            .collect();
        if published
            .iter()
            .any(|(name, requests)| requests[0].port != 0 && !verified.contains(&ports[name]))
        {
            return Err(String::from(
                "Compose did not publish every assigned worktree port.",
            ));
        }
        fs::create_dir_all(repo.join(".makevn")).map_err(|error| error.to_string())?;
        let bytes = serde_json::to_vec(&ports).map_err(|error| error.to_string())?;
        crate::doctor_config::publish_env_bytes(&state, &bytes, Some(&original))
            .map_err(|error| format!("Could not save isolated port assignments: {error:?}"))?;
    }
    Ok(environment)
}
