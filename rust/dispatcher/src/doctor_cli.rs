//! The native CLI doctor reporting, mirroring `commands/doctor.sh`.
//!
//! The render consumes the shared snapshot JSON so CLI output matches the
//! legacy `makevn_print_item` ordering byte for byte, including the
//! compact branch, the suggestion chains, and the Java error block.
use crate::{accent_text, dim_text};
use serde_json::Value;
use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::time::Instant;

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    let [command, marker, repo, flags @ ..] = args else {
        return Err("Missing repository for native doctor".into());
    };
    if command != "doctor" || marker != "--repo" {
        return Err("Invalid native doctor invocation".into());
    }
    let setup_mode = crate::doctor_setup_cli::compose_mode(flags);
    let repo = PathBuf::from(repo);
    let compact = compact_output(flags);
    reset_when_requested(flags, &repo, compact)?;
    if let Some(code) = disposition_exit_code(handle_setup_mode(&setup_mode, &repo)?) {
        let _ = io::stdout().flush();
        std::process::exit(code);
    }
    let mut progress = DoctorProgress::new(repo.clone(), compact);
    let result = print_report(&repo, compact, &mut progress);
    progress.complete(i32::from(result.is_err()))?;
    result
}

/// The legacy compact mode: the explicit flag or the agent environment.
fn compact_output(flags: &[OsString]) -> bool {
    flags.iter().any(|arg| arg == "--compact")
        || std::env::var_os("MAKEVN_COMPACT_OUTPUT").is_some_and(|value| value == "1")
}

/// Run the requested `--reset-config` before the report; a no-op otherwise.
fn reset_when_requested(
    flags: &[OsString],
    repo: &std::path::Path,
    compact: bool,
) -> Result<(), String> {
    if !flags.iter().any(|arg| arg == "--reset-config") {
        return Ok(());
    }
    reset_config(repo, compact)
}

/// The native `--reset-config`: legacy `makevn_doctor_reset_config` plus the
/// backup-and-regenerate body of `makevn_reset_repo_config`.
///
/// Guards run in the legacy order and each one prints its guidance before
/// the failure: an interactive terminal without compact or agent output, a
/// supported Maven repository, and an initialized manifest. Only which of
/// `config` / `profile.env` exists is backed up, into
/// `.makevn/config-backup.<pid-suffix>`, preserving permissions; the reset
/// then rewrites the default configuration, regenerates the persisted
/// profile and keeps the filesystem idempotent on the second run.
fn reset_config(repo: &std::path::Path, compact: bool) -> Result<(), String> {
    reset_config_with_gate(
        repo,
        compact,
        crate::doctor_prompts::prompting_allowed(
            compact,
            io::stdin().is_terminal(),
            io::stderr().is_terminal(),
        ),
    )
}

/// The reset flow with an injected interactivity gate for tests; production
/// keeps the legacy `-t 0 && -t 2 && ! compact && ! agent` behaviour.
pub(crate) fn reset_config_with_gate(
    repo: &std::path::Path,
    _compact: bool,
    interactive: bool,
) -> Result<(), String> {
    let base = reset_config_guards(repo, interactive)?;
    let state = repo.join(".makevn");
    let backup = backup_directory(&state)?;
    copy_preserving_mode(&state, &backup)?;
    // The legacy reset renders the backup as the doctor report item
    // makevn_print_item "Configuration backup" — same casing here.
    println!(
        "{} Configuration backup: {}",
        crate::dim_text("│"),
        backup.display()
    );
    apply_reset_config(&state, repo, base.as_deref())
}

/// The legacy reset guards in legacy order; each failure path keeps prior
/// settings untouched.
fn reset_config_guards(
    repo: &std::path::Path,
    interactive: bool,
) -> Result<Option<std::path::PathBuf>, String> {
    if !interactive {
        return Err(String::from(
            "doctor --reset-config requires an interactive terminal/PTY without --compact or --json. Configuration was not changed.",
        ));
    }
    let base = crate::doctor_core::detect_maven_base_path(repo)?;
    if base.is_none() {
        return Err(String::from(
            "No Maven project detected; configuration was not changed.",
        ));
    }
    if !repo.join(".makevn/manifest").is_file() {
        return Err(String::from(
            "Initialize the repository with makevn init before resetting configuration.",
        ));
    }
    Ok(base)
}

