use crate::doctor_config::{read_assignments, Assignment};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "managed_it.rs"]
mod managed_it;

const SETTING: &str = "MAKEVN_LOCAL_CONTAINERS";
const PROFILE: &str = "MAKEVN_PROFILE_VERIFY_IT_LOCAL_CONTAINERS";

struct EffectiveContainers {
    source: &'static str,
    value: Option<String>,
    candidates: Value,
    conflict: bool,
}

impl EffectiveContainers {
    fn load(repo: &Path) -> Result<Self, String> {
        let config = read_assignments(&repo.join(".makevn/config"), "MakeVN config")?;
        let profile = read_assignments(&repo.join(".makevn/profile.env"), "MakeVN profile")?;
        let inputs = [
            ("run", runtime_env("MAKEVN_RUN_LOCAL_CONTAINERS")),
            ("environment", runtime_env("LOCAL_CONTAINERS")),
            ("repository", setting(config.as_deref(), SETTING)),
            ("profile", setting(profile.as_deref(), PROFILE)),
        ];
        Ok(Self::resolve(inputs))
    }

    fn resolve(inputs: [(&'static str, Option<String>); 4]) -> Self {
        let (source, value) = inputs
            .iter()
            .find(|(_, value)| value.is_some())
            .cloned()
            .unwrap_or(("unset", None));
        let conflict = inputs
            .iter()
            .filter_map(|(_, candidate)| candidate.as_deref())
            .any(|candidate| {
                Some(container_intent(candidate)) != value.as_deref().map(container_intent)
            });
        let candidates = inputs
            .into_iter()
            .map(|(key, value)| (key.to_owned(), candidate(value.as_deref())))
            .collect::<serde_json::Map<String, Value>>();
        Self {
            source,
            value,
            candidates: Value::Object(candidates),
            conflict,
        }
    }

    fn diagnostic(&self) -> Value {
        json!({
            "source": self.source,
            "value": candidate(self.value.as_deref()),
            "status": if self.value.as_deref().is_some_and(|value| container_intent(value).is_none()) { "invalid" } else { "resolved" },
            "conflict": self.conflict,
            "candidates": self.candidates,
        })
    }
}

fn setting(assignments: Option<&[Assignment]>, key: &str) -> Option<String> {
    assignments?
        .iter()
        .rev()
        .find(|assignment| assignment.key == key)
        .map(|assignment| assignment.value.clone())
}

fn runtime_env(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.into_string().unwrap_or_else(|_| "\u{fffd}".into()))
}

fn candidate(value: Option<&str>) -> Value {
    match value {
        Some(value) if container_intent(value).is_none() => json!({"status": "invalid"}),
        _ => json!(value),
    }
}

fn container_intent(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" => Some(true),
        "" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

const READINESS_INPUTS: &[&str] = &[
    ".makevn/config",
    ".makevn/profile.env",
    ".makevn/worktree-clients.json",
    ".env",
];

fn fingerprint(repo: &Path, compose: &Path, docker_env: &Path) -> Result<String, String> {
    let (files, keys) = readiness_inputs(repo, compose, docker_env)?;
    let mut digest = Sha256::new();
    update_digest(&mut digest, repo.as_os_str().as_encoded_bytes());
    update_digest(&mut digest, compose.as_os_str().as_encoded_bytes());
    for path in files {
        digest_file(&mut digest, &path)?;
    }
    for key in keys {
        digest_environment(&mut digest, &key);
    }
    Ok(hex_digest(digest))
}

fn readiness_inputs(
    repo: &Path,
    compose: &Path,
    docker_env: &Path,
) -> Result<(Vec<PathBuf>, BTreeSet<String>), String> {
    let selected = compose
        .is_file()
        .then(|| compose.canonicalize())
        .transpose()
        .map_err(|error| error.to_string())?;
    let mut files = READINESS_INPUTS
        .iter()
        .map(|name| repo.join(name))
        .collect::<Vec<_>>();
    let mut keys = BTreeSet::from([
        "DOCKER_HOST".to_owned(),
        "DOCKER_CONTEXT".to_owned(),
        "DOCKER_CONFIG".to_owned(),
        "COMPOSE_PROFILES".to_owned(),
        "COMPOSE_PROJECT_NAME".to_owned(),
        "COMPOSE_ENV_FILES".to_owned(),
        "COMPOSE_DISABLE_ENV_FILE".to_owned(),
        "MAKEVN_COMPOSE_PROJECT_SCOPE".to_owned(),
        "LOCAL_CONTAINERS".to_owned(),
        "MAKEVN_RUN_LOCAL_CONTAINERS".to_owned(),
    ]);
    if let Some(selected) = &selected {
        add_compose_inputs(repo, selected, &mut files, &mut keys)?;
    }
    if !docker_env.as_os_str().is_empty() {
        files.push(repo.join(docker_env));
    }
    Ok((files, keys))
}

fn add_compose_inputs(
    repo: &Path,
    selected: &Path,
    files: &mut Vec<PathBuf>,
    keys: &mut BTreeSet<String>,
) -> Result<(), String> {
    let directory = selected.parent().ok_or("Compose file has no parent")?;
    let over = directory.join("docker-compose.override.yml");
    keys.extend(compose_environment_keys(selected)?);
    if over.is_file() {
        keys.extend(compose_environment_keys(&over)?);
    }
    files.extend([
        selected.to_path_buf(),
        over,
        directory.join(".env"),
        crate::compose_docker::worktree_port_file(repo, selected),
    ]);
    Ok(())
}

fn digest_file(digest: &mut Sha256, path: &Path) -> Result<(), String> {
    update_digest(digest, path.as_os_str().as_encoded_bytes());
    match fs::read(path) {
        Ok(content) => {
            digest.update([1]);
            update_digest(digest, &content);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => digest.update([0]),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    }
    Ok(())
}

fn digest_environment(digest: &mut Sha256, key: &str) {
    update_digest(digest, key.as_bytes());
    match std::env::var_os(key) {
        Some(value) => {
            digest.update([1]);
            update_digest(digest, value.as_encoded_bytes());
        }
        None => digest.update([0]),
    }
}

fn compose_environment_keys(path: &Path) -> Result<Vec<String>, String> {
    let source =
        fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let reference =
        regex::Regex::new(r"\$\{?([A-Za-z_][A-Za-z0-9_]*)").expect("valid variable pattern");
    Ok(reference
        .captures_iter(&source)
        .map(|capture| capture[1].to_owned())
        .collect())
}

fn hex_digest(digest: Sha256) -> String {
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn update_digest(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_le_bytes());
    digest.update(bytes);
}

pub(crate) fn doctor(repo: &Path, compose: &str, docker_env: &str) -> Value {
    let containers = EffectiveContainers::load(repo)
        .map(|containers| containers.diagnostic())
        .unwrap_or_else(|error| json!({"source": "unavailable", "diagnostic": error}));
    let compose = Path::new(compose);
    let fingerprint = fingerprint(repo, compose, Path::new(docker_env));
    let readiness = match fingerprint {
        Err(error) => json!({"status": "unavailable", "diagnostic": error}),
        Ok(fingerprint) if compose.is_file() => json!({
            "status": "check_required",
            "fingerprint": fingerprint,
            "nextAction": {
                "tool": "docker_ps_required",
                "arguments": {"repo": repo, "compose": "boot", "compose-file": compose},
            },
        }),
        Ok(fingerprint) => json!({
            "status": if compose == Path::new("none") { "disabled" } else { "unselected" },
            "fingerprint": fingerprint,
        }),
    };
    json!({"localContainers": containers, "readiness": readiness})
}

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    let [mode, rest @ ..] = args else {
        return Err("Invalid internal runtime-config arguments".into());
    };
    dispatch(mode.to_str(), rest)
}

fn dispatch(mode: Option<&str>, args: &[OsString]) -> Result<(), String> {
    match (mode, args) {
        (Some("local-containers" | "local-containers-env"), [repo]) => {
            print_local_containers(Path::new(repo), mode == Some("local-containers-env"))
        }
        (Some("managed-it"), rest) => managed_it::run(rest).map(|code| std::process::exit(code)),
        (Some("lock"), [fd]) => crate::worktree_ports::lock(fd),
        (Some("stack-key"), [repo]) => {
            let mut digest = Sha256::new();
            update_digest(&mut digest, Path::new(repo).as_os_str().as_encoded_bytes());
            println!("{}", hex_digest(digest));
            Ok(())
        }
        (Some("fingerprint"), [repo, compose, docker_env]) => {
            fingerprint(Path::new(repo), Path::new(compose), Path::new(docker_env))
                .map(|value| println!("{value}"))
        }
        _ => Err("Invalid internal runtime-config arguments".into()),
    }
}

fn print_local_containers(repo: &Path, print_assignment: bool) -> Result<(), String> {
    let Some(value) = EffectiveContainers::load(repo)?.value else {
        return Ok(());
    };
    if container_intent(&value).is_none() {
        return Err("Invalid LOCAL_CONTAINERS setting. Use true, false or an empty value.".into());
    }
    let prefix = if print_assignment {
        "LOCAL_CONTAINERS="
    } else {
        ""
    };
    println!("{prefix}{value}");
    Ok(())
}

#[cfg(test)]
#[path = "runtime_config_test.rs"]
mod tests;
