use crate::{compose_docker, worktree_ports};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const WAIT_SECONDS: &str = "30";

pub(super) fn run(args: &[OsString]) -> Result<i32, String> {
    let interrupted = interruption_flag()?;
    execute(args, &interrupted)
}

fn execute(args: &[OsString], interrupted: &AtomicBool) -> Result<i32, String> {
    let [repo, compose, scope, backend, command, rest @ ..] = args else {
        return Err("Invalid managed IT invocation.".into());
    };
    let repo = Path::new(repo);
    let compose = Path::new(compose).canonicalize().map_err(|error| {
        format!("Cannot resolve the selected Compose file for managed IT: {error}")
    })?;
    let stack = Stack {
        repo,
        compose: &compose,
        backend: Path::new(backend),
    };
    let _lock = reserve(repo)?;
    compose_docker::require_local_socket(repo)?;
    let request = Verification { command, rest };
    verify(&stack, scope, &request, interrupted)
}

struct Verification<'a> {
    command: &'a OsString,
    rest: &'a [OsString],
}

impl Verification<'_> {
    fn run(&self, stack: &Stack<'_>) -> Result<i32, String> {
        let mut process = stack.backend_command(self.command);
        if let Some(metadata) = std::env::var_os("MAKEVN_BACKEND_METADATA_OUT") {
            process.arg("--metadata-out").arg(metadata);
        }
        process
            .args(self.rest)
            .status()
            .map(exit_code)
            .map_err(|error| format!("Could not run verification: {error}"))
    }
}

fn verify(
    stack: &Stack<'_>,
    scope: &OsString,
    request: &Verification<'_>,
    interrupted: &AtomicBool,
) -> Result<i32, String> {
    let first_check = stack.readiness(None)?;
    match startup_needed(&first_check) {
        Readiness::Ready => request.run(stack),
        Readiness::Starting => wait_ready(stack).and_then(|()| request.run(stack)),
        Readiness::Blocked => require_ready(first_check).map(|()| 0),
        Readiness::StartupNeeded => {
            relay(&first_check)?;
            start_and_verify(stack, scope, request, interrupted)
        }
    }
}

fn wait_ready(stack: &Stack<'_>) -> Result<(), String> {
    stack.readiness(Some(WAIT_SECONDS)).and_then(require_ready)
}

fn start_and_verify(
    stack: &Stack<'_>,
    scope: &OsString,
    request: &Verification<'_>,
    interrupted: &AtomicBool,
) -> Result<i32, String> {
    if scope != "worktree" {
        return Err("Managed IT starts services only in worktree Compose scope. Set MAKEVN_COMPOSE_PROJECT_SCOPE=worktree, or start and validate the approved shared stack explicitly.".into());
    }
    let project_args =
        compose_docker::project_args_for_scope(stack.repo, stack.compose, "worktree");
    let (startup, cleanup) = stack.start(&project_args[1])?;
    let result = verify_after_start(stack, request, interrupted, startup);
    report_verification(result, stack.cleanup(&cleanup))
}

fn verify_after_start(
    stack: &Stack<'_>,
    request: &Verification<'_>,
    interrupted: &AtomicBool,
    startup: io::Result<ExitStatus>,
) -> Result<i32, String> {
    if interrupted.load(Ordering::Relaxed) {
        return Ok(130);
    }
    match startup {
        Ok(status) if status.success() => wait_ready(stack).and_then(|()| {
            if interrupted.load(Ordering::Relaxed) {
                Ok(130)
            } else {
                request.run(stack)
            }
        }),
        Ok(status) => Ok(exit_code(status)),
        Err(error) => Err(format!("Could not start managed IT services: {error}")),
    }
}

fn report_verification(
    result: Result<i32, String>,
    cleanup: Result<(), String>,
) -> Result<i32, String> {
    let Err(cleanup_error) = cleanup else {
        return result;
    };
    match result {
        Ok(0) => Err(cleanup_error),
        Ok(code) => {
            eprintln!("{cleanup_error}");
            Ok(code)
        }
        Err(error) => Err(format!("{error}\n{cleanup_error}")),
    }
}