/// Replace the state settings with the defaults and regenerate the profile.
fn apply_reset_config(
    state: &std::path::Path,
    repo: &std::path::Path,
    base: Option<&std::path::Path>,
) -> Result<(), String> {
    for file in ["config", "profile.env"] {
        let _ = fs::remove_file(state.join(file));
    }
    fs::write(state.join("config"), crate::doctor_core::DEFAULT_CONFIG)
        .map_err(|error| error.to_string())?;
    crate::doctor_profile::refresh_profile(repo, base)?;
    Ok(())
}

/// A unique backup directory, like the legacy
/// `mktemp -d "${state_dir}/config-backup.XXXXXX"` slot.
fn backup_directory(state: &std::path::Path) -> Result<PathBuf, String> {
    let suffix = urandom_suffix();
    let candidate = state.join(format!("config-backup.{suffix}"));
    if candidate.exists() {
        return Err(format!(
            "backup slot already exists: {}",
            candidate.display()
        ));
    }
    fs::create_dir(&candidate).map_err(|error| error.to_string())?;
    Ok(candidate)
}

/// Six random lowercase alphanumerics, the legacy `mktemp` X-length.
fn urandom_suffix() -> String {
    use std::io::Read;
    let mut bytes = [0u8; 6];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .is_ok();
    if !filled {
        bytes.copy_from_slice(&std::process::id().to_le_bytes());
    }
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    bytes
        .iter()
        .map(|byte| ALPHABET[usize::from(*byte % ALPHABET.len() as u8)] as char)
        .collect()
}

/// Copy the requested state files with their permissions into `backup`.
fn copy_preserving_mode(state: &std::path::Path, backup: &std::path::Path) -> Result<(), String> {
    for file in ["config", "profile.env"] {
        let Ok(metadata) = fs::metadata(state.join(file)) else {
            continue;
        };
        let target = backup.join(file);
        fs::copy(state.join(file), &target).map_err(|error| error.to_string())?;
        set_mode(&target, &metadata);
    }
    Ok(())
}

/// Keep the copied file's mode; unreadable metadata falls back to default.
#[cfg(unix)]
fn set_mode(target: &std::path::Path, metadata: &fs::Metadata) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(
        target,
        fs::Permissions::from_mode(metadata.permissions().mode()),
    );
}

#[cfg(not(unix))]
fn set_mode(_target: &std::path::Path, _metadata: &fs::Metadata) {}

/// The standard doctor reporting: full or compact diagnosis collection,
/// impact refresh, and the snapshot rendering, minus the progress bookkeeping.
fn print_report(
    repo: &std::path::Path,
    compact: bool,
    progress: &mut DoctorProgress,
) -> Result<(), String> {
    let mut diagnosis =
        crate::doctor_core::DoctorDiagnosis::collect_with_progress(repo, !compact, |title| {
            progress.start(title)
        })?;
    // Human full runs answer the pending setup questions before the
    // report; the report then reflects the answers, like the legacy
    // second snapshot collection after setup.
    if crate::doctor_prompts::prompting_allowed(
        compact,
        io::stdin().is_terminal(),
        io::stderr().is_terminal(),
    ) {
        answer_pending(
            &mut diagnosis,
            repo,
            Box::new(crate::doctor_prompts::TerminalPromptIo::new()),
            &mut |title| progress.start(title),
        )?;
    }
    let snapshot = diagnosis.to_snapshot_json();
    let base = snapshot["repository_analysis"]["maven_base_path"]
        .as_str()
        .map(std::path::Path::new)
        .unwrap_or(repo);
    let impact = impact_line(repo, base);
    progress.start("Reporting repository analysis")?;
    print_lines(&io::stdout(), &snapshot, compact, impact, progress)
}

/// Answer the pending setup questions and re-collect the diagnosis when any
/// change landed, mirroring the legacy second snapshot after setup. Gated by
/// the caller; the injected I/O keeps unit tests off real ttys and the
/// injected progress callback keeps reporting with the run's phases.
pub(crate) fn answer_pending(
    diagnosis: &mut crate::doctor_core::DoctorDiagnosis,
    repo: &std::path::Path,
    prompt_io: Box<dyn crate::doctor_prompts::PromptIo>,
    refresh: &mut dyn FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let prompted = crate::doctor_prompts::apply_pending(diagnosis, repo, prompt_io)?;
    if prompted {
        *diagnosis =
            crate::doctor_core::DoctorDiagnosis::collect_with_progress(repo, false, refresh)?;
    }
    Ok(())
}

