//! Native doctor diagnosis for the MCP doctor tools.
//!
//! Replaces the Bash snapshot for the fields the MCP result contract consumes:
//! repository and Maven project detection, initialization status, Compose
//! discovery, pending setup questions and their content-derived token, and the
//! suggested next step. External tools (mvn, git, docker) remain invocable where
//! the diagnosis needs them; the Bash/Python doctor snapshot does not run.

use crate::doctor_config::{read_assignments, Assignment};
use crate::doctor_detection::{find_compose_files, ComposeKind};
use crate::doctor_profile::{MvndStatus, RepoAnalysis};
use crate::doctor_setup::{collect_questions, Question, QuestionInputs, SetupSnapshot};
use crate::karate_workflow::karate_scope_lines;
use crate::pom_scan::has_http_server;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const MAKEVN_VERSION: &str = match option_env!("MAKEVN_BUILD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// The consumed snapshot fields, collected natively.
pub(crate) struct DoctorDiagnosis {
    pub(crate) repo_root: PathBuf,
    pub(crate) analysis: RepoAnalysis,
    pub(crate) mvnd: MvndStatus,
    pub(crate) maven_pin_diagnostic: String,
    pub(crate) java: crate::jdk_engine::JavaResolution,
    pub(crate) supported: bool,
    pub(crate) maven_base_path: String,
    pub(crate) init_status: String,
    pub(crate) compose_file: String,
    pub(crate) e2e_compose_file: String,
    pub(crate) compose_env_file: String,
    pub(crate) compose_project_scope: String,
    pub(crate) questions: Vec<Question>,
    pub(crate) suggested_next: String,
    pub(crate) suggested_note: String,
    pub(crate) suggested_optional: String,
    pub(crate) setup_required: bool,
    pub(crate) setup_blockers: String,
    pub(crate) local_containers_default: String,
    health_pending: bool,
    health_detected: bool,
    suggested_health_url: String,
    boot_candidates: String,
    e2e_candidates: String,
    profiles_pending: bool,
    local_containers_pending: bool,
    karate_candidates: String,
    karate_profiles_status: String,
    karate_profiles_value: String,
    karate_profiles_source: String,
    app_health_url: String,
    app_runnable: bool,
    doctor_build: (String, String, String),
}

fn config_value(config: &[Assignment], key: &str) -> String {
    config
        .iter()
        .find(|assignment| assignment.key == key)
        .map(|assignment| assignment.value.clone())
        .unwrap_or_default()
}

/// The `.tool-versions` java major behind a resolved tool-versions path.
fn code_tool_versions_java_version(code_tool_versions: &str) -> String {
    let path = Path::new(code_tool_versions);
    if code_tool_versions == "unresolved" || !path.is_file() {
        return String::new();
    }
    crate::doctor_profile::tool_versions_java_major(path).unwrap_or_default()
}

/// The legacy `code_tool_versions` selection argument: an empty string
/// when no tool-versions file was detected (the report field shows
/// "unresolved" instead).
fn code_tool_versions_path(code_tool_versions: &str) -> String {
    if code_tool_versions == "unresolved" {
        String::new()
    } else {
        code_tool_versions.to_owned()
    }
}

/// Resolve the unambiguous outer Maven project, mirroring
/// libexec/makevn/common/maven_project.py.
pub(crate) fn detect_maven_base_path(root: &Path) -> Result<Option<PathBuf>, String> {
    for preferred in [root.to_path_buf(), root.join("code")] {
        if preferred.join("pom.xml").is_file() {
            return Ok(Some(preferred));
        }
    }
    match maven_project_candidates(root) {
        0 => Ok(None),
        1 => Ok(Some(project_candidate(root))),
        count => Err(ambiguous_maven_message(root, count)),
    }
}

fn maven_project_candidates(root: &Path) -> usize {
    let mut candidates = Vec::new();
    let _ = discover_maven_projects(root, root, &mut candidates);
    candidates.len()
}

fn project_candidate(root: &Path) -> PathBuf {
    let mut candidates = Vec::new();
    let _ = discover_maven_projects(root, root, &mut candidates);
    candidates.remove(0)
}

fn ambiguous_maven_message(root: &Path, count: usize) -> String {
    let mut candidates = Vec::new();
    let _ = discover_maven_projects(root, root, &mut candidates);
    let names: Vec<String> = candidates
        .iter()
        .filter_map(|path| path.strip_prefix(root).ok())
        .map(|relative| relative.to_string_lossy().into_owned())
        .collect();
    format!(
        "Ambiguous Maven projects ({} found: {}): use an isolated checkout containing the intended Maven project.",
        count,
        names.join(", ")
    )
}

fn discover_maven_projects(
    root: &Path,
    directory: &Path,
    candidates: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let entries = fs::read_dir(directory).map_err(|error| error.to_string())?;
    let mut children: Vec<PathBuf> = entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| not_ignored_dir(path))
        .collect();
    children.sort();
    if children.iter().any(is_pom_path) {
        if directory != root {
            candidates.push(directory.to_path_buf());
        }
        return Ok(());
    }
    for child in children {
        if child.is_dir() {
            discover_maven_projects(root, &child, candidates)?;
        }
    }
    Ok(())
}

fn not_ignored_dir(path: &Path) -> bool {
    path.file_name()
        .map(|name| {
            let name = name.to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | ".makevn" | "target" | "node_modules"
            )
        })
        .unwrap_or(false)
}

fn is_pom_path(path: &PathBuf) -> bool {
    path.file_name().is_some_and(|name| name == "pom.xml")
}

/// Initialization state from the four state files and the manifest version.
fn initialization_status(repo_root: &Path) -> Result<(bool, String), String> {
    let state_dir = repo_root.join(".makevn");
    if !state_dir.exists() {
        return Ok((false, String::from("not initialized")));
    }
    let reach = state_reach(&state_dir);
    let complete = reach.config && reach.profile && reach.state;
    if !complete {
        return Ok((true, String::from("incomplete")));
    }
    if manifest_matches(&reach.manifest) {
        return Ok((true, String::from("initialized")));
    }
    Ok((true, String::from("stale")))
}

struct StateReach {
    manifest: Option<String>,
    config: bool,
    profile: bool,
    state: bool,
}

fn state_reach(state_dir: &Path) -> StateReach {
    StateReach {
        manifest: fs::read_to_string(state_dir.join("manifest"))
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("makevn_version="))
                    .map(|value| value.trim().to_owned())
            }),
        config: state_dir.join("config").is_file(),
        profile: state_dir.join("profile.env").is_file(),
        state: state_dir.join("state.json").is_file(),
    }
}

fn manifest_matches(manifest: &Option<String>) -> bool {
    manifest
        .as_deref()
        .is_some_and(|version| version == MAKEVN_VERSION)
}

