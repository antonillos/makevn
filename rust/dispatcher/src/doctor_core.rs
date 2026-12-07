//! Native doctor diagnosis for the MCP doctor tools.
//!
//! Replaces the Bash snapshot for the fields the MCP result contract consumes:
//! repository and Maven project detection, initialization status, Compose
//! discovery, pending setup questions and their content-derived token, and the
//! suggested next step. External tools (mvn, git, docker) remain invocable where
//! the diagnosis needs them; the Bash/Python doctor snapshot does not run.

use crate::doctor_config::{read_assignments, Assignment};
use crate::doctor_setup::{collect_questions, Question, QuestionInputs, SetupSnapshot};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const MAKEVN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The consumed snapshot fields, collected natively.
pub(crate) struct DoctorDiagnosis {
    pub(crate) repo_root: PathBuf,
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
    suggested_health_url: String,
    boot_candidates: String,
    e2e_candidates: String,
    profiles_pending: bool,
    karate_candidates: String,
    karate_profiles_status: String,
    karate_profiles_value: String,
    app_health_url: String,
}

fn config_value(config: &[Assignment], key: &str) -> String {
    config
        .iter()
        .find(|assignment| assignment.key == key)
        .map(|assignment| assignment.value.clone())
        .unwrap_or_default()
}