/// The rendered lines, skipping the already-emitted first phase line.
fn print_lines(
    stdout: &io::Stdout,
    snapshot: &Value,
    compact: bool,
    impact: Option<String>,
    progress: &DoctorProgress,
) -> Result<(), String> {
    let mut stdout = stdout.lock();
    let lines = render(snapshot, compact, impact);
    let first = usize::from(progress.directory.is_some());
    for line in &lines[first..] {
        let line = if progress.directory.is_some() {
            line.strip_prefix("│ ")
                .or_else(|| line.strip_prefix(":: "))
                .unwrap_or(line)
        } else {
            line
        };
        writeln!(stdout, "{line}").map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The flagged setup mode's terminal exit code. Only the not-setup
/// disposition falls through to the standard reporting: an applied mode
/// already printed the refreshed compact diagnosis and stops the flow.
pub(crate) fn disposition_exit_code(disposition: SetupDisposition) -> Option<i32> {
    match disposition {
        SetupDisposition::NotSetup => None,
        SetupDisposition::Consumed => Some(0),
        SetupDisposition::Exit(code) => Some(code),
    }
}

/// Whether a flagged setup mode consumed the invocation, and the exit code
/// it determined: option misuse exits like the legacy makevn_die (Error
/// wording, 1), applied modes report 2 for any failure (doctor.sh maps the
/// setup helper's 3 onto 2), and success ends the invocation after the
/// compact refreshed diagnosis the run already printed.
pub(crate) enum SetupDisposition {
    NotSetup,
    Consumed,
    Exit(i32),
}

pub(crate) fn handle_setup_mode(
    setup_mode: &Result<Option<crate::doctor_setup_cli::ComposeMode>, String>,
    repo: &std::path::Path,
) -> Result<SetupDisposition, String> {
    let disposition = match setup_mode {
        // Option misuse reaches makevn_die in the legacy flow: plain Error
        // wording and exit 1, unlike the setup helper's wording.
        Err(message) => {
            eprintln!("Error: {message}");
            SetupDisposition::Exit(1)
        }
        Ok(None) => SetupDisposition::NotSetup,
        Ok(Some(mode)) => {
            if crate::doctor_setup_cli::run(repo, mode) == 0 {
                compact_report(repo)?;
                SetupDisposition::Consumed
            } else {
                SetupDisposition::Exit(2)
            }
        }
    };
    Ok(disposition)
}

/// The refreshed compact diagnosis after a successful Compose setup change:
/// the compact "makevn doctor" block through the final suggestions.
pub(crate) fn compact_report(repo: &std::path::Path) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    compact_report_into(repo, &mut stdout)
}

/// The compact renderer over any sink so the applied-mode single-block
/// contract stays testable in-process.
fn compact_report_into(repo: &std::path::Path, out: &mut impl io::Write) -> Result<(), String> {
    let snapshot = crate::doctor_core::DoctorDiagnosis::collect(repo)?.to_snapshot_json();
    for line in render(&snapshot, true, None) {
        writeln!(out, "{line}").map_err(|error| error.to_string())?;
    }
    Ok(())
}

struct DoctorProgress {
    repo: PathBuf,
    directory: Option<PathBuf>,
    detail: Option<PathBuf>,
    phase: Option<(usize, String, Instant)>,
    compact: bool,
}

impl DoctorProgress {
    fn new(repo: PathBuf, compact: bool) -> Self {
        Self {
            repo,
            directory: std::env::var_os("MAKEVN_BACKEND_PHASE_DIR").map(PathBuf::from),
            detail: std::env::var_os("MAKEVN_BACKEND_DETAIL_OUT").map(PathBuf::from),
            phase: None,
            compact,
        }
    }

    fn start(&mut self, title: &str) -> Result<(), String> {
        self.complete(0)?;
        let index = self.phase.as_ref().map_or(1, |(index, _, _)| index + 1);
        self.phase = Some((index, title.to_owned(), Instant::now()));
        if let Some(detail) = &self.detail {
            fs::write(detail, format!("{title}\n")).map_err(|error| error.to_string())?;
        } else if !self.compact && io::stderr().is_terminal() {
            eprintln!("… {title}");
        }
        Ok(())
    }

    fn complete(&self, exit_code: i32) -> Result<(), String> {
        if let (Some(directory), Some((index, title, started))) = (&self.directory, &self.phase) {
            let path = directory.join(index.to_string());
            let pending = path.with_extension("pending");
            let repo = self.repo.to_string_lossy().replace('\n', " ");
            fs::write(
                &pending,
                format!(
                    "command=doctor\nrepo={repo}\ncwd={repo}\nlog_path=\nrelative_log_path=\ncommand_display=makevn doctor\ntitle={title}\nduration_seconds={}\nexit_code={exit_code}\n",
                    started.elapsed().as_secs()
                ),
            )
            .and_then(|()| fs::rename(pending, path))
            .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// One legacy `makevn_print_item`: a dim bar, label, and value.
fn item(label: &str, value: &str) -> String {
    format!("{} {label}: {value}", dim_text("\u{2502}"))
}

/// One legacy `makevn_print_header`: dim `::` plus an accent title.
fn header(title: &str) -> String {
    format!("{} {}", dim_text("::"), accent_text(title))
}

/// One legacy `makevn_print_detail_line` (plain stdout line).
fn detail(line: &str) -> String {
    line.to_owned()
}

fn value<'a>(object: &'a Value, key: &str) -> &'a str {
    object[key].as_str().unwrap_or_default()
}

/// The legacy fixed texts and top-level fields behind the full item list:
/// `..` reads the snapshot root; `karate_profiles_constant` is the legacy
/// literal for unconfigured profiles.
fn report_value<'a>(snapshot: &'a Value, key: &str) -> &'a str {
    match key {
        "karate_profiles_constant" => {
            "MAKEVN_KARATE_APP_PROFILES in .makevn/config (or SPRING_PROFILES_ACTIVE override)"
        }
        key if key.starts_with("..") => value(snapshot, &key[2..]),
        _ => value(&snapshot["repository_analysis"], key),
    }
}