/// Render one compose selection like the Bash snapshot: an explicit config
/// value wins; one candidate auto-selects; several candidates are ambiguous.
fn resolve_compose_setting(configured: &str, candidates: &[PathBuf]) -> (String, String) {
    if configured == "none" {
        return (String::from("none"), String::from("none"));
    }
    if !configured.is_empty() {
        return (configured.to_string(), String::new());
    }
    match candidates.len() {
        0 => (String::from("not found"), String::new()),
        1 => (single_candidate(candidates), String::new()),
        _ => (ambiguous_note(candidates), String::new()),
    }
}

fn single_candidate(candidates: &[PathBuf]) -> String {
    candidates[0].to_string_lossy().into_owned()
}

fn ambiguous_note(candidates: &[PathBuf]) -> String {
    format!(
        "ambiguous ({} files found; set MAKEVN_COMPOSE_FILE in .makevn/config)",
        candidates.len()
    )
}

fn health_url(base: &Path, path: &str) -> String {
    let port = detect_app_port(base);
    let context = detect_context_path(base).unwrap_or_default();
    let context = context.trim_matches('/');
    let origin = if context.is_empty() {
        format!("http://localhost:{port}")
    } else {
        format!("http://localhost:{port}/{context}")
    };
    format!("{origin}/{path}", path = path.trim_start_matches('/'))
}

fn detected_health_path(base: &Path) -> Option<String> {
    app_config_files(base)
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .find_map(|config| management_health_path(&config))
        .or_else(|| has_http_server(base, true).then(|| "/actuator/health".to_owned()))
}

fn management_health_path(config: &str) -> Option<String> {
    config
        .lines()
        .find_map(management_base_path)
        .map(|path| format!("{}/health", path.trim_end_matches('/')))
        .or_else(|| {
            config
                .lines()
                .any(management_health_enabled)
                .then(|| "/actuator/health".to_owned())
        })
}

fn management_base_path(line: &str) -> Option<&str> {
    let value = line
        .trim_start()
        .strip_prefix("management.endpoints.web.base-path")?;
    let value = value.trim_start().strip_prefix(['=', ':'])?.trim_start();
    value
        .split(['#', ' ', '\t'])
        .next()
        .filter(|value| !value.is_empty())
}

fn management_health_enabled(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("management.endpoint.health.")
        || (line.starts_with("management.endpoints.web.exposure.include")
            && line.contains("health"))
}

fn detect_app_port(base: &Path) -> String {
    for config in app_config_files(base) {
        if let Some(port) = properties_port(&config) {
            return port;
        }
        if let Some(port) = yaml_port(&config) {
            return port;
        }
    }
    String::from("8080")
}

fn properties_port(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    text.lines().find_map(properties_port_line)
}

fn properties_port_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    for marker in PORT_MARKERS {
        if let Some(rest) = strip_config_prefix(trimmed, marker) {
            return digits_prefix(rest.trim());
        }
    }
    None
}

const PORT_MARKERS: &[&str] = &["server.port:", "server.port="];

fn strip_config_prefix<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    if line.starts_with(marker) {
        line.get(marker.len()..)
    } else {
        None
    }
}

fn digits_prefix(value: &str) -> Option<String> {
    let digits: String = value.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!digits.is_empty()).then_some(digits)
}

fn yaml_port(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    server_block_port(&text)
}

fn server_block_port(text: &str) -> Option<String> {
    let mut context = ServerContext::fresh();
    for line in text.lines() {
        if let Some(port) = context.consume(line) {
            return Some(port);
        }
    }
    None
}

struct ServerContext {
    active: bool,
    indent: usize,
}

impl ServerContext {
    fn fresh() -> ServerContext {
        ServerContext {
            active: false,
            indent: 0,
        }
    }

    fn consume(&mut self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if is_yaml_server_block(line, false) {
            self.active = true;
            self.indent = indentation(line);
            return None;
        }
        if self.active && !trimmed.is_empty() && indentation(line) <= self.indent {
            self.active = false;
        }
        self.port_in_block(trimmed)
    }

    fn port_in_block(&self, trimmed: &str) -> Option<String> {
        if !self.active {
            return None;
        }
        trimmed
            .strip_prefix("port:")
            .and_then(|rest| digits_prefix(rest.trim()))
    }
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn detect_context_path(base: &Path) -> Option<String> {
    let configs: Vec<_> = app_config_files(base)
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok())
        .collect();
    configs
        .iter()
        .find_map(|text| text.lines().find_map(context_path_from_line))
        .or_else(|| {
            [false, true].into_iter().find_map(|nested| {
                configs
                    .iter()
                    .find_map(|text| yaml_context_path(text, nested))
            })
        })
}

fn yaml_context_path(text: &str, nested: bool) -> Option<String> {
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let indent = indentation(line);
        if is_yaml_server_block(line, nested) {
            let path = lines
                .clone()
                .filter(|line| is_yaml_content(line))
                .take_while(|line| indentation(line) > indent)
                .find_map(yaml_context_value);
            if path.is_some() {
                return path;
            }
        }
    }
    None
}

fn is_yaml_server_block(line: &str, nested: bool) -> bool {
    line.split('#')
        .next()
        .is_some_and(|key| key.trim() == "server:")
        && (indentation(line) > 0) == nested
}

fn is_yaml_content(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && !line.starts_with('#')
}

fn yaml_context_value(line: &str) -> Option<String> {
    let value = line.trim_start().strip_prefix("context-path:")?;
    let value = value.split('#').next()?.trim().trim_matches(['\'', '"']);
    (!value.is_empty()).then(|| value.to_owned())
}

fn context_path_from_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    for marker in CONTEXT_MARKERS {
        if let Some(rest) = strip_config_prefix(trimmed, marker) {
            let value = rest.split_whitespace().next().unwrap_or("");
            if !value.is_empty() {
                return Some(value.trim_end_matches('#').trim().to_owned());
            }
        }
    }
    None
}

const CONTEXT_MARKERS: &[&str] = &[
    "server.servlet.context-path:",
    "server.context-path:",
    "server.servlet.context-path=",
    "server.context-path=",
];

/// application*.properties/yml ordered paths, mirroring makevn_app_config_files.
fn app_config_files(base: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in walk_directories(base) {
        if let Some(path) = config_candidate(&entry) {
            files.push(path);
        }
    }
    files.sort_unstable_by(|a, b| {
        config_priority(a)
            .cmp(&config_priority(b))
            .then_with(|| a.cmp(b))
    });
    files
}

fn config_priority(path: &Path) -> u8 {
    match path.file_stem().and_then(|stem| stem.to_str()) {
        Some("application-standalone") => 0,
        Some("application-local") => 1,
        Some("application") => 2,
        _ => 3,
    }
}

fn config_candidate(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    let in_resources = path.to_string_lossy().contains("src/main/resources");
    let recognized = in_resources
        && name.starts_with("application")
        && matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("properties") | Some("yml") | Some("yaml")
        );
    recognized.then(|| path.to_path_buf())
}

