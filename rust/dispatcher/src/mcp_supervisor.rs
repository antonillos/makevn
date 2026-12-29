use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mcp_execution::{now_ms, save_record, ExecutionRecord};
use crate::mcp_server::{handle_tool_call, ToolCallResult};

#[derive(Deserialize, Serialize)]
struct SupervisorConfig {
    root: PathBuf,
    record: ExecutionRecord,
    params: Value,
    backend: PathBuf,
    lock_fds: Vec<i32>,
    daemon_groups: HashMap<String, i32>,
}

static WORKER: OnceLock<Arc<ExecutionWorker>> = OnceLock::new();

struct ExecutionWorker {
    root: PathBuf,
    record: Mutex<ExecutionRecord>,
    cancelled: AtomicBool,
    cancellation_started: OnceLock<Instant>,
    command_index: AtomicUsize,
    daemon_groups: Mutex<HashMap<String, DaemonLease>>,
}

struct DaemonLease {
    group: Option<i32>,
    replacement: Option<DaemonGroup>,
}

pub struct DaemonGroup {
    owner: Child,
    stdin: Option<ChildStdin>,
}

impl DaemonGroup {
    pub fn for_worktree(
        groups: &mut HashMap<String, Self>,
        repo: &str,
        executable: &Path,
    ) -> Result<i32, String> {
        if let Some(group) = groups.get_mut(repo) {
            let id = group.owner.id() as i32;
            if group
                .owner
                .try_wait()
                .map_err(|error| error.to_string())?
                .is_none()
            {
                return Ok(id);
            }
            if group_alive(id) {
                return Err(
                    "The previous Maven Daemon group is still active for this worktree".into(),
                );
            }
        }
        let group = Self::start(executable)?;
        let id = group.owner.id() as i32;
        groups.insert(repo.into(), group);
        Ok(id)
    }

    fn start(executable: &Path) -> Result<Self, String> {
        let mut owner = Command::new(executable)
            .arg("--makevn-mvnd-owner")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|error| format!("Cannot start Maven Daemon process group: {error}"))?;
        let stdin = owner.stdin.take();
        Ok(Self { owner, stdin })
    }
}

impl Drop for DaemonGroup {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.owner.wait();
    }
}

pub fn run_daemon_owner() {
    // The owner only signals its own dedicated group when its parent pipe closes.
    let group = unsafe { libc::getpgrp() };
    if group != std::process::id() as i32 {
        return;
    }
    let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
    signal_group(group, libc::SIGKILL);
}