/// The legacy `makevn_print_doctor_java_error` text.
fn java_error(snapshot: &Value) -> Option<String> {
    let error = value(&snapshot["repository_analysis"], "code_java_error");
    (!error.is_empty()).then(|| item("Code JDK error", error))
}

/// The legacy mvnd item block and detail lines.
fn mvnd_details(snapshot: &Value) -> Vec<String> {
    let mvnd = &snapshot["mvnd"];
    let status = value(mvnd, "status");
    if snapshot["repository_analysis"]["repository_support_status"].as_str() != Some("supported")
        || status.is_empty()
    {
        return Vec::new();
    }
    let mut lines = vec![
        item("MAKEVN_USE_MVND", value(mvnd, "preference")),
        item("Maven Daemon for MCP format and named tests", status),
    ];
    if status == "missing" {
        lines.push(detail(&format!(
            "Warning: mvnd is unavailable on PATH. Using project Maven. {}",
            value(mvnd, "warning")
        )));
    } else if status == "confirmation" {
        lines.push(detail(&format!(
            "Using project Maven pending confirmation of mvnd for {}.",
            value(&snapshot["repository_analysis"], "resolved_code_maven")
        )));
    }
    lines
}

/// The legacy summary detail lines (the doctor_summary.py port).
fn summary_lines(snapshot: &Value) -> Vec<String> {
    let processes = &snapshot["test_processes"];
    let mut lines = match value(processes, "status") {
        "clear" => vec![String::from("Test JVMs: no competing test JVMs detected")],
        "unavailable" => vec![String::from("Test JVMs: inspection unavailable")],
        _ => test_jvm_warnings(processes),
    };
    lines.extend(bind_mount_lines(snapshot));
    lines.extend(published_port_lines(snapshot));
    lines
}

fn test_jvm_warnings(processes: &Value) -> Vec<String> {
    let mut lines: Vec<_> = processes["processes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|process| {
            format!(
                "Test JVM warning: PID {} in {}; possible shared-service conflict",
                value(process, "pid"),
                value(process, "checkout"),
            )
        })
        .collect();
    let unknown = processes["unattributed_test_jvms"]
        .as_u64()
        .unwrap_or_default();
    if unknown > 0 {
        lines.push(format!(
            "Test JVMs: {unknown} could not be attributed to a repository"
        ));
    }
    lines
}