fn walk_directories(base: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![base.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(std::result::Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// Whether Testcontainers appears in the project POMs, mirroring
/// makevn_detect_testcontainers_from_repo.
fn testcontainers_signal(base: &Path) -> bool {
    pom_mentions_testcontainers(base)
}

fn pom_mentions_testcontainers(base: &Path) -> bool {
    walk_directories(base)
        .iter()
        .filter(|path| path.file_name().is_some_and(|name| name == "pom.xml"))
        .any(|pom| {
            fs::read_to_string(pom)
                .map(|text| text.contains("<groupId>org.testcontainers</groupId>"))
                .unwrap_or(false)
        })
}

/// Aggregate the Spring profile evidence from .github/workflows into the
/// legacy status shape: resolved single value, ambiguous otherwise.
struct KarateProfileEvidence {
    status: String,
    profiles_value: String,
    candidates: String,
    source: String,
}

pub(crate) fn detected_profile_application(
    repo: &Path,
    base: Option<&Path>,
) -> [(&'static str, String); 6] {
    let karate = karate_profile_evidence(repo);
    let source = if karate.status == "missing" {
        String::new()
    } else {
        karate.source
    };
    [
        (
            "APP_RUNNABLE",
            if app_runnable_signal(repo, base.unwrap_or(repo)) {
                "yes"
            } else {
                "no"
            }
            .to_owned(),
        ),
        ("KARATE_APP_PROFILES", karate.profiles_value),
        ("KARATE_APP_PROFILES_SOURCE", source),
        ("KARATE_APP_PROFILES_STATUS", karate.status),
        ("KARATE_APP_PROFILES_CANDIDATES", karate.candidates),
        (
            "APP_HEALTH_URL",
            base.and_then(|base| detected_health_path(base).map(|path| health_url(base, &path)))
                .unwrap_or_default(),
        ),
    ]
}

fn karate_profile_evidence(repo_root: &Path) -> KarateProfileEvidence {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut unresolved: Vec<String> = Vec::new();
    for path in workflow_files(repo_root) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        scan_workflow(&path, repo_root, &text, &mut found, &mut unresolved);
    }
    evidence_from(found, unresolved)
}

fn workflow_files(repo_root: &Path) -> Vec<PathBuf> {
    let workflows = repo_root.join(".github/workflows");
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(&workflows) else {
        return files;
    };
    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_file() && (extension == "yml" || extension == "yaml") {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn scan_workflow(
    path: &Path,
    repo_root: &Path,
    text: &str,
    found: &mut Vec<(String, String)>,
    unresolved: &mut Vec<String>,
) {
    let relative = path
        .strip_prefix(repo_root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned();
    for (number, line) in karate_scope_lines(text) {
        for hit in crate::doctor_detection::profile_hits(&line) {
            let source = format!("{relative}:{number}");
            if hit.valid {
                found.push((hit.value, source));
            } else {
                unresolved.push(source);
            }
        }
    }
}

fn evidence_from(found: Vec<(String, String)>, unresolved: Vec<String>) -> KarateProfileEvidence {
    let mut sources = sources_of(&found);
    sources.extend(unresolved.iter().cloned());
    sources.dedup();
    let source = sources.join("; ");
    if found.is_empty() && unresolved.is_empty() {
        return KarateProfileEvidence {
            status: String::from("missing"),
            profiles_value: String::new(),
            candidates: String::new(),
            source: String::from("not detected; application defaults"),
        };
    }
    let unique_values: Vec<String> = unique_values(&found);
    if unique_values.len() == 1 && unresolved.is_empty() {
        let value = unique_values[0].clone();
        KarateProfileEvidence {
            status: String::from("resolved"),
            profiles_value: value.clone(),
            candidates: candidate_line(&value, &found),
            source,
        }
    } else {
        KarateProfileEvidence {
            status: String::from("ambiguous"),
            profiles_value: String::new(),
            candidates: ambiguous_candidates(&found, &unresolved),
            source,
        }
    }
}

/// The `file:line` sources legacy joins with `; `.
fn sources_of(found: &[(String, String)]) -> Vec<String> {
    found.iter().map(|(_, source)| source.clone()).collect()
}

fn unique_values(found: &[(String, String)]) -> Vec<String> {
    let mut values: Vec<String> = Vec::new();
    for (value, _) in found {
        if !values.contains(value) {
            values.push(value.clone());
        }
    }
    values
}

fn candidate_line(value: &str, found: &[(String, String)]) -> String {
    let locations: Vec<String> = found
        .iter()
        .filter(|(candidate, _)| candidate == value)
        .map(|(_, source)| source.clone())
        .collect();
    format!("{value} ({})", locations.join(", "))
}

fn ambiguous_candidates(found: &[(String, String)], unresolved: &[String]) -> String {
    let mut candidates = Vec::new();
    for value in unique_values(found) {
        candidates.push(candidate_line(&value, found));
    }
    for source in unresolved {
        candidates.push(format!("dynamic/unrecognized value ({source})"));
    }
    candidates.join("; ")
}

struct RepositoryLayout {
    base: PathBuf,
    supported: bool,
    config: Vec<Assignment>,
    init_status: String,
}

fn inspect_repository(
    repo: &Path,
    refresh_profile: bool,
    phase: &mut impl FnMut(&str) -> Result<(), String>,
) -> Result<RepositoryLayout, String> {
    phase("Inspecting repository layout")?;
    let maven_base = detect_maven_base_path(repo)?;
    let config = read_assignments(&repo.join(".makevn/config"), "config")?.unwrap_or_default();
    let (_, init_status) = initialization_status(repo)?;
    refresh_persisted_profile(repo, maven_base.as_deref(), refresh_profile, phase)?;
    Ok(RepositoryLayout {
        supported: maven_base.is_some(),
        base: maven_base.unwrap_or_else(|| repo.to_path_buf()),
        config,
        init_status,
    })
}

fn refresh_persisted_profile(
    repo: &Path,
    base: Option<&Path>,
    refresh: bool,
    phase: &mut impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    if refresh && repo.join(".makevn").is_dir() {
        phase("Refreshing persisted profile")?;
        crate::doctor_profile::refresh_profile(repo, base)?;
    }
    Ok(())
}

impl DoctorDiagnosis {
    /// Collect the diagnosis fields the MCP result contract consumes.
    pub(crate) fn collect(repo_root: &Path) -> Result<DoctorDiagnosis, String> {
        Self::collect_with_progress(repo_root, false, |_| Ok(()))
    }

    pub(crate) fn collect_with_progress(
        repo_root: &Path,
        refresh_profile: bool,
        mut phase: impl FnMut(&str) -> Result<(), String>,
    ) -> Result<DoctorDiagnosis, String> {
        let layout = inspect_repository(repo_root, refresh_profile, &mut phase)?;
        let RepositoryLayout {
            base,
            supported,
            config,
            init_status,
        } = layout;
        phase("Scanning workflow and Maven signals")?;
        let questions = DiagnosisQuestions::derive(repo_root, &base, &config, supported);
        let init = InitializationRecommendation::derive(init_status.clone(), supported);
        let analysis = RepoAnalysis::collect(
            repo_root,
            &base,
            &config_value(&config, "MAKEVN_CODE_TOOL_VERSIONS"),
            &config_value(&config, "MAKEVN_KARATE_TOOL_VERSIONS"),
            &crate::doctor_profile::CoverageConfig::from_assignments(&config),
        );
        let mvnd = crate::doctor_profile::mvnd_status(repo_root, &base, &config, supported);
        phase("Resolving Docker compose files")?;
        let compose = ComposeVerdict::derive(repo_root, &config);
        phase("Resolving Java homes")?;
        let java = crate::jdk_engine::resolve(
            repo_root,
            &base,
            &config_value(&config, "MAKEVN_CODE_JAVA_HOME"),
            &analysis.code_java_version,
            &code_tool_versions_java_version(&analysis.code_tool_versions),
            &code_tool_versions_path(&analysis.code_tool_versions),
            &config_value(&config, "MAKEVN_JAVA_HOME"),
        );
        let analysis = analysis.with_maven_diagnostics(repo_root, &java.code_java_home);
        let maven_pin_diagnostic = mvnd_diagnostic_text(&base, mvnd.pin == "Maven Wrapper (mvnw)");
        let doctor_build = record_doctor_build(repo_root);
        let required = supported && setup_verdict(&compose, &questions, &mvnd.status);
        Ok(DoctorDiagnosis {
            repo_root: repo_root.to_path_buf(),
            analysis,
            mvnd,
            maven_pin_diagnostic,
            java,
            supported,
            maven_base_path: base.to_string_lossy().into_owned(),
            doctor_build,
            init_status,
            compose_file: compose.boot,
            e2e_compose_file: compose.e2e,
            compose_env_file: config_value(&config, "MAKEVN_COMPOSE_ENV_FILE"),
            compose_project_scope: compose_scope(repo_root, &config),
            questions: Vec::new(),
            suggested_next: init.next,
            suggested_note: init.note,
            suggested_optional: String::new(),
            setup_required: required,
            setup_blockers: String::from(if required { "answers_unresolved" } else { "" }),
            local_containers_default: String::from("unset"),
            health_pending: questions.health_pending,
            health_detected: questions.health_detected,
            suggested_health_url: questions.suggested_health_url,
            boot_candidates: compose.boot_candidates,
            e2e_candidates: compose.e2e_candidates,
            profiles_pending: questions.profiles_pending,
            local_containers_pending: questions.local_containers_pending,
            karate_candidates: questions.karate_candidates,
            karate_profiles_status: questions.karate_status,
            karate_profiles_value: questions.karate_value,
            karate_profiles_source: questions.karate_source,
            app_health_url: questions.app_health_url,
            app_runnable: questions.app_runnable,
        })
    }

    /// The legacy mvnd pin text: wrapper pins carry the code maven diagnostic.
    fn mvnd_pin_with_diagnostic(&self) -> String {
        if self.mvnd.pin == "Maven Wrapper (mvnw)" {
            return format!("Maven Wrapper (mvnw): {}", self.maven_pin_diagnostic);
        }
        self.mvnd.pin.clone()
    }

    /// The pending decisions the interactive prompts read. Compose uses the
    /// ambiguous candidate lists; the other flags mirror the legacy prompt
    /// gates (`-t` checks happen later in `prompting_allowed`).
    pub(crate) fn pending_questions(&mut self) -> PendingQuestions {
        PendingQuestions {
            boot_candidates: self
                .boot_candidates
                .lines()
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .collect(),
            e2e_candidates: self
                .e2e_candidates
                .lines()
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .collect(),
            local_containers: self.local_containers_pending,
            health: self.health_pending,
            health_detected: self.health_detected,
            suggested_health_url: self.suggested_health_url.clone(),
            karate_profiles: self.profiles_pending,
            karate_candidates: self.karate_candidates.clone(),
            karate_profiles_value: self.karate_profiles_value.clone(),
            karate_profiles_source: self.karate_profiles_source.clone(),
            java_homes: self
                .java
                .java_homes
                .lines()
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
            java_details: self
                .java
                .java_details
                .lines()
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
            java_recommended: self.java.java_recommended.clone(),
        }
    }

    /// Build the pending setup questions and token against current config.
    pub(crate) fn interactive_setup(&mut self) -> (Value, bool) {
        let inputs = QuestionInputs {
            boot_compose_candidates: &self.boot_candidates,
            e2e_compose_candidates: &self.e2e_candidates,
            suggested_health_url: &self.suggested_health_url,
            karate_profile_candidates: &self.karate_candidates,
            local_containers_pending: self.local_containers_pending,
            health_pending: self.health_pending,
            profiles_pending: self.profiles_pending,
            java_homes: &self.java.java_homes,
            java_recommended: &self.java.java_recommended,
            java_details: &self.java.java_details,
            mvnd_pending: self.mvnd.status == "confirmation",
            mvnd_pin: &self.mvnd_pin_with_diagnostic(),
            karate_profiles_status: &self.karate_profiles_status,
            karate_profiles_value: &self.karate_profiles_value,
        };
        let questions = collect_questions(&inputs);
        self.questions = questions.clone();
        let snapshot = SetupSnapshot::collect(&self.repo_root, questions);
        let token = snapshot.token();
        let setup = json!({
            "required": self.setup_required,
            "status": if self.setup_required { "pending" } else { "ready" },
            "blockers": self.setup_blockers,
            "command": "makevn doctor",
            "requires_tty": false,
            "questions": self.questions.iter().map(|q| q.to_value()).collect::<Vec<_>>(),
            "setupToken": Value::String(token),
            "available": self.supported,
        });
        (setup, self.supported)
    }

    /// Serialize the consumed snapshot fields with the legacy JSON shape.
    pub(crate) fn to_snapshot_json(&mut self) -> Value {
        let (setup, _) = self.interactive_setup();
        let (runtime_identity, skill_copies) = crate::agent_skills::doctor_fields(&self.repo_root);
        let compose_worktree_ports = if self.compose_project_scope == "worktree" {
            json!({
                "boot": crate::compose_docker::worktree_port_state(&self.repo_root, &self.compose_file),
                "karate": crate::compose_docker::worktree_port_state(&self.repo_root, &self.e2e_compose_file),
            })
        } else {
            Value::Null
        };
        let boot_diagnostics =
            crate::compose_docker::doctor_stack_diagnostics(&self.repo_root, &self.compose_file);
        let karate_diagnostics = crate::compose_docker::doctor_stack_diagnostics(
            &self.repo_root,
            &self.e2e_compose_file,
        );
        json!({
            "mvnd": json!({
                "available": self.mvnd.available,
                "executor": self.mvnd.executor,
                "preference": self.mvnd.preference,
                "status": self.mvnd.status,
                "warning": self.mvnd.warning,
            }),
            "version": 1,
            "runtimeIdentity": runtime_identity,
            "projectSkillCopies": skill_copies,
            "docker_bind_mounts": boot_diagnostics,
            "docker_e2e_compose": karate_diagnostics,
            "compose_project_scope": self.compose_project_scope,
            "compose_worktree_ports": compose_worktree_ports,
            "compose_env_file": self.compose_env_file,
            "runtime": crate::runtime_config::doctor(
                &self.repo_root, &self.compose_file, &self.compose_env_file,
            ),
            "command": "doctor",
            "test_processes": json!({
                "processes": [],
                "status": "unavailable",
                "note": "Process/repository identity could not be inspected."
            }),
            "analysis_status": "completed",
            "interactive_setup": setup,
            "doctor_build": self.doctor_build_value(),
            "repository_analysis": self.repository_analysis(),
            "suggested_next_step": self.suggested_next_step(),
        })
    }

    fn repository_analysis(&self) -> Value {
        json!({
            "repo_root": self.repo_root.to_string_lossy(),
            "docker_compose_file": self.compose_file,
            "docker_e2e_compose_file": self.e2e_compose_file,
            "java_maven_repo": if self.supported { "yes" } else { "no" },
            "maven_base_path": self.maven_base_path,
            "existing_makevn": if self.repo_root.join(".makevn").is_dir() { "yes" } else { "no" },
            "current_makevn_status": self.init_status,
            "karate_app_profiles": if self.karate_profiles_value.is_empty() {
                "application defaults"
            } else {
                &self.karate_profiles_value
            },
            "karate_app_profiles_candidates": if self.karate_candidates.is_empty() {
                "none"
            } else {
                &self.karate_candidates
            },
            "karate_app_profiles_source": self.karate_profiles_source,
            "detected_app_health_url": if self.app_health_url.is_empty() {
                "not detected"
            } else {
                &self.app_health_url
            },
            "local_containers_default": self.local_containers_default,
            "application_runnable": if self.app_runnable { "yes" } else { "no" },
            "repository_support_status": if self.supported { "supported" } else { "unsupported" },
            "code_tool_versions": self.analysis.code_tool_versions,
            "code_java_version": self.analysis.code_java_version,
            "karate_tool_versions": self.analysis.karate_tool_versions,
            "detected_workflow_files": self.analysis.detected_workflow_files,
            "detected_maven_cli_flags": self.analysis.detected_maven_cli_flags,
            "detected_maven_prop_flags": self.analysis.detected_maven_prop_flags,
            "detected_maven_cache": self.analysis.detected_maven_cache_source,
            "detected_coverage_activation": self.analysis.detected_coverage_activation,
            "detected_coverage_threshold": self.analysis.detected_coverage_threshold,
            "detected_coverage_changes_threshold": self.analysis.detected_coverage_changes_threshold,
            "compile_profile": self.analysis.compile_profile,
            "build_profile": self.analysis.build_profile,
            "test_profile": self.analysis.test_profile,
            "verify_profile": self.analysis.verify_profile,
            "jacoco_report_layout": self.analysis.jacoco_report_layout,
            "jacoco_report_dir": self.analysis.jacoco_report_dir,
            "jacoco_xml_reports": self.analysis.jacoco_xml_reports,
            "crap4java_analyzer": self.analysis.crap_analyzer,
            "checkstyle_available": self.analysis.checkstyle_available,
            "mutation_available": self.analysis.mutation_available,
            "mutation_goal": self.analysis.mutation_goal,
            "resolved_code_java_home": self.java.code_java_home,
            "compatible_code_java_homes": self.java.compatible_code_java_homes,
            "code_java_home_recommendation": self.java.code_java_home_recommendation,
            "resolved_code_java_version": self.java.code_java_version_line,
            "resolved_karate_java_home": self.java.karate_java_home,
            "resolved_karate_java_version": self.java.karate_java_version_line,
            "code_java_error": self.java.code_java_error,
            "resolved_code_maven": self.analysis.resolved_code_maven,
            "code_maven_diagnostic": self.analysis.code_maven_diagnostic,
            "resolved_karate_maven": self.analysis.resolved_karate_maven,
            "karate_maven_diagnostic": self.analysis.karate_maven_diagnostic,
            "run_command_configured": self.analysis.run_command_configured,
            "persisted_profile": self.analysis.persisted_profile,
        })
    }

    fn doctor_build_value(&self) -> Value {
        let (current, previous, status) = &self.doctor_build;
        json!({
            "current_version": current,
            "previous_version": previous,
            "status": status,
        })
    }

    fn suggested_next_step(&self) -> Value {
        json!({
            "next": self.suggested_next,
            "optional": self.suggested_optional,
            "note": self.suggested_note,
        })
    }
}

/// The pending-decision verdicts derived from the repository state.
struct DiagnosisQuestions {
    app_health_url: String,
    health_pending: bool,
    health_detected: bool,
    suggested_health_url: String,
    profiles_pending: bool,
    local_containers_pending: bool,
    karate_candidates: String,
    karate_status: String,
    karate_value: String,
    karate_source: String,
    app_runnable: bool,
}

/// The pending-question inputs the interactive prompt flow reads, in legacy
/// snapshot order; mirrors the private `DiagnosisQuestions` fields without
/// re-parsing the serialized questions.
pub(crate) struct PendingQuestions {
    pub(crate) boot_candidates: Vec<PathBuf>,
    pub(crate) e2e_candidates: Vec<PathBuf>,
    pub(crate) local_containers: bool,
    pub(crate) health: bool,
    pub(crate) health_detected: bool,
    pub(crate) suggested_health_url: String,
    pub(crate) karate_profiles: bool,
    pub(crate) karate_candidates: String,
    pub(crate) karate_profiles_value: String,
    pub(crate) karate_profiles_source: String,
    pub(crate) java_homes: Vec<String>,
    pub(crate) java_details: Vec<String>,
    pub(crate) java_recommended: String,
}

impl DiagnosisQuestions {
    fn derive(
        repo_root: &Path,
        base: &Path,
        config: &[Assignment],
        supported: bool,
    ) -> DiagnosisQuestions {
        let evidence = PendingEvidence::collect(repo_root, base, config, supported);
        let configured_url = effective_health_url(
            config,
            std::env::var("MAKEVN_APP_HEALTH_URL").ok().as_deref(),
        );
        let health_path = detected_health_path(base);
        let health_detected = health_path.is_some();
        let suggestion = health_url(base, health_path.as_deref().unwrap_or("/health"));
        DiagnosisQuestions {
            health_pending: health_pending(
                &configured_url,
                base,
                health_detected,
                supported,
                evidence.runnable,
                &evidence.karate_tool_versions,
            ),
            app_health_url: reported_health_url(
                configured_url,
                health_path.as_deref(),
                &suggestion,
            ),
            health_detected,
            suggested_health_url: suggestion,
            karate_candidates: evidence.candidates,
            karate_status: evidence.status,
            karate_value: evidence.configured,
            karate_source: karate_profiles_source(config, evidence.karate_source),
            profiles_pending: evidence.profiles,
            local_containers_pending: evidence.containers,
            app_runnable: evidence.runnable,
        }
    }
}

/// The legacy `makevn_resolve_karate_profiles` source precedence:
/// environment override, config setting, else the workflow-derived CI text.
fn karate_profiles_source(config: &[Assignment], detected: String) -> String {
    if env_exported("SPRING_PROFILES_ACTIVE") {
        return String::from("environment (SPRING_PROFILES_ACTIVE)");
    }
    let configured = config_value(config, "MAKEVN_KARATE_APP_PROFILES");
    if !configured.is_empty() && configured != "@auto" {
        return String::from("config (MAKEVN_KARATE_APP_PROFILES)");
    }
    if detected.is_empty() {
        String::from("CI: not detected; application defaults")
    } else {
        format!("CI: {detected}")
    }
}

/// The raw pending signals derived once per diagnosis.
struct PendingEvidence {
    status: String,
    candidates: String,
    configured: String,
    profiles: bool,
    containers: bool,
    runnable: bool,
    karate_tool_versions: String,
    karate_source: String,
}

impl PendingEvidence {
    fn collect(
        repo_root: &Path,
        base: &Path,
        config: &[Assignment],
        supported: bool,
    ) -> PendingEvidence {
        let profile_evidence = karate_profile_evidence(repo_root);
        let configured = config_value(config, "MAKEVN_KARATE_APP_PROFILES");
        let profiles = supported
            && environment_allows_profiles()
            && profile_choice_pending(&configured, &profile_evidence.status);
        let runnable = supported && app_runnable_signal(repo_root, base);
        let karate_tool_versions = crate::doctor_profile::detect_karate_tool_versions(
            repo_root,
            &config_value(config, "MAKEVN_KARATE_TOOL_VERSIONS"),
        )
        .map_or_else(String::new, |path| path.to_string_lossy().into_owned());
        PendingEvidence {
            karate_tool_versions,
            profiles,
            status: profile_evidence.status.clone(),
            candidates: profile_evidence.candidates,
            karate_source: profile_evidence.source.clone(),
            configured: if configured.is_empty() || configured == "@auto" {
                profile_evidence.profiles_value
            } else {
                configured
            },
            containers: containers_pending(config, base, supported),
            runnable,
        }
    }
}

fn profile_choice_pending(configured: &str, status: &str) -> bool {
    match status {
        "resolved" => configured.is_empty(),
        "ambiguous" => configured.is_empty() || configured == "@auto",
        _ => false,
    }
}

/// An exported SPRING_PROFILES_ACTIVE decides the profiles without asking,
/// even when empty; MAKEVN_KARATE_APP_PROFILES must be unset or explicitly
/// `@auto`, mirroring the legacy pending rule.
fn environment_allows_profiles() -> bool {
    if env_exported("SPRING_PROFILES_ACTIVE") {
        return false;
    }
    match std::env::var("MAKEVN_KARATE_APP_PROFILES") {
        Err(_) => true,
        Ok(value) => value == "@auto",
    }
}

/// Whether a variable is exported at all (even to the empty string), matching
/// the legacy `${VAR+x}` presence test.
fn env_exported(name: &str) -> bool {
    std::env::var(name).is_ok()
}

fn effective_health_url(config: &[Assignment], exported: Option<&str>) -> String {
    exported
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| config_value(config, "MAKEVN_APP_HEALTH_URL"))
}

fn reported_health_url(configured: String, detected: Option<&str>, suggestion: &str) -> String {
    if configured.is_empty() && detected.is_some() {
        return suggestion.to_owned();
    }
    configured
}

fn health_pending(
    configured_url: &str,
    base: &Path,
    detected_endpoint: bool,
    supported: bool,
    runnable: bool,
    karate_tool_versions: &str,
) -> bool {
    supported
        && configured_url.is_empty()
        && (detected_endpoint
            || has_http_server(base, false)
            || (runnable && !karate_tool_versions.is_empty()))
}

fn containers_pending(config: &[Assignment], base: &Path, supported: bool) -> bool {
    supported
        && !config
            .iter()
            .any(|entry| entry.key == "MAKEVN_LOCAL_CONTAINERS")
        && !env_exported("LOCAL_CONTAINERS")
        && testcontainers_signal(base)
}

/// The code maven diagnostic legacy attaches to wrapper pins: the declared
/// wrapper version when readable, else the installed resolution.
fn mvnd_diagnostic_text(base: &Path, wrapper_pin: bool) -> String {
    if !base.join("pom.xml").is_file() {
        return String::from("not detected");
    }
    if wrapper_pin {
        return wrapper_declaration(base).unwrap_or_else(|| String::from("installed"));
    }
    String::new()
}

/// The Apache Maven version a wrapper distributionUrl declares.
fn wrapper_declaration(base: &Path) -> Option<String> {
    let text = fs::read_to_string(base.join(".mvn/wrapper/maven-wrapper.properties")).ok()?;
    let line = text
        .lines()
        .find(|line| line.starts_with("distributionUrl"))?;
    let regex = regex::Regex::new(r"apache-maven-([0-9]+(?:\.[0-9]+)*)-bin").ok()?;
    let captures = regex.captures(line)?;
    Some(format!(
        "{} (wrapper declaration; runtime not probed)",
        captures.get(1)?.as_str()
    ))
}

/// Whether setup is pending: any unresolved compose choice, pending question
/// for a supported repository.
fn setup_verdict(
    compose: &ComposeVerdict,
    questions: &DiagnosisQuestions,
    mvnd_status: &str,
) -> bool {
    compose.ambiguous
        || questions.health_pending
        || questions.profiles_pending
        || questions.local_containers_pending
        || mvnd_status == "confirmation"
}

/// The runnable-application signals of makevn_detect_app_runnable.
fn app_runnable_signal(repo_root: &Path, base: &Path) -> bool {
    packaging_signal(base) || main_source_signal(repo_root, base)
}

fn packaging_signal(base: &Path) -> bool {
    walk_directories(base)
        .iter()
        .filter(|path| path.file_name().is_some_and(|name| name == "pom.xml"))
        .any(|pom| {
            fs::read_to_string(pom)
                .map(|text| crate::doctor_detection::pom_has_app_packaging_signal(&text))
                .unwrap_or(false)
        })
}

fn main_source_signal(repo_root: &Path, base: &Path) -> bool {
    ["src/main/java", "code/boot/src/main/java"]
        .iter()
        .any(|relative| has_main_class(&repo_root.join(relative)))
        || has_main_class(&base.join("src/main/java"))
}

fn has_main_class(source: &Path) -> bool {
    source.is_dir()
        && walk_directories(source)
            .iter()
            .filter(|path| path.extension().map(|e| e == "java").unwrap_or(false))
            .any(|file| {
                fs::read_to_string(file)
                    .map(|text| {
                        text.contains("@SpringBootApplication")
                            || text.contains("public static void main(")
                    })
                    .unwrap_or(false)
            })
}

struct InitializationRecommendation {
    next: String,
    note: String,
}

impl InitializationRecommendation {
    fn derive(init_status: String, supported: bool) -> InitializationRecommendation {
        let next = recommendation_next(&init_status, supported);
        let note = if supported {
            String::new()
        } else {
            String::from("no automatic recommendation: Maven repository signals were not detected")
        };
        InitializationRecommendation { next, note }
    }
}

fn recommendation_next(init_status: &str, supported: bool) -> String {
    if !supported {
        return String::new();
    }
    match init_status {
        "not initialized" => String::from("makevn init"),
        "initialized" => String::new(),
        _ => String::from("makevn init --force"),
    }
}

/// The snapshot values for the selected boot and e2e compose stacks.
pub(crate) fn compose_snapshot_files(repo_root: &Path, config: &[Assignment]) -> (String, String) {
    let verdict = ComposeVerdict::derive(repo_root, config);
    (verdict.boot, verdict.e2e)
}

struct ComposeVerdict {
    boot: String,
    e2e: String,
    boot_candidates: String,
    e2e_candidates: String,
    ambiguous: bool,
}

impl ComposeVerdict {
    fn derive(repo_root: &Path, config: &[Assignment]) -> ComposeVerdict {
        let boot_found = find_compose_files(repo_root, ComposeKind::Boot);
        let e2e_found = find_compose_files(repo_root, ComposeKind::E2e);
        let (boot, _) =
            resolve_compose_setting(&config_value(config, "MAKEVN_COMPOSE_FILE"), &boot_found);
        let (e2e, _) =
            resolve_compose_setting(&config_value(config, "MAKEVN_E2E_COMPOSE_FILE"), &e2e_found);
        let ambiguous = boot.starts_with("ambiguous") || e2e.starts_with("ambiguous");
        ComposeVerdict {
            boot: boot.clone(),
            e2e: e2e.clone(),
            boot_candidates: ambiguity_candidates(boot, &boot_found),
            e2e_candidates: ambiguity_candidates(e2e, &e2e_found),
            ambiguous,
        }
    }
}

fn ambiguity_candidates(setting: String, found: &[PathBuf]) -> String {
    if !setting.starts_with("ambiguous") {
        return String::new();
    }
    join_candidates(found)
}

fn join_candidates(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The legacy `makevn_doctor_record_build`: compare the recorded doctor
/// build with the running build, then record this build's version.
fn record_doctor_build(repo_root: &Path) -> (String, String, String) {
    let state_dir = repo_root.join(".makevn");
    let version_file = state_dir.join("doctor-version");
    let mut previous = String::from("unknown");
    let mut status = String::from("unknown");
    if let Ok(first_line) = fs::read_to_string(&version_file) {
        previous = first_line.lines().next().unwrap_or("").to_owned();
        status = if previous == MAKEVN_VERSION {
            String::from("current")
        } else {
            String::from("changed")
        };
    }
    if state_dir.is_dir() {
        let stamp = state_dir.join(format!(".doctor-version.{}", std::process::id()));
        if fs::write(&stamp, format!("{MAKEVN_VERSION}\n")).is_ok() {
            let _ = fs::rename(&stamp, &version_file);
        }
    }
    (String::from(MAKEVN_VERSION), previous, status)
}
fn compose_scope(repo: &Path, config: &[Assignment]) -> String {
    match config_value(config, "MAKEVN_COMPOSE_PROJECT_SCOPE") {
        value if value.is_empty() => std::env::var("MAKEVN_COMPOSE_PROJECT_SCOPE")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| crate::compose_docker::default_project_scope(repo).to_owned()),
        value => value,
    }
}

/// Compose one doctor MCP result natively: diagnosis, questions, token.
pub(crate) fn native_doctor_snapshot(repo_root: &Path) -> Result<Value, String> {
    let mut diagnosis = DoctorDiagnosis::collect(repo_root)?;
    Ok(diagnosis.to_snapshot_json())
}

/// Apply MCP doctor_configure answers through the shared setup core.
///
/// The questions and token are those the pending diagnosis exposes; the token
/// must match the current config bytes or the answers are rejected without
/// writing. `apply_answers` enforces the legacy requirement order: supported
/// repository, no pending initialization recommendation, token match, and a
/// compose_ports answer submitted alone.
pub(crate) fn native_doctor_configure(
    repo_root: &Path,
    token: &str,
    answers: &Map<String, Value>,
) -> Result<(Value, i32), String> {
    let mut diagnosis = DoctorDiagnosis::collect(repo_root)?;
    let (_, _available) = diagnosis.interactive_setup();
    let snapshot = SetupSnapshot::collect(repo_root, diagnosis.questions.clone());
    let outcome = crate::doctor_setup::apply_answers(
        &snapshot,
        if diagnosis.supported {
            "supported"
        } else {
            "unsupported"
        },
        &diagnosis.suggested_next,
        token,
        answers,
    );
    let updated = native_doctor_snapshot(repo_root)?;
    Ok(apply_outcome_snapshot(outcome, updated))
}

/// Fold the setup outcome into the refreshed diagnosis snapshot: the
/// legacy MCP doctor_configure stdout carried the machine "Compose port
/// result" line mcp_server parses into untrustedData.composePortResult.
fn apply_outcome_snapshot(
    outcome: Result<crate::doctor_setup::ApplyOutcome, crate::doctor_setup::SetupError>,
    mut snapshot: Value,
) -> (Value, i32) {
    match outcome {
        Ok(outcome) => {
            if let crate::doctor_setup::ApplyOutcome::PortsSaved { file, ports } = outcome {
                let result = serde_json::json!({
                    "status": "approved", "file": file, "ports": ports,
                });
                snapshot["compose_port_result_line"] =
                    json!(format!("Compose port result: {result}"));
            }
            (snapshot, 0)
        }
        Err(error) => {
            snapshot["message"] = json!(error.message());
            if let Some(report) = error.port_report() {
                snapshot["compose_port_result_line"] =
                    json!(format!("Compose port result: {report}"));
            }
            if error.is_stale() {
                snapshot["errorCode"] = json!(crate::mcp_doctor::STALE_SETUP_TOKEN);
            }
            (snapshot, 2)
        }
    }
}

/// What a completed init wrote, in the legacy reporting order.
#[derive(Debug)]
pub(crate) struct InitOutcome {
    /// The created paths, `.makevn/config` first as `commands/init.sh` reports them.
    pub(crate) created: Vec<String>,
    /// True when an existing manifest made this an already-initialized run.
    pub(crate) already_initialized: bool,
}

/// The default configuration body legacy `makevn_write_config` emits; the
/// setup core validates it, so a typo here fails the doctor run immediately.
pub(crate) const DEFAULT_CONFIG: &str = concat!(
    "# makevn local configuration\n",
    "MAKEVN_JAVA_HOME=\"\"\n",
    "MAKEVN_CODE_JAVA_HOME=\"\"\n",
    "MAKEVN_KARATE_JAVA_HOME=\"\"\n",
    "MAKEVN_CODE_TOOL_VERSIONS=\"\"\n",
    "MAKEVN_KARATE_TOOL_VERSIONS=\"\"\n",
    "MAKEVN_RUN_CMD=\"\"\n",
    "MAKEVN_KARATE_APP_PROFILES=\"\"\n",
    "MAKEVN_FORMAT_CHECK_GOAL=\"\"\n",
    "MAKEVN_FORMAT_APPLY_GOAL=\"\"\n",
    "MAKEVN_CHECKSTYLE_GOAL=\"\"\n",
    "MAKEVN_COVERAGE_PROP_FLAGS=\"-Djacoco.skip=false\"\n",
    "MAKEVN_MIN_COVERAGE_THRESHOLD=\"\"\n",
    "MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD=\"\"\n",
    "MAKEVN_CRAP4JAVA_JAR=\"\"\n",
    "MAKEVN_CRAP_THRESHOLD=\"8\"\n",
    "MAKEVN_CRAP_MAX_WARNINGS=\"\"\n",
    "MAKEVN_COMPOSE_FILE=\"\"\n",
    "MAKEVN_E2E_COMPOSE_FILE=\"\"\n",
    "MAKEVN_COMPOSE_ENV_FILE=\"\"\n",
    "MAKEVN_GENERATED_CONTRACT_CLEAN_DIRS=\"\"\n",
);

/// Native init: create the state files `commands/init.sh` writes, refreshed
/// with the running diagnosis, without the Bash/Python backend.
///
/// A supported check mirrors `cmd_init`'s guard against missing Maven
/// signals. Without `--force`, an existing manifest reports the
/// "Already initialized." legacy early return; `--force` regenerates the
/// missing-or-differently-versioned state files in place, preserving user
/// configuration in `config` and `profile.env` (the legacy `init --force`
/// refreshes state around the existing files and never rewrites a config
/// that already exists).
pub(crate) fn native_init(repo_root: &Path, force: bool) -> Result<InitOutcome, String> {
    // `cmd_init` requires an unambiguous Maven project before any write:
    // no Maven project is a rejected run, an ambiguous layout dies with the
    // detection message, and a released detection result blocks mutation.
    init_requires_maven(repo_root)?;
    let state = repo_root.join(".makevn");
    let had_manifest = state.join("manifest").is_file();
    if init_already_done(&state, force) {
        return Ok(InitOutcome {
            created: Vec::new(),
            already_initialized: true,
        });
    }
    create_state_dir(&state)?;
    let created = init_settings(&state)?;
    refresh_detected_profile(repo_root)?;
    refresh_versioned_state(&state, force)?;
    let created = if had_manifest {
        // Legacy `init --force` restores the current-version manifest
        // without reporting new creations.
        Vec::new()
    } else {
        created
    };
    Ok(InitOutcome {
        created,
        already_initialized: false,
    })
}

/// Legacy init calls `makevn_refresh_profile` unconditionally after the
/// config write: workflows-detected Maven flags and profiles persist here
/// because downstream commands read only the saved profile.
fn refresh_detected_profile(repo_root: &Path) -> Result<(), String> {
    let base = detect_maven_base_path(repo_root)?;
    crate::doctor_profile::refresh_profile(repo_root, base.as_deref())
}

/// The settings files this run creates, each reported when newly written.
fn init_settings(state: &Path) -> Result<Vec<String>, String> {
    let mut created = Vec::new();
    if write_new_state_file(&state.join("config"), DEFAULT_CONFIG)? {
        created.push(String::from(".makevn/config"));
    }
    if write_new_state_file(&state.join("profile.env"), "")? {
        created.push(String::from(".makevn/profile.env"));
    }
    Ok(created)
}

/// The legacy "Already initialized." early return: an existing manifest
/// without `--force` is a no-op that keeps every setting.
fn init_already_done(state: &Path, force: bool) -> bool {
    state.join("manifest").is_file() && !force
}

/// The `cmd_init` guard: a repository without Maven signals rejects the run.
pub(crate) fn init_requires_maven(repo_root: &Path) -> Result<(), String> {
    match detect_maven_base_path(repo_root) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(String::from(
            "Cannot initialize makevn: no Maven project detected. \
No local configuration was created or updated.",
        )),
        Err(message) => Err(message),
    }
}

/// Create `.makevn` when missing, with IO errors already converted.
fn create_state_dir(state: &Path) -> Result<(), String> {
    fs::create_dir_all(state).map_err(|error| error.to_string())
}

/// Write `path` when it does not exist yet; true when this call created it.
fn write_new_state_file(path: &Path, content: &str) -> Result<bool, String> {
    if path.is_file() {
        return Ok(false);
    }
    fs::write(path, content).map_err(|error| error.to_string())?;
    Ok(true)
}

/// The versioned files init refreshes on `--force` or when missing.
fn refresh_versioned_state(state: &Path, force: bool) -> Result<(), String> {
    if force || !state.join("state.json").is_file() {
        write_default_state_json(state).map_err(|error| error.to_string())?;
    }
    if force || !state.join("manifest").is_file() {
        write_default_manifest(state).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The state.json body legacy `makevn_write_state_json` emits, with the UTC
/// stamp in the legacy `%Y-%m-%dT%H:%M:%SZ` shape.
fn write_default_state_json(state_dir: &Path) -> std::io::Result<()> {
    let content = format!(
        "{{\n  \"version\": 1,\n  \"repo_root\": {},\n  \"generated_at\": {}\n}}\n",
        json!(repo_root_display(state_dir)),
        json!(now_utc()),
    );
    fs::write(state_dir.join("state.json"), content)
}

/// The manifest body legacy `makevn_write_manifest` emits.
fn write_default_manifest(state_dir: &Path) -> std::io::Result<()> {
    fs::write(
        state_dir.join("manifest"),
        format!(
            "makevn_version={MAKEVN_VERSION}\ngenerated_at={}\n",
            now_utc()
        ),
    )
}

/// The repo root recorded in state.json: the state directory's parent.
fn repo_root_display(state_dir: &Path) -> String {
    state_dir
        .canonicalize()
        .ok()
        .and_then(|canonical| {
            canonical
                .parent()
                .map(|root| root.to_string_lossy().into_owned())
        })
        .unwrap_or_default()
}

/// The UTC wall clock in the legacy `date -u +%Y-%m-%dT%H:%M:%SZ` shape.
pub(crate) fn now_utc() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let days = seconds / 86_400;
    let seconds_of_day = seconds % 86_400;
    // Civil-from-days (Howard Hinnant's algorithm) splits the era date.
    let (year, month, day) = {
        let z = days + 719_468;
        let era = z / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let year = yoe + 400 * era;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let month_position = (5 * doy + 2) / 153;
        let day = doy - (153 * month_position + 2) / 5 + 1;
        let month = if month_position < 10 {
            month_position + 3
        } else {
            month_position - 9
        };
        (year + u64::from(month <= 2), month, day)
    };
    let hour = seconds_of_day / 3_600;
    let minute = seconds_of_day % 3_600 / 60;
    let second = seconds_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
#[path = "doctor_core_test.rs"]
mod tests;
