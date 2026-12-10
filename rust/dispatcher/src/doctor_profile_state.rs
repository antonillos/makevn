//! Compatibility writer for the profile shared with the legacy runtime.

use super::{
    detect_code_tool_versions, detect_java_version_from_pom, detect_karate_tool_versions,
    jacoco_pom_profile, maven_cache_source, walk_poms, workflow_thresholds, CommandProfile,
    WorkflowDetections,
};
use crate::doctor_config::{quote_value, staged_file, write_staged};
use crate::doctor_core::detected_profile_application;
use crate::doctor_detection::{find_compose_files, ComposeKind};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub(crate) fn refresh_profile(repo: &Path, base: Option<&Path>) -> Result<(), String> {
    let path = repo.join(".makevn/profile.env");
    write_profile(&path, &render(repo, base)?)
        .map_err(|error| format!("Failed to refresh {}: {error}", path.display()))
}

fn write_profile(path: &Path, content: &str) -> Result<(), String> {
    let state_dir = path.parent().expect("profile has a state directory");
    if state_dir.is_symlink() {
        return Err("Refusing to write through a linked state directory".to_owned());
    }
    let mode = profile_mode(path)?;
    let mut staged = staged_file(path).map_err(|error| error.message())?;
    write_staged(&mut staged, content.as_bytes(), mode)?;
    fs::rename(staged.path(), path).map_err(|error| error.to_string())
}

fn profile_mode(path: &Path) -> Result<u32, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(metadata.permissions().mode() & 0o777),
        Ok(_) => Err("Refusing to replace a non-regular profile".to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0o600),
        Err(error) => Err(error.to_string()),
    }
}

fn render(repo: &Path, base: Option<&Path>) -> Result<String, String> {
    let workflows = WorkflowDetections::collect(repo);
    let thresholds = workflow_thresholds(repo);
    let cache = base.map_or("unresolved", maven_cache_source);
    let [app, profiles, source, status, candidates, health] =
        detected_profile_application(repo, base);
    let (coverage_cli, coverage_source) = coverage_profile(base, &workflows);
    let mut output = String::from(
        "# makevn detected repository profile\n# Refresh with `makevn doctor` or `makevn init --force`.\n",
    );
    for (name, value) in [
        ("GENERATED_AT", timestamp()?),
        ("MAVEN_BASE_PATH", path_value(base.map(Path::to_path_buf))),
        (
            "CODE_TOOL_VERSIONS",
            path_value(detect_code_tool_versions(repo, base.unwrap_or(repo), "")),
        ),
        (
            "CODE_JAVA_VERSION",
            base.and_then(detect_java_version_from_pom)
                .unwrap_or_default(),
        ),
        app,
        (
            "KARATE_TOOL_VERSIONS",
            path_value(detect_karate_tool_versions(repo, "")),
        ),
        ("WORKFLOW_FILES", workflows.relative_files.join(" ")),
        ("MAVEN_CLI_FLAGS", workflows.maven_cli_flags.join(" ")),
        (
            "MAVEN_PROP_FLAGS",
            if cache == "pom" {
                "-Dmaven.build.cache.enabled=true"
            } else {
                ""
            }
            .to_owned(),
        ),
        ("MAVEN_CACHE_SOURCE", cache.to_owned()),
        profiles,
        source,
        status,
        candidates,
        health,
        ("COVERAGE_THRESHOLD", thresholds.coverage),
        ("COVERAGE_CHANGES_THRESHOLD", thresholds.changes),
        ("COVERAGE_CLI_FLAGS", coverage_cli.to_owned()),
        ("COVERAGE_PROP_FLAGS", workflows.coverage.prop_flags.clone()),
        ("COVERAGE_SOURCE", coverage_source.to_owned()),
    ] {
        assignment(&mut output, name, &value);
    }
    for (command, profile) in [
        ("COMPILE", &workflows.compile),
        ("BUILD", &workflows.build),
        ("TEST", &workflows.test),
        ("VERIFY", &workflows.verify),
    ] {
        command_assignments(&mut output, command, profile);
    }
    assignment(
        &mut output,
        "VERIFY_IT_LOCAL_CONTAINERS",
        testcontainers_default(base),
    );
    assignment(
        &mut output,
        "COMPOSE_FILE",
        &detected_compose(repo, ComposeKind::Boot),
    );
    assignment(
        &mut output,
        "E2E_COMPOSE_FILE",
        &detected_compose(repo, ComposeKind::E2e),
    );
    Ok(output)
}

fn coverage_profile<'a>(
    base: Option<&Path>,
    workflows: &'a WorkflowDetections,
) -> (&'a str, &'a str) {
    if workflows.coverage.cli_flags.is_empty() && base.is_some_and(jacoco_pom_profile) {
        ("-Pjacoco", "pom profile")
    } else {
        (&workflows.coverage.cli_flags, &workflows.coverage.source)
    }
}

fn assignment(output: &mut String, name: &str, value: &str) {
    writeln!(output, "MAKEVN_PROFILE_{name}={}", quote_value(value)).expect("write to string");
}

fn command_assignments(output: &mut String, command: &str, profile: &CommandProfile) {
    for (suffix, value) in [
        ("WORKFLOW_FILE", &profile.workflow_file),
        ("CLI_FLAGS", &profile.cli_flags),
        ("PROP_FLAGS", &profile.prop_flags),
        ("PRE_GOALS", &profile.pre_goals),
    ] {
        assignment(output, &format!("{command}_{suffix}"), value);
    }
}

fn testcontainers_default(base: Option<&Path>) -> &'static str {
    if base.is_some_and(|path| {
        walk_poms(path, &|text| {
            text.contains("<groupId>org.testcontainers</groupId>")
        })
    }) {
        "TRUE"
    } else {
        ""
    }
}

fn path_value(path: Option<PathBuf>) -> String {
    path.map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn detected_compose(repo: &Path, kind: ComposeKind) -> String {
    match find_compose_files(repo, kind).as_slice() {
        [path] => path.to_string_lossy().into_owned(),
        _ => String::new(),
    }
}

fn timestamp() -> Result<String, String> {
    let mut utc = std::mem::MaybeUninit::uninit();
    // gmtime_r writes a UTC calendar value into caller-owned storage.
    if unsafe { libc::gmtime_r(&libc::time(std::ptr::null_mut()), utc.as_mut_ptr()) }.is_null() {
        return Err("Failed to determine the profile generation time".to_owned());
    }
    let utc = unsafe { utc.assume_init() };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        utc.tm_year + 1900,
        utc.tm_mon + 1,
        utc.tm_mday,
        utc.tm_hour,
        utc.tm_min,
        utc.tm_sec,
    ))
}