fn bind_mount_lines(snapshot: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let mounts = &snapshot["docker_bind_mounts"];
    let checks = mounts["checks"].as_array().cloned().unwrap_or_default();
    if mounts["status"].as_str() == Some("unavailable") {
        lines.push(String::from("Bind mounts: verification unavailable"));
    } else if checks.is_empty() {
        lines.push(String::from("Bind mounts: none detected"));
    } else {
        let pending = checks
            .iter()
            .filter(|check| check["status"].as_str() != Some("visible"))
            .count();
        lines.push(format!(
            "Bind mounts: {} detected, {pending} pending visibility verification",
            checks.len()
        ));
    }
    for check in checks.iter().filter(|check| {
        matches!(
            check["status"].as_str(),
            Some("warning") | Some("error") | Some("empty_source")
        )
    }) {
        lines.push(format!(
            "Bind mount {}: {} {} -> {}: {}",
            value(check, "status"),
            value(check, "service"),
            value(check, "source"),
            value(check, "target"),
            check["reason"].as_str().unwrap_or("inspection required"),
        ));
    }
    lines
}

fn published_port_lines(snapshot: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for (stack, field) in [
        ("Boot", "docker_bind_mounts"),
        ("Karate", "docker_e2e_compose"),
    ] {
        let ports = snapshot[field]["compose"]["publishedPorts"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if ports.is_empty() {
            continue;
        }
        let bindings: Vec<String> = ports
            .iter()
            .map(|entry| {
                let host = match entry["host"].as_str() {
                    Some(host) if !host.is_empty() => host.to_owned(),
                    _ => String::from("*"),
                };
                let host = if host.contains(':') {
                    format!("[{host}]")
                } else {
                    host
                };
                let port = entry["port"]
                    .as_u64()
                    .map(|number| number.to_string())
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| value(entry, "port").to_owned());
                format!(
                    "{} {host}:{}/{}",
                    value(entry, "service"),
                    port,
                    value(entry, "protocol"),
                )
            })
            .collect();
        lines.push(format!(
            "{stack} Compose published ports: {}",
            bindings.join(", ")
        ));
    }
    lines
}

/// The legacy suggested-next-step block with pending-setup additions.
fn suggestions(snapshot: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let analysis = &snapshot["repository_analysis"];
    if snapshot["interactive_setup"]["questions"]
        .as_array()
        .is_some_and(|questions| !questions.is_empty())
        && analysis["repository_support_status"].as_str() == Some("supported")
    {
        lines.push(item(
            "Analysis status",
            "completed (diagnosis only; setup is not complete)",
        ));
        lines.push(item("Setup status", "pending"));
        let blockers = value(&snapshot["interactive_setup"], "interactionBlockers");
        lines.push(item(
            "Interaction blockers",
            if blockers.is_empty() {
                "answers_unresolved"
            } else {
                blockers
            },
        ));
        lines.push(item(
            "interactive setup required",
            "Answer the pending questions through MCP doctor_configure, or run interactive CLI makevn doctor. Ask the user and wait for their answers before Docker/tests.",
        ));
    }
    append_next_steps(snapshot, &mut lines);
    lines
}

fn append_next_steps(snapshot: &Value, lines: &mut Vec<String>) {
    let steps = &snapshot["suggested_next_step"];
    let rows = ["next", "note", "optional"].map(|key| (key, value(steps, key)));
    if rows.iter().all(|(_, value)| value.is_empty()) {
        return;
    }
    lines.push(String::new());
    lines.push(header("Suggested next step"));
    lines.extend(
        rows.into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(key, value)| item(key, value)),
    );
}

/// The legacy `makevn_print_doctor_init_recommendation` line.
fn init_recommendation(snapshot: &Value) -> Option<String> {
    std::env::var_os("MAKEVN_AGENT_OUTPUT").map(|_| init_recommendation_item(snapshot))
}

fn init_recommendation_item(snapshot: &Value) -> String {
    let next = value(&snapshot["suggested_next_step"], "next");
    let status = value(&snapshot["repository_analysis"], "current_makevn_status");
    let recommendation = match next {
        "makevn init" => "makevn_init (force: false)",
        "makevn init --force" => "makevn_init (force: true)",
        _ if status == "initialized" => "none (already up to date)",
        _ => "unavailable (see repository support status)",
    };
    item("Init recommendation", recommendation)
}