fn inherit_supervisor_fds(lock_fds: &[i32], configuration_fd: i32) -> io::Result<()> {
    for fd in lock_fds.iter().copied().chain([configuration_fd]) {
        if unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn supervisor_command(
    adapter: Option<&std::path::Path>,
    executable: &std::path::Path,
    record: &ExecutionRecord,
    params: &Value,
) -> Command {
    match adapter {
        Some(adapter) => {
            let mut command = Command::new(adapter);
            command
                .arg(params["name"].as_str().unwrap_or_default())
                .arg(&record.repo)
                .arg("--")
                .arg(executable);
            command
        }
        None => Command::new(executable),
    }
}

fn supervisor_stderr(
    adapter: Option<&std::path::Path>,
    root: &std::path::Path,
    execution_id: &str,
) -> Result<Stdio, String> {
    if adapter.is_some() {
        Ok(Stdio::null())
    } else {
        Ok(capture_file(&root.join(execution_id).join("supervisor.log"))?.into())
    }
}

fn write_supervisor_config(
    root: &std::path::Path,
    record: &ExecutionRecord,
    config: &SupervisorConfig,
) -> Result<File, String> {
    let path = root.join(&record.execution_id).join("supervisor-config");
    let mut configuration = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|error| error.to_string())?;
    fs::remove_file(path).map_err(|error| error.to_string())?;
    serde_json::to_writer(&mut configuration, config).map_err(|error| error.to_string())?;
    configuration.rewind().map_err(|error| error.to_string())?;
    Ok(configuration)
}

fn prepare_supervisor_command(
    adapter: Option<&std::path::Path>,
    executable: &std::path::Path,
    record: &ExecutionRecord,
    config: &SupervisorConfig,
    root: &std::path::Path,
    configuration_fd: i32,
) -> Result<Command, String> {
    let mut command = supervisor_command(adapter, executable, record, &config.params);
    let stderr = supervisor_stderr(adapter, root, &record.execution_id)?;
    command
        .arg("--makevn-mcp-supervisor")
        .arg(configuration_fd.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .process_group(0);
    Ok(command)
}

fn take_supervisor_ownership(child: &mut Child) -> Result<ChildStdin, String> {
    child
        .stdin
        .take()
        .ok_or("missing supervisor ownership pipe".into())
}

pub fn spawn(
    executable: &std::path::Path,
    backend: &std::path::Path,
    root: PathBuf,
    record: ExecutionRecord,
    params: Value,
    locks: Vec<File>,
    daemon_groups: HashMap<String, i32>,
    adapter: Option<&std::path::Path>,
) -> Result<(Child, ChildStdin), String> {
    let lock_fds: Vec<_> = locks.iter().map(AsRawFd::as_raw_fd).collect();
    let config = SupervisorConfig {
        root: root.clone(),
        record: record.clone(),
        params,
        backend: backend.into(),
        lock_fds: lock_fds.clone(),
        daemon_groups,
    };
    let configuration = write_supervisor_config(&root, &record, &config)?;
    let configuration_fd = configuration.as_raw_fd();
    let mut command = prepare_supervisor_command(
        adapter,
        executable,
        &record,
        &config,
        &root,
        configuration_fd,
    )?;
    unsafe {
        command.pre_exec(move || inherit_supervisor_fds(&lock_fds, configuration_fd));
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let ownership = take_supervisor_ownership(&mut child)?;
    // The supervisor inherited the same locked open file descriptions.
    drop(locks);
    Ok((child, ownership))
}

fn execution_worker(config: &SupervisorConfig) -> Arc<ExecutionWorker> {
    Arc::new(ExecutionWorker {
        root: config.root.clone(),
        record: Mutex::new(config.record.clone()),
        cancelled: AtomicBool::new(false),
        cancellation_started: OnceLock::new(),
        command_index: AtomicUsize::new(0),
        daemon_groups: Mutex::new(
            config
                .daemon_groups
                .iter()
                .map(|(repo, group)| {
                    (
                        repo.clone(),
                        DaemonLease {
                            group: Some(*group),
                            replacement: None,
                        },
                    )
                })
                .collect(),
        ),
    })
}

fn read_supervisor_setup() -> Result<(SupervisorConfig, Vec<File>), String> {
    let fd = std::env::args()
        .nth(2)
        .and_then(|value| value.parse::<i32>().ok())
        .filter(|fd| *fd >= 3)
        .ok_or("missing supervisor configuration descriptor")?;
    let config: SupervisorConfig = serde_json::from_reader(unsafe { File::from_raw_fd(fd) })
        .map_err(|error| error.to_string())?;
    let locks: Vec<File> = config
        .lock_fds
        .iter()
        .map(|fd| unsafe { File::from_raw_fd(*fd) })
        .collect();
    mark_close_on_exec(&locks)?;
    Ok((config, locks))
}

fn announce_supervisor_ready() -> Result<(), String> {
    io::stdout()
        .write_all(b"R")
        .map_err(|error| error.to_string())?;
    io::stdout().flush().map_err(|error| error.to_string())
}

fn execute_admitted(
    mut input: io::BufReader<io::Stdin>,
    worker: Arc<ExecutionWorker>,
    config: &SupervisorConfig,
) -> ToolCallResult {
    if !admit(&mut input, &worker).unwrap_or(false) {
        return ToolCallResult::failure("Execution cancelled before starting".into());
    }
    watch_owner(input, worker.clone());
    handle_tool_call(&config.backend, &config.params).unwrap_or_else(ToolCallResult::failure)
}

pub fn run() -> Result<i32, String> {
    let (config, locks) = read_supervisor_setup()?;
    let worker = execution_worker(&config);
    WORKER
        .set(worker.clone())
        .map_err(|_| "supervisor already initialized")?;
    announce_supervisor_ready()?;
    let input = io::BufReader::new(io::stdin());
    let result = execute_admitted(input, worker.clone(), &config);
    finish(&worker, result, locks)
}

fn admit(input: &mut impl Read, worker: &ExecutionWorker) -> Result<bool, String> {
    let mut byte = [0];
    if input.read_exact(&mut byte).is_err() || byte[0] != b'S' {
        worker.cancel();
        return Ok(false);
    }
    worker.update(|record| record.state = "running".into())?;
    Ok(true)
}

fn mark_close_on_exec(locks: &[File]) -> Result<(), String> {
    for lock in locks {
        if unsafe { libc::fcntl(lock.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
            return Err(io::Error::last_os_error().to_string());
        }
    }
    Ok(())
}

fn watch_owner(mut input: impl Read + Send + 'static, worker: Arc<ExecutionWorker>) {
    thread::spawn(move || {
        let mut byte = [0];
        let _ = input.read(&mut byte);
        worker.cancel();
        thread::sleep(Duration::from_secs(7));
        if !worker.record.lock().unwrap().terminal() {
            eprintln!("Owned process cleanup exceeded seven seconds; retaining execution locks until termination is confirmed");
        }
    });
}

fn finish(
    worker: &ExecutionWorker,
    mut result: ToolCallResult,
    locks: Vec<File>,
) -> Result<i32, String> {
    let mut record = worker.record.lock().unwrap();
    let cancelled = worker.cancelled.load(Ordering::SeqCst);
    worker.finish_daemons(cancelled);
    if cancelled {
        result.exit_code = 130;
        result.next_suggestion = Some(
            "Execution cancelled; inspect its logs before starting another verification.".into(),
        );
        record.state = "cancelled".into();
    } else {
        record.state = if result.exit_code == 0 {
            "succeeded"
        } else {
            "failed"
        }
        .into();
    }
    record.exit_code = Some(result.exit_code);
    record.duration_ms = now_ms().saturating_sub(record.started_at_ms);
    record.current_phase = None;
    result.duration_ms = u128::from(record.duration_ms);
    save_record(&worker.root, &record)?;
    drop(locks);
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &result).map_err(|error| error.to_string())?;
    stdout.flush().map_err(|error| error.to_string())?;
    Ok(0)
}

impl ExecutionWorker {
    fn finish_daemons(&self, cancelled: bool) {
        for lease in self.daemon_groups.lock().unwrap().values_mut() {
            if cancelled || lease.replacement.is_some() {
                if let Some(group) = lease.group.take() {
                    clean_group(self, group);
                }
            }
        }
    }

    fn daemon_group(&self, repo: &str) -> Result<i32, String> {
        let mut groups = self.daemon_groups.lock().unwrap();
        let lease = groups
            .get_mut(repo)
            .ok_or("Maven Daemon worktree was not reserved")?;
        if let Some(group) = lease.group {
            return Ok(group);
        }
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let owner = DaemonGroup::start(&executable)?;
        let group = owner.owner.id() as i32;
        lease.group = Some(group);
        lease.replacement = Some(owner);
        Ok(group)
    }

    fn retire_daemon(&self, repo: &str, group: i32) {
        clean_group(self, group);
        if let Some(lease) = self.daemon_groups.lock().unwrap().get_mut(repo) {
            lease.group = None;
            lease.replacement = None;
        }
    }

    fn update(&self, change: impl FnOnce(&mut ExecutionRecord)) -> Result<(), String> {
        let mut record = self.record.lock().unwrap();
        change(&mut record);
        save_record(&self.root, &record)
    }

    fn cancel(&self) {
        let mut record = self.record.lock().unwrap();
        if record.terminal() {
            return;
        }
        self.cancellation_started.get_or_init(Instant::now);
        self.cancelled.store(true, Ordering::SeqCst);
        record.state = "cancelling".into();
        let _ = save_record(&self.root, &record);
    }

    fn paths(&self) -> Result<(PathBuf, PathBuf, PathBuf), String> {
        let index = self.command_index.fetch_add(1, Ordering::SeqCst);
        let id = self.record.lock().unwrap().execution_id.clone();
        let directory = self.root.join(id);
        let stdout = directory.join(format!("{index}.stdout.log"));
        let stderr = directory.join(format!("{index}.stderr.log"));
        let phase = directory.join(format!("{index}.phase"));
        self.update(|record| {
            record.log_paths.extend([
                stdout.to_string_lossy().into_owned(),
                stderr.to_string_lossy().into_owned(),
            ]);
        })?;
        Ok((stdout, stderr, phase))
    }

    fn refresh(&self, output: &str, phase: &std::path::Path) {
        let (_, paths) = crate::mcp_server::extract_log_headers(output);
        let phase = fs::read_to_string(phase)
            .ok()
            .and_then(|phase| phase.lines().next().map(str::to_owned));
        let mut record = self.record.lock().unwrap();
        let previous_phase = record.current_phase.clone();
        let previous_paths = record.log_paths.len();
        record.current_phase = phase;
        for path in paths {
            if !record.log_paths.contains(&path) {
                record.log_paths.push(path);
            }
        }
        if record.current_phase != previous_phase || record.log_paths.len() != previous_paths {
            let _ = save_record(&self.root, &record);
        }
    }
}

pub fn cancelled() -> bool {
    WORKER
        .get()
        .is_some_and(|worker| worker.cancelled.load(Ordering::SeqCst))
}

pub fn command_output(
    command: &mut Command,
    detached: bool,
    mvnd_repo: Option<&str>,
) -> Result<Output, String> {
    if let Ok(exe) = std::env::current_exe() {
        command.env("MAKEVN_RUST_RUNTIME", exe);
        command.env("MAKEVN_NATIVE_MAVEN_PLANS", "1");
    }
    let Some(worker) = WORKER.get() else {
        return command.output().map_err(|error| error.to_string());
    };
    if cancelled() {
        return Err("Execution cancelled before starting the next step".into());
    }
    let (stdout, stderr, phase) = worker.paths()?;
    let (worktree, daemon_group) = command_daemon(worker, mvnd_repo)?;
    let mut child = spawn_captured(worker, command, &stdout, &stderr, &phase, daemon_group)?;
    let group = daemon_group.unwrap_or_else(|| child.id() as i32);
    let mut tail = OutputTail::default();
    let status = wait_command(worker, &mut child, group, &stdout, &phase, &mut tail);
    finish_command_group(worker, worktree.as_deref(), group, detached, &status);
    worker.refresh(&tail.read(&stdout), &phase);
    captured_output(status?, &stdout, &stderr)
}

fn command_daemon(
    worker: &ExecutionWorker,
    repo: Option<&str>,
) -> Result<(Option<String>, Option<i32>), String> {
    let Some(repo) = repo else {
        return Ok((None, None));
    };
    let worktree = crate::mcp_execution::canonical_repo(repo)?;
    let group = worker.daemon_group(&worktree)?;
    Ok((Some(worktree), Some(group)))
}

fn finish_command_group(
    worker: &ExecutionWorker,
    worktree: Option<&str>,
    group: i32,
    detached: bool,
    status: &Result<std::process::ExitStatus, String>,
) {
    match worktree {
        Some(repo) if !matches!(status, Ok(exit) if exit.success()) || cancelled() => {
            worker.retire_daemon(repo, group);
        }
        None if !detached => clean_group(worker, group),
        _ => {}
    }
}

fn spawn_captured(
    worker: &ExecutionWorker,
    command: &mut Command,
    stdout: &std::path::Path,
    stderr: &std::path::Path,
    phase: &std::path::Path,
    daemon_group: Option<i32>,
) -> Result<Child, String> {
    command.env_remove("MAKEVN_MCP_MVND_SESSION");
    if daemon_group.is_some() {
        command.env(
            "MAKEVN_MCP_MVND_SESSION",
            &worker.record.lock().unwrap().session_id,
        );
    }
    command
        .stdin(Stdio::null())
        .stdout(capture_file(stdout)?)
        .stderr(capture_file(stderr)?)
        .env("MAKEVN_MCP_PHASE_OUT", phase)
        .env("MAKEVN_MCP_MAVEN_LOG", phase.with_extension("maven.log"))
        .process_group(daemon_group.unwrap_or(0));
    command.spawn().map_err(|error| error.to_string())
}

fn captured_output(
    status: std::process::ExitStatus,
    stdout: &std::path::Path,
    stderr: &std::path::Path,
) -> Result<Output, String> {
    Ok(Output {
        status,
        stdout: fs::read(stdout).map_err(|error| error.to_string())?,
        stderr: fs::read(stderr).map_err(|error| error.to_string())?,
    })
}

#[derive(Default)]
struct OutputTail {
    offset: u64,
    pending: String,
}

impl OutputTail {
    fn read(&mut self, path: &std::path::Path) -> String {
        let Ok(mut file) = File::open(path) else {
            return String::new();
        };
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return String::new();
        }
        let mut added = String::new();
        if file.read_to_string(&mut added).is_err() {
            return String::new();
        }
        self.offset += added.len() as u64;
        self.pending.push_str(&added);
        let Some(end) = self.pending.rfind('\n') else {
            return String::new();
        };
        let remainder = self.pending.split_off(end + 1);
        std::mem::replace(&mut self.pending, remainder)
    }
}

fn capture_file(path: &std::path::Path) -> Result<File, String> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| error.to_string())
}