fn interruption_flag() -> Result<Arc<AtomicBool>, String> {
    let interrupted = Arc::new(AtomicBool::new(false));
    [libc::SIGINT, libc::SIGTERM]
        .into_iter()
        .try_for_each(|signal| {
            signal_hook::flag::register(signal, Arc::clone(&interrupted)).map(|_| ())
        })
        .map_err(|error| format!("Could not install managed IT interrupt handling: {error}"))
        .map(|()| interrupted)
}

fn reserve(repo: &Path) -> Result<File, String> {
    let state = repo.join(".makevn");
    fs::create_dir_all(&state)
        .map_err(|error| format!("Could not create {}: {error}", state.display()))?;
    let lock = OpenOptions::new()
        .create(true)
        .append(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(state.join("managed-it.lock"))
        .map_err(|error| format!("Could not open the managed IT lock: {error}"))?;
    worktree_ports::lock(&OsString::from(lock.as_raw_fd().to_string()))?;
    Ok(lock)
}

struct Stack<'a> {
    repo: &'a Path,
    compose: &'a Path,
    backend: &'a Path,
}

impl Stack<'_> {
    fn backend_command(&self, command: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut process = Command::new("bash");
        process
            .arg(self.backend)
            .arg(command)
            .arg("--repo")
            .arg(self.repo)
            .arg("--compose-file")
            .arg(self.compose)
            .env("MAKEVN_MANAGED_IT_ACTIVE", "true");
        process
    }

    fn readiness(&self, wait: Option<&str>) -> Result<Output, String> {
        let mut process = self.backend_command("docker-ps-required");
        process.env_remove("MAKEVN_COMPACT_OUTPUT");
        if let Some(wait) = wait {
            process.args(["--wait-seconds", wait]);
        }
        process
            .output()
            .map_err(|error| format!("Could not check managed IT readiness: {error}"))
    }

    fn start(&self, project: &str) -> Result<(io::Result<ExitStatus>, Cleanup), String> {
        let baseline = self.snapshot(project)?;
        let startup = self.backend_command("docker-up").status();
        let after_startup = self.snapshot(project).map_err(|error| {
            format!("Managed startup was attempted and automatic cleanup could not verify ownership: {error}")
        })?;
        Ok((startup, Cleanup::between(&baseline, &after_startup)))
    }

    fn snapshot(&self, project: &str) -> Result<Containers, String> {
        let output = self.docker(&[
            "ps",
            "-aq",
            "--no-trunc",
            "--filter",
            &format!("label=com.docker.compose.project={project}"),
        ])?;
        let ids = String::from_utf8_lossy(&output.stdout);
        let ids: Vec<_> = ids.split_whitespace().collect();
        if ids.is_empty() {
            return Ok(Containers::new());
        }
        self.inspect(&ids, project)
    }

    fn inspect(&self, ids: &[&str], project: &str) -> Result<Containers, String> {
        if ids.iter().any(|id| !container_id(id)) {
            return Err("Docker returned an invalid container identity.".into());
        }
        let mut inspect = vec!["inspect", "--"];
        inspect.extend_from_slice(ids);
        let result = self.docker(&inspect)?;
        checked_records(&result.stdout, ids, project, self.compose)
    }

    fn cleanup(&self, cleanup: &Cleanup) -> Result<(), String> {
        let stopped = self.container_action("stop", &cleanup.stop);
        let removed = self.container_action("rm", &cleanup.remove);
        match (stopped, removed) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
            (Err(stop), Err(remove)) => Err(format!("{stop}\n{remove}")),
        }
    }

    fn container_action(&self, command: &str, ids: &[String]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut args = vec![command, "--"];
        args.extend(ids.iter().map(String::as_str));
        self.docker(&args).map(|_| ())
    }

    fn docker(&self, args: &[&str]) -> Result<Output, String> {
        let mut argv = vec!["docker"];
        argv.extend(args);
        let output = compose_docker::query(self.repo, &argv)
            .ok_or("Could not query Docker for managed IT.")?;
        if !output.status.success() {
            return Err(format!(
                "Managed IT Docker {} failed: {}",
                args[0],
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(output)
    }
}

type Containers = BTreeMap<String, bool>;

fn checked_records(
    stdout: &[u8],
    ids: &[&str],
    project: &str,
    compose: &Path,
) -> Result<Containers, String> {
    let records: Vec<Value> = serde_json::from_slice(stdout)
        .map_err(|error| format!("Invalid container inspection data: {error}"))?;
    let containers = records
        .iter()
        .map(|record| owned_record(record, project, compose))
        .collect::<Result<Containers, _>>()?;
    if containers.len() != ids.len() || ids.iter().any(|id| !containers.contains_key(*id)) {
        return Err("Could not verify every container in the managed Compose project.".into());
    }
    Ok(containers)
}

fn container_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn owned_record(record: &Value, project: &str, compose: &Path) -> Result<(String, bool), String> {
    let labels = &record["Config"]["Labels"];
    let owns = labels["com.docker.compose.project"] == project
        && labels["com.docker.compose.project.working_dir"]
            .as_str()
            .map(Path::new)
            == compose.parent()
        && labels["com.docker.compose.project.config_files"]
            .as_str()
            .is_some_and(|files| files.split(',').any(|file| Path::new(file) == compose))
        && labels["com.docker.compose.service"]
            .as_str()
            .is_some_and(|service| !service.is_empty());
    let id = record["Id"].as_str().filter(|id| container_id(id));
    let running = record["State"]["Running"].as_bool();
    match (owns, id, running) {
        (true, Some(id), Some(running)) => Ok((id.to_owned(), running)),
        _ => Err(
            "Managed IT could not verify the ownership and state of a Compose container.".into(),
        ),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Cleanup {
    stop: Vec<String>,
    remove: Vec<String>,
}

impl Cleanup {
    fn between(before: &Containers, after: &Containers) -> Self {
        let mut cleanup = Self {
            stop: Vec::new(),
            remove: Vec::new(),
        };
        for (id, running) in after {
            if *running && before.get(id) != Some(&true) {
                cleanup.stop.push(id.clone());
            }
            if !before.contains_key(id) {
                cleanup.remove.push(id.clone());
            }
        }
        cleanup
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Readiness {
    Ready,
    Starting,
    StartupNeeded,
    Blocked,
}

fn startup_needed(result: &Output) -> Readiness {
    if result.status.success() {
        return Readiness::Ready;
    }
    readiness_diagnosis(&String::from_utf8_lossy(&result.stdout))
}

fn readiness_diagnosis(output: &str) -> Readiness {
    match output
        .lines()
        .filter_map(|line| line.strip_prefix("Docker diagnosis: "))
        .next_back()
        .and_then(|json| serde_json::from_str::<Value>(json).ok())
    {
        Some(value) if value["code"] == "startup_needed" => Readiness::StartupNeeded,
        Some(value) if value["code"] == "services_starting" => Readiness::Starting,
        _ => Readiness::Blocked,
    }
}

fn relay(output: &Output) -> Result<(), String> {
    io::stdout()
        .write_all(&output.stdout)
        .and_then(|()| io::stderr().write_all(&output.stderr))
        .map_err(|error| format!("Could not print managed IT readiness diagnostics: {error}"))
}

fn require_ready(output: Output) -> Result<(), String> {
    relay(&output)?;
    if output.status.success() {
        Ok(())
    } else {
        Err("Managed IT readiness failed. Resolve the reported Compose diagnosis before running the tests.".into())
    }
}

fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default())
}

#[cfg(test)]
#[path = "managed_it_test.rs"]
mod tests;