/// The legacy `makevn_print_doctor_java_details` block.
fn java_details(snapshot: &Value) -> Vec<String> {
    let analysis = &snapshot["repository_analysis"];
    let mut lines = Vec::new();
    let recommendation = value(analysis, "code_java_home_recommendation");
    if !recommendation.is_empty() {
        lines.push(item("Code JDK recommendation", recommendation));
    }
    let code_line = value(analysis, "resolved_code_java_version");
    if !code_line.is_empty() {
        lines.push(detail(&format!("  {code_line}")));
    }
    lines.push(item(
        "Resolved karate JAVA_HOME",
        value(analysis, "resolved_karate_java_home"),
    ));
    let karate_line = value(analysis, "resolved_karate_java_version");
    if !karate_line.is_empty() {
        lines.push(detail(&format!("  {karate_line}")));
    }
    lines
}

/// The legacy compact item order.
fn compact_lines(snapshot: &Value) -> Vec<String> {
    let analysis = &snapshot["repository_analysis"];
    let mut lines = vec![
        item(
            "Current makevn status",
            value(analysis, "current_makevn_status"),
        ),
        item(
            "Repository support status",
            value(analysis, "repository_support_status"),
        ),
        item(
            "Checkstyle support",
            value(analysis, "checkstyle_available"),
        ),
        item(
            "Code Maven version",
            value(analysis, "code_maven_diagnostic"),
        ),
    ];
    lines.extend(suggestions(snapshot));
    lines.extend(java_error(snapshot));
    lines
}

/// The paired full item order, mirroring `print_doctor` exactly.
fn full_lines(snapshot: &Value) -> Vec<String> {
    let analysis = &snapshot["repository_analysis"];
    let statics: [(&str, &str); 10] = [
        ("Repo root", "repo_root"),
        ("Java Maven repo", "java_maven_repo"),
        ("Maven base path", "maven_base_path"),
        ("Existing .makevn/", "existing_makevn"),
        ("Current makevn status", "current_makevn_status"),
        ("Application runnable", "application_runnable"),
        ("Build profile", "build_profile"),
        ("Checkstyle support", "checkstyle_available"),
        ("Code .tool-versions", "code_tool_versions"),
        ("Code Java version", "code_java_version"),
    ];
    let maven: [(&str, &str); 5] = [
        ("Code Maven version", "code_maven_diagnostic"),
        ("Compatible code JAVA_HOMEs", "compatible_code_java_homes"),
        ("Compile profile", "compile_profile"),
        ("Configure Karate profiles", "karate_profiles_constant"),
        ("crap4java analyzer", "crap4java_analyzer"),
    ];
    let detected: [(&str, &str); 9] = [
        ("Detected app health URL", "detected_app_health_url"),
        (
            "Detected coverage activation",
            "detected_coverage_activation",
        ),
        ("Detected coverage threshold", "detected_coverage_threshold"),
        (
            "Detected coverage-changes threshold",
            "detected_coverage_changes_threshold",
        ),
        ("Detected Maven cache", "detected_maven_cache"),
        ("Detected Maven CLI flags", "detected_maven_cli_flags"),
        ("Detected Maven prop flags", "detected_maven_prop_flags"),
        ("Detected workflow files", "detected_workflow_files"),
        ("Docker compose file", "docker_compose_file"),
    ];
    let compose: [(&str, &str); 9] = [
        ("Compose project scope", "..compose_project_scope"),
        ("Docker e2e compose file", "docker_e2e_compose_file"),
        ("JaCoCo report dir", "jacoco_report_dir"),
        ("JaCoCo report layout", "jacoco_report_layout"),
        ("JaCoCo XML reports", "jacoco_xml_reports"),
        ("Karate .tool-versions", "karate_tool_versions"),
        ("Karate application profiles", "karate_app_profiles"),
        ("Karate Maven version", "karate_maven_diagnostic"),
        (
            "Karate profiles candidates",
            "karate_app_profiles_candidates",
        ),
    ];
    let tail_items: [(&str, &str); 12] = [
        ("Karate profiles source", "karate_app_profiles_source"),
        ("LOCAL_CONTAINERS default", "local_containers_default"),
        ("Mutation testing (PIT)", "mutation_available"),
        ("Persisted profile", "persisted_profile"),
        ("Repository support status", "repository_support_status"),
        ("Resolved code JAVA_HOME", "resolved_code_java_home"),
        ("Resolved code Maven", "resolved_code_maven"),
        ("Resolved Karate Maven", "resolved_karate_maven"),
        ("Run command configured", "run_command_configured"),
        ("Test profile", "test_profile"),
        ("Verify profile", "verify_profile"),
        ("", ""),
    ];
    let mut lines = vec![header("Repository analysis")];
    for group in [
        &statics[..],
        &maven[..],
        &detected[..],
        &compose[..],
        &tail_items[..],
    ] {
        for (label, key) in group.iter() {
            if label.is_empty() {
                continue;
            }
            lines.push(item(label, &report_value(snapshot, key)));
        }
    }
    if let Some(runtime) = snapshot.get("runtime") {
        let containers = &runtime["localContainers"];
        let value = match containers["value"].as_str() {
            Some("") => "empty",
            Some(value) => value,
            None if containers["status"] == "invalid" => "invalid",
            None => "unset",
        };
        let source = containers["source"].as_str().unwrap_or("unavailable");
        let conflict = if containers["conflict"] == true {
            ", conflicting inputs"
        } else {
            ""
        };
        lines.push(item(
            "Effective LOCAL_CONTAINERS",
            &format!("{value} ({source}{conflict})"),
        ));
        let readiness = &runtime["readiness"];
        if let Some(status) = readiness["status"].as_str() {
            let description = match status {
                "check_required" => "run makevn docker-ps-required --compose boot in this worktree",
                "disabled" => "Compose disabled",
                "unselected" => "no boot Compose file selected",
                _ => readiness["diagnostic"].as_str().unwrap_or(status),
            };
            lines.push(item("Docker readiness", description));
        }
    }
    lines.extend(java_details(snapshot));
    if analysis["mutation_available"].as_str() == Some("yes") {
        let goal = value(analysis, "mutation_goal");
        if !goal.is_empty() {
            lines.push(detail(&format!("  goal: {goal}")));
        }
    }
    lines.extend(suggestions(snapshot));
    lines.extend(java_error(snapshot));
    lines
}