/// Detect the unambiguous outer Maven project without selecting a reactor
/// child, mirroring libexec/makevn/common/maven_project.py.
pub(crate) fn detect_maven_base_path(root: &Path) -> Result<Option<PathBuf>, String> {
    for preferred in [root.to_path_buf(), root.join("code")] {
        if preferred.join("pom.xml").is_file() {
            return Ok(Some(preferred));
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    discover_maven_projects(root, root, &mut candidates)?;
    match candidates.len() {
        0 => Ok(None),
        1 => Ok(Some(candidates.remove(0))),
        _ => {
            let names: Vec<String> = candidates
                .iter()
                .filter_map(|path| path.strip_prefix(root).ok())
                .map(|relative| relative.to_string_lossy().into_owned())
                .collect();
            Err(format!(
                "Ambiguous Maven projects: {}. Use an isolated checkout containing the intended Maven project.",
                names.join(", ")
            ))
        }
    }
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
        .filter(|path| {
            path.file_name()
                .map(|name| {
                    let name = name.to_string_lossy();
                    name != ".git"
                        && name != ".makevn"
                        && name != "target"
                        && name != "node_modules"
                })
                .unwrap_or(false)
        })
        .collect();
    children.sort();
    let has_pom = children.iter().any(|path| {
        path.file_name()
            .map(|name| name == "pom.xml")
            .unwrap_or(false)
    });
    if has_pom && directory != root && !candidates.contains(&directory.to_path_buf()) {
        candidates.push(directory.to_path_buf());
    }
    if has_pom {
        return Ok(());
    }
    for child in children {
        if child.is_dir() {
            discover_maven_projects(root, &child, candidates)?;
        }
    }
    Ok(())
}

/// Initialization state from the four state files and the manifest version.
fn initialization_status(repo_root: &Path) -> Result<(bool, String), String> {
    let state_dir = repo_root.join(".makevn");
    if !state_dir.exists() {
        return Ok((false, String::from("not initialized")));
    }
    let manifest = state_dir.join("manifest");
    let config = state_dir.join("config");
    let profile = state_dir.join("profile.env");
    let state_json = state_dir.join("state.json");
    if !config.is_file() || !profile.is_file() || !state_json.is_file() {
        return Ok((true, String::from("incomplete")));
    }
    let manifest_text = fs::read_to_string(&manifest).unwrap_or_default();
    let manifest_version = manifest_text
        .lines()
        .find_map(|line| line.strip_prefix("makevn_version="))
        .unwrap_or_default()
        .trim()
        .to_string();
    if manifest_version != MAKEVN_VERSION {
        return Ok((true, String::from("stale")));
    }
    Ok((true, String::from("initialized")))
}

/// Compose file discovery: docker-compose files at the Maven root and repo
/// root, sorted, with the legacy discovery depth.
fn find_compose_files(repo_root: &Path, maven_base_path: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut roots = vec![repo_root.to_path_buf()];
    if maven_base_path != repo_root {
        roots.push(maven_base_path.to_path_buf());
    }
    for base in roots {
        let entries = match fs::read_dir(&base) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.filter_map(std::result::Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_compose = (name.starts_with("docker-compose") || name.starts_with("compose"))
                && (name.ends_with(".yml") || name.ends_with(".yaml"));
            if is_compose && entry.path().is_file() && !found.contains(&entry.path()) {
                found.push(entry.path());
            }
        }
    }
    found.sort();
    found
}

/// Render one compose selection like the Bash snapshot: an explicit config
/// value wins; one candidate auto-selects; several candidates are ambiguous.
fn resolve_compose_setting(configured: &str, candidates: &[PathBuf]) -> (String, String) {
    if configured == "none" {
        let none_note = String::from("none");
        return (none_note.clone(), none_note);
    }
    if !configured.is_empty() {
        return (configured.to_string(), String::new());
    }
    match candidates.len() {
        0 => (String::from("not found"), String::new()),
        1 => (candidates[0].to_string_lossy().into_owned(), String::new()),
        _ => {
            let note = format!(
                "ambiguous ({} files found; set MAKEVN_COMPOSE_FILE in .makevn/config)",
                candidates.len()
            );
            (note, String::new())
        }
    }
}

impl DoctorDiagnosis {
    pub(crate) fn collect(repo_root: &Path) -> Result<DoctorDiagnosis, String> {
        let config =
            read_assignments(&repo_root.join(".makevn/config"), "config")?.unwrap_or_default();
        let (_initialized, init_status) = initialization_status(repo_root)?;
        let maven_base_path = detect_maven_base_path(repo_root)?;
        let supported = maven_base_path.is_some();
        let base = maven_base_path.unwrap_or_else(|| repo_root.to_path_buf());
        let boot_discovered = find_compose_files(repo_root, &base);
        let boot_setting = config_value(&config, "MAKEVN_COMPOSE_FILE");
        let e2e_setting = config_value(&config, "MAKEVN_E2E_COMPOSE_FILE");
        let (compose_file, boot_candidates_noise) =
            resolve_compose_setting(&boot_setting, &boot_discovered);
        let e2e_discovered = boot_discovered
            .iter()
            .filter(|path| !boot_setting.is_empty() || path.as_os_str() != Path::new(&compose_file))
            .cloned()
            .collect::<Vec<_>>();
        let (e2e_compose_file, _) = resolve_compose_setting(&e2e_setting, &e2e_discovered);
        let _ = boot_candidates_noise;
        let compose_env_file = config_value(&config, "MAKEVN_COMPOSE_ENV_FILE");
        let compose_project_scope =
            if config_value(&config, "MAKEVN_COMPOSE_PROJECT_SCOPE").is_empty() {
                String::from("compose")
            } else {
                config_value(&config, "MAKEVN_COMPOSE_PROJECT_SCOPE")
            };
        let app_health_url = config_value(&config, "MAKEVN_APP_HEALTH_URL");
        let karate_profiles_value = config_value(&config, "MAKEVN_KARATE_APP_PROFILES");
        let health_pending = app_health_url.is_empty() && supported;

        let boot_candidates = if compose_file.starts_with("ambiguous") {
            boot_discovered
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            String::new()
        };
        let e2e_candidates = if e2e_compose_file.starts_with("ambiguous") {
            String::new()
        } else {
            String::new()
        };
        let karate_profiles_status = if karate_profiles_value.is_empty() {
            String::from("missing")
        } else {
            String::from("resolved")
        };
        let karate_candidates = String::new();
        let mut suggested_next = String::new();
        let mut suggested_note = String::new();
        if init_status == "not initialized" && supported {
            suggested_next = String::from("makevn init");
        } else if init_status != "initialized" {
            suggested_next = String::from("makevn init --force");
        }
        if !supported {
            suggested_next.clear();
            suggested_note = String::from(
                "no automatic recommendation: Maven repository signals were not detected",
            );
        }
        let compose_ambiguous =
            compose_file.starts_with("ambiguous") || e2e_compose_file.starts_with("ambiguous");
        let setup_required =
            supported && (compose_ambiguous || health_pending || !suggested_next.is_empty());
        let setup_blockers = if setup_required {
            String::from("answers_unresolved")
        } else {
            String::new()
        };
        Ok(DoctorDiagnosis {
            repo_root: repo_root.to_path_buf(),
            supported,
            maven_base_path: base.to_string_lossy().into_owned(),
            init_status,
            compose_file,
            e2e_compose_file,
            compose_env_file,
            compose_project_scope,
            questions: Vec::new(),
            suggested_next,
            suggested_note,
            suggested_optional: String::new(),
            setup_required,
            setup_blockers,
            local_containers_default: String::from("unset"),
            health_pending,
            suggested_health_url: String::new(),
            boot_candidates,
            e2e_candidates,
            profiles_pending: false,
            karate_candidates,
            karate_profiles_status,
            karate_profiles_value,
            app_health_url,
        })
    }

    /// Build the pending setup questions and token against current config.
    pub(crate) fn interactive_setup(&mut self) -> (Value, bool) {
        let inputs = QuestionInputs {
            boot_compose_candidates: &self.boot_candidates,
            e2e_compose_candidates: &self.e2e_candidates,
            suggested_health_url: &self.suggested_health_url,
            karate_profile_candidates: &self.karate_candidates,
            local_containers_pending: false,
            health_pending: self.health_pending,
            profiles_pending: self.profiles_pending,
            java_homes: "",
            java_recommended: "",
            java_details: "",
            mvnd_pending: false,
            mvnd_pin: "",
            karate_profiles_status: &self.karate_profiles_status,
            karate_profiles_value: &self.karate_profiles_value,
        };
        let questions = collect_questions(&inputs);
        self.questions = questions.clone();
        let snapshot = SetupSnapshot::collect(&self.repo_root, questions);
        let token = snapshot.token();
        let available = self.supported;
        let setup = json!({
            "required": self.setup_required,
            "status": if self.setup_required { "pending" } else { "ready" },
            "blockers": self.setup_blockers,
            "command": "makevn doctor",
            "requires_tty": false,
            "questions": self.questions.iter().map(|q| q.to_value()).collect::<Vec<_>>(),
            "setupToken": Value::String(token),
            "available": available,
        });
        (setup, available)
    }

    /// Serialize the consumed snapshot fields with the legacy JSON shape.
    pub(crate) fn to_snapshot_json(&mut self) -> Value {
        let (interactive_setup, _available) = self.interactive_setup();
        let repo_root = self.repo_root.to_string_lossy().into_owned();
        let mut repository_analysis = Map::new();
        repository_analysis.insert(String::from("repo_root"), Value::String(repo_root));
        repository_analysis.insert(
            String::from("docker_compose_file"),
            Value::String(self.compose_file.clone()),
        );
        repository_analysis.insert(
            String::from("docker_e2e_compose_file"),
            Value::String(self.e2e_compose_file.clone()),
        );
        repository_analysis.insert(
            String::from("java_maven_repo"),
            Value::String(String::from(if self.supported { "yes" } else { "unknown" })),
        );
        repository_analysis.insert(
            String::from("maven_base_path"),
            Value::String(self.maven_base_path.clone()),
        );
        repository_analysis.insert(
            String::from("existing_makevn"),
            Value::String(String::from(if self.repo_root.join(".makevn").exists() {
                "yes"
            } else {
                "unknown"
            })),
        );
        repository_analysis.insert(
            String::from("current_makevn_status"),
            Value::String(self.init_status.clone()),
        );
        repository_analysis.insert(
            String::from("karate_app_profiles"),
            Value::String(self.karate_profiles_value.clone()),
        );
        repository_analysis.insert(
            String::from("karate_app_profiles_candidates"),
            Value::String(self.karate_candidates.clone()),
        );
        repository_analysis.insert(
            String::from("detected_app_health_url"),
            Value::String(self.app_health_url.clone()),
        );
        repository_analysis.insert(
            String::from("local_containers_default"),
            Value::String(self.local_containers_default.clone()),
        );
        repository_analysis.insert(
            String::from("repository_support_status"),
            Value::String(String::from(if self.supported {
                "supported"
            } else {
                "unsupported"
            })),
        );
        for (key, value) in [
            ("code_tool_versions", ""),
            ("code_java_error", ""),
            ("code_java_version", ""),
            ("application_runnable", "unknown"),
            ("karate_tool_versions", ""),
            ("detected_workflow_files", ""),
            ("detected_maven_cli_flags", ""),
            ("detected_maven_prop_flags", ""),
            ("detected_maven_cache", ""),
            ("karate_app_profiles_source", ""),
            ("detected_coverage_activation", ""),
            ("jacoco_report_layout", ""),
            ("jacoco_report_dir", ""),
            ("jacoco_xml_reports", ""),
            ("crap4java_analyzer", ""),
            ("detected_coverage_threshold", ""),
            ("detected_coverage_changes_threshold", ""),
            ("compile_profile", ""),
            ("build_profile", ""),
            ("test_profile", ""),
            ("verify_profile", ""),
            ("resolved_code_maven", ""),
            ("code_maven_diagnostic", ""),
            ("resolved_karate_maven", ""),
            ("karate_maven_diagnostic", ""),
            ("resolved_code_java_home", ""),
            ("compatible_code_java_homes", ""),
            ("code_java_home_recommendation", ""),
            ("resolved_code_java_version", ""),
            ("resolved_karate_java_home", ""),
            ("resolved_karate_java_version", ""),
            ("run_command_configured", ""),
            ("persisted_profile", ""),
            ("checkstyle_available", "no"),
            ("mutation_available", "no"),
            ("mutation_goal", ""),
        ] {
            repository_analysis.insert(String::from(key), Value::String(String::from(value)));
        }
        json!({
            "mvnd": {"preference": "automatic", "status": "missing", "available": false,
                     "executor": "maven", "warning": ""},
            "version": 1,
            "docker_bind_mounts": {"status": "unavailable", "checks": []},
            "docker_e2e_compose": {"status": "unavailable", "checks": []},
            "compose_project_scope": self.compose_project_scope,
            "compose_env_file": self.compose_env_file,
            "command": "doctor",
            "test_processes": {"status": "unavailable", "processes": []},
            "analysis_status": "completed",
            "interactive_setup": interactive_setup,
            "doctor_build": {
                "current_version": MAKEVN_VERSION,
                "previous_version": "",
                "status": "unknown",
            },
            "repository_analysis": repository_analysis,
            "suggested_next_step": {
                "next": self.suggested_next,
                "optional": self.suggested_optional,
                "note": self.suggested_note,
            },
        })
    }
}

/// Compose one doctor MCP result natively: diagnosis, questions, token.
pub(crate) fn native_doctor_snapshot(repo_root: &Path) -> Result<Value, String> {
    let mut diagnosis = DoctorDiagnosis::collect(repo_root)?;
    if !diagnosis.supported {
        return Ok(diagnosis.to_snapshot_json());
    }
    // The suggestions above describe initialization only; the setup verdict
    // reflects the pending questions this invocation produces.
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
) -> Result<Value, String> {
    let mut diagnosis = DoctorDiagnosis::collect(repo_root)?;
    let (_, _available) = diagnosis.interactive_setup();
    let snapshot = SetupSnapshot::collect(repo_root, diagnosis.questions.clone());
    crate::doctor_setup::apply_answers(
        &snapshot,
        if diagnosis.supported {
            "supported"
        } else {
            "unsupported"
        },
        &diagnosis.suggested_next,
        token,
        answers,
    )
    .map_err(|error| {
        if error.is_stale() {
            format!(
                "{}: {}",
                crate::mcp_doctor::STALE_SETUP_TOKEN,
                error.message()
            )
        } else {
            error.message().to_string()
        }
    })?;
    // The fresh diagnosis reflects the just-saved answers.
    native_doctor_snapshot(repo_root)
}