fn wait_command(
    worker: &ExecutionWorker,
    child: &mut Child,
    group: i32,
    stdout: &std::path::Path,
    phase: &std::path::Path,
    tail: &mut OutputTail,
) -> Result<std::process::ExitStatus, String> {
    let mut termination_sent = false;
    let mut refreshed = Instant::now() - Duration::from_secs(1);
    loop {
        if cancelled() {
            signal_cancellation(worker, group, &mut termination_sent);
        }
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(status);
        }
        if refreshed.elapsed() >= Duration::from_secs(1) {
            worker.refresh(&tail.read(stdout), phase);
            refreshed = Instant::now();
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn signal_cancellation(worker: &ExecutionWorker, group: i32, sent: &mut bool) {
    if !*sent {
        signal_group(group, libc::SIGTERM);
        *sent = true;
    }
    if worker
        .cancellation_started
        .get()
        .is_some_and(|start| start.elapsed() >= Duration::from_secs(5))
    {
        signal_group(group, libc::SIGKILL);
    }
}

fn signal_group(group: i32, signal: i32) {
    // Groups are created by this supervisor; no process-name or checkout matching.
    unsafe {
        libc::kill(-group, signal);
    }
}

fn clean_group(worker: &ExecutionWorker, group: i32) {
    if !group_alive(group) {
        return;
    }
    let start = worker
        .cancellation_started
        .get()
        .copied()
        .unwrap_or_else(Instant::now);
    signal_group(group, libc::SIGTERM);
    while group_alive(group) {
        if start.elapsed() >= Duration::from_secs(5) {
            signal_group(group, libc::SIGKILL);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn group_alive(group: i32) -> bool {
    if unsafe { libc::kill(-group, 0) } != 0 {
        return false;
    }
    // Reparented zombies cannot run; do not retain locks waiting for init to reap them.
    let Ok(output) = Command::new("ps").args(["-axo", "pgid=,stat="]).output() else {
        return true;
    };
    if !output.status.success() {
        return true;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| live_group_member(line, group))
}

fn live_group_member(line: &str, group: i32) -> bool {
    let mut fields = line.split_whitespace();
    fields.next().and_then(|field| field.parse::<i32>().ok()) == Some(group)
        && fields.next().is_some_and(|state| !state.starts_with('Z'))
}

#[cfg(test)]
#[path = "mcp_supervisor_test.rs"]
mod tests;