/// The `Doctor build` line when this run reanalyzed the repository.
fn doctor_build_line(snapshot: &Value) -> Option<String> {
    let build = &snapshot["doctor_build"];
    if build["status"].as_str() == Some("current") {
        return None;
    }
    Some(item(
        "Doctor build",
        &format!(
            "{}: {} -> {}; repository reanalyzed",
            value(build, "status"),
            value(build, "previous_version"),
            value(build, "current_version"),
        ),
    ))
}

pub(crate) fn impact_line(repo_root: &std::path::Path, base: &std::path::Path) -> Option<String> {
    if std::env::var_os("MAKEVN_MCP_INSPECTION").is_some() {
        return Some(item(
            "Impact analysis",
            "inspection only; scope is derived from the current reactor without persisting state",
        ));
    }
    if !repo_root.join(".makevn").is_dir() {
        return Some(item(
            "Impact analysis",
            "state generation deferred until init; focused planning derives scope from the current reactor",
        ));
    }
    crate::doctor_impact::generate_state(repo_root, base)
        .ok()
        .map(|summary| item("Impact analysis", &summary))
}

/// The full `makevn doctor` stdout: header through the final suggestions.
///
/// `impact` is the legacy `makevn_refresh_impact` line: `None` when the
/// state regenerated silently.
pub(crate) fn render(snapshot: &Value, compact: bool, impact: Option<String>) -> Vec<String> {
    let mut lines = vec![header("makevn doctor")];
    lines.extend(impact);
    lines.extend(doctor_build_line(snapshot));
    lines.extend(summary_lines(snapshot));
    lines.push(item(
        "Compose environment file",
        snapshot["compose_env_file"]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap_or("Compose default discovery"),
    ));
    if let Some(recommendation) = init_recommendation(snapshot) {
        lines.push(recommendation);
    }
    lines.extend(mvnd_details(snapshot));
    if compact {
        lines.extend(compact_lines(snapshot));
    } else {
        lines.extend(full_lines(snapshot));
    }
    lines
}

#[cfg(test)]
#[path = "doctor_cli_test.rs"]
mod tests;
