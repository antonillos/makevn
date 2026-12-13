//! Tests for the native CLI doctor render parity.
use super::*;
use crate::BackendPhaseFiles;
use serde_json::{json, Value};

fn fixture() -> Value {
    json!({
        "mvnd": {"available": true, "executor": "mvnd", "preference": "automatic", "status": "mvnd", "warning": ""},
        "compose_env_file": "",
        "compose_project_scope": "compose",
        "test_processes": {"processes": [], "status": "unavailable", "note": "x"},
        "docker_bind_mounts": {"checks": [], "status": "unavailable"},
        "docker_e2e_compose": {"checks": [], "status": "unavailable"},
        "doctor_build": {"current_version": "0.8.0", "previous_version": "unknown", "status": "unknown"},
        "suggested_next_step": {"next": "makevn init", "note": "", "optional": ""},
        "interactive_setup": {"questions": []},
        "repository_analysis": {
            "repo_root": "/repo", "java_maven_repo": "yes", "maven_base_path": "/repo",
            "existing_makevn": "no", "current_makevn_status": "not initialized",
            "application_runnable": "no", "build_profile": "none", "checkstyle_available": "no",
            "code_tool_versions": "unresolved", "code_java_version": "unresolved",
            "code_maven_diagnostic": "Maven version unresolved or incompatible: no",
            "compatible_code_java_homes": "none", "compile_profile": "none",
            "crap4java_analyzer": "not installed", "detected_app_health_url": "not detected",
            "detected_coverage_activation": "none", "detected_coverage_threshold": "unresolved",
            "detected_coverage_changes_threshold": "unresolved", "detected_maven_cache": "unresolved",
            "detected_maven_cli_flags": "none", "detected_maven_prop_flags": "none",
            "detected_workflow_files": "none", "docker_compose_file": "not found",
            "docker_e2e_compose_file": "not found", "jacoco_report_dir": "not detected",
            "jacoco_report_layout": "not detected", "jacoco_xml_reports": "0",
            "karate_tool_versions": "unresolved", "karate_app_profiles": "application defaults",
            "karate_maven_diagnostic": "not detected", "karate_app_profiles_candidates": "none",
            "karate_app_profiles_source": "CI: not detected; application defaults",
            "local_containers_default": "unset", "mutation_available": "no",
            "persisted_profile": "not generated", "repository_support_status": "supported",
            "resolved_code_java_home": "unresolved", "resolved_code_maven": "mvn",
            "resolved_karate_maven": "not detected", "run_command_configured": "no",
            "test_profile": "none", "verify_profile": "none",
            "resolved_karate_java_home": "unresolved", "resolved_karate_java_version": "",
            "code_java_home_recommendation": "", "resolved_code_java_version": "",
            "mutation_goal": "pitest:mutationCoverage", "code_java_error": ""
        }
    })
}

#[test]
fn compact_render_reports_status_and_next_steps() {
    let lines = render(&fixture(), true, None);
    let text = lines.join("\n");
    assert!(text.starts_with(":: makevn doctor"), "{text}");
    assert!(text.contains("Test JVMs: inspection unavailable"), "{text}");
    assert!(
        text.contains("Bind mounts: verification unavailable"),
        "{text}"
    );
    assert!(
        text.contains("Current makevn status: not initialized"),
        "{text}"
    );
    assert!(text.contains("next: makevn init"), "{text}");
    assert!(!text.contains("Resolved code JAVA_HOME"), "{text}");
}

#[test]
fn full_render_lists_every_repository_item_in_legacy_order() {
    let lines = render(&fixture(), false, None);
    let labels: Vec<&str> = lines
        .iter()
        .filter(|line| line.starts_with('\u{2502}'))
        .filter_map(|line| {
            let body = line
                .strip_prefix('\u{2502}')
                .expect("bar prefix")
                .trim_start();
            body.split_once(": ").map(|(label, _)| label)
        })
        .collect();
    let expected = [
        "Repo root",
        "Java Maven repo",
        "Maven base path",
        "Existing .makevn/",
        "Current makevn status",
        "Application runnable",
        "Build profile",
        "Checkstyle support",
        "Code .tool-versions",
        "Code Java version",
        "Code Maven version",
        "Compatible code JAVA_HOMEs",
        "Compile profile",
        "Configure Karate profiles",
        "crap4java analyzer",
        "Detected app health URL",
        "Detected coverage activation",
        "Detected coverage threshold",
        "Detected coverage-changes threshold",
        "Detected Maven cache",
        "Detected Maven CLI flags",
        "Detected Maven prop flags",
        "Detected workflow files",
        "Docker compose file",
        "Compose project scope",
        "Docker e2e compose file",
        "JaCoCo report dir",
        "JaCoCo report layout",
        "JaCoCo XML reports",
        "Karate .tool-versions",
        "Karate application profiles",
        "Karate Maven version",
        "Karate profiles candidates",
        "Karate profiles source",
        "LOCAL_CONTAINERS default",
        "Mutation testing (PIT)",
        "Persisted profile",
        "Repository support status",
        "Resolved code JAVA_HOME",
        "Resolved code Maven",
        "Resolved Karate Maven",
        "Run command configured",
        "Test profile",
        "Verify profile",
        "Resolved karate JAVA_HOME",
        "next",
    ];
    let start = labels
        .iter()
        .position(|label| *label == "Repo root")
        .expect("Repo root label");
    assert_eq!(&labels[start..], expected, "labels: {labels:?}");
}

#[test]
fn report_describes_detected_processes_and_mount_visibility() {
    let mut snapshot = fixture();
    snapshot["test_processes"] = json!({
        "status": "warning",
        "processes": [{"pid": "42", "checkout": "/work"}],
        "unattributed_test_jvms": 2
    });
    snapshot["docker_bind_mounts"] = json!({
        "status": "warning",
        "checks": [
            {"status": "visible"},
            {"status": "warning", "service": "db", "source": "/host", "target": "/data"},
            {"status": "error", "reason": "denied"}
        ]
    });
    let text = summary_lines(&snapshot).join("\n");
    assert!(text.contains("PID 42 in /work"));
    assert!(text.contains("2 could not be attributed"));
    assert!(text.contains("3 detected, 2 pending"));
    assert!(text.contains("db /host -> /data: inspection required"));
    assert!(text.contains("denied"));

    snapshot["test_processes"] = json!({"status": "clear"});
    snapshot["docker_bind_mounts"] = json!({"checks": []});
    let text = summary_lines(&snapshot).join("\n");
    assert!(text.contains("no competing test JVMs"));
    assert!(text.contains("Bind mounts: none detected"));
}

#[test]
fn recommendations_distinguish_initialization_and_setup_blockers() {
    let mut snapshot = fixture();
    assert!(init_recommendation_item(&snapshot).contains("force: false"));
    snapshot["suggested_next_step"] = json!({"next": "makevn init --force"});
    assert!(init_recommendation_item(&snapshot).contains("force: true"));

    snapshot["suggested_next_step"] = json!({"note": "note text", "optional": "optional text"});
    snapshot["repository_analysis"]["current_makevn_status"] = json!("initialized");
    assert!(init_recommendation_item(&snapshot).contains("already up to date"));
    snapshot["repository_analysis"]["current_makevn_status"] = json!("unsupported");
    assert!(init_recommendation_item(&snapshot).contains("unavailable"));

    snapshot["interactive_setup"]["questions"] = json!([{}]);
    let text = suggestions(&snapshot).join("\n");
    assert!(text.contains("answers_unresolved"));
    assert!(text.contains("note: note text"));
    assert!(text.contains("optional: optional text"));
    snapshot["interactive_setup"]["interactionBlockers"] = json!("configured blocker");
    assert!(suggestions(&snapshot)
        .join("\n")
        .contains("configured blocker"));
}

#[test]
fn native_report_validates_invocation_and_runs_compact_and_full() {
    let directory = BackendPhaseFiles::new().expect("temporary repository");
    let repo = directory.0.as_os_str();
    assert!(run(&[]).unwrap_err().contains("Missing repository"));
    assert!(run(&["doctor".into(), "--invalid".into(), repo.into()])
        .unwrap_err()
        .contains("Invalid native doctor invocation"));
    let mut args = vec!["doctor".into(), "--repo".into(), repo.into()];
    run(&args).expect("full report");
    args.push("--compact".into());
    run(&args).expect("compact report");
}

#[test]
fn doctor_progress_writes_completed_phases_and_preserves_output_errors() {
    let directory = BackendPhaseFiles::new().expect("phase directory");
    let detail = directory.0.join("detail");
    let mut progress = DoctorProgress {
        repo: directory.0.clone(),
        directory: Some(directory.0.clone()),
        detail: Some(detail.clone()),
        phase: None,
        compact: true,
    };
    progress.start("First").expect("first phase");
    assert_eq!(fs::read_to_string(&detail).unwrap(), "First\n");
    progress.start("Second").expect("second phase");
    progress.complete(2).expect("failed phase record");
    let phases = directory.read();
    assert_eq!(phases[0].title, "First");
    assert_eq!(phases[0].exit_code, 0);
    assert_eq!(phases[1].title, "Second");
    assert_eq!(phases[1].exit_code, 2);

    progress.detail = Some(directory.0.join("missing/detail"));
    assert!(progress.start("Broken output").is_err());
    progress.detail = None;
    progress.start("No detail file").expect("compact phase");
    progress.compact = false;
    progress.start("TTY phase").expect("full phase");
}

#[test]
fn impact_line_picks_deferred_or_inspection_by_env() {
    let repo = std::env::temp_dir().join(format!("makevn-cli-impact-{}", std::process::id()));
    std::fs::create_dir_all(&repo).expect("tmp repo");
    let line = impact_line(&repo, &repo).expect("deferred");
    assert!(
        line.contains("state generation deferred until init"),
        "{line}"
    );

    // The MCP inspection marker keeps the summary inspection-only.
    std::env::set_var("MAKEVN_MCP_INSPECTION", "1");
    std::fs::create_dir_all(repo.join(".makevn")).expect("tmp repo");
    let line = impact_line(&repo, &repo).expect("inspection line");
    assert!(line.contains("inspection only"), "{line}");
    std::env::remove_var("MAKEVN_MCP_INSPECTION");
}

fn reset_fixture_repo(name: &str) -> std::path::PathBuf {
    let repo = std::env::temp_dir().join(format!("makevn-reset-{name}-{}", std::process::id()));
    std::fs::create_dir_all(repo.join(".git")).expect("git root");
    std::fs::write(
        repo.join("pom.xml"),
        "<project><modelVersion>4.0.0</modelVersion></project>",
    )
    .expect("pom");
    std::fs::create_dir_all(repo.join(".makevn")).expect("state");
    std::fs::write(
        repo.join(".makevn/manifest"),
        format!("makevn_version={}\n", crate::doctor_core::MAKEVN_VERSION),
    )
    .expect("manifest");
    repo
}

/// An initialized fixture ready for the applied Compose modes: the setup
/// flow needs a profile.env, a state file and a config to update, and the
/// fixture POM keeps the initialization recommendation empty.
fn applied_fixture_repo(name: &str) -> std::path::PathBuf {
    let repo = reset_fixture_repo(name);
    std::fs::write(repo.join(".makevn/profile.env"), "").expect("profile");
    std::fs::write(repo.join(".makevn/state.json"), "{}").expect("state");
    std::fs::write(repo.join(".makevn/config"), "").expect("config");
    repo
}

#[test]
fn reset_config_guards_reject_out_of_order_invocations_without_writes() {
    let repo = reset_fixture_repo("guards");
    // A non-interactive run never resets.
    let error = super::reset_config(&repo, true).unwrap_err();
    assert!(
        error.contains("requires an interactive terminal"),
        "{error}"
    );
    // An uninitialized checkout refuses before touching files.
    let fresh = std::env::temp_dir().join(format!("makevn-reset-fresh-{}", std::process::id()));
    std::fs::create_dir_all(fresh.join(".git")).unwrap();
    std::fs::write(fresh.join("pom.xml"), "<project/>").unwrap();
    let error = super::reset_config_with_gate(&fresh, false, true).unwrap_err();
    assert!(
        error.contains("Initialize the repository with makevn init"),
        "{error}"
    );
    // An unsupported repository refuses with the legacy wording.
    let empty = std::env::temp_dir().join(format!("makevn-reset-empty-{}", std::process::id()));
    std::fs::create_dir_all(empty.join(".git")).unwrap();
    let error = super::reset_config_with_gate(&empty, false, true).unwrap_err();
    assert!(error.contains("No Maven project detected"), "{error}");
    std::fs::remove_dir_all(&repo).unwrap();
    std::fs::remove_dir_all(fresh).unwrap();
    std::fs::remove_dir_all(empty).unwrap();
}

#[test]
fn applied_compose_mode_prints_exactly_one_doctor_block() {
    let repo = applied_fixture_repo("single-block");
    let env_file = repo.join("shared.env");
    std::fs::write(&env_file, "KAFKA_PORT=61010\n").unwrap();

    // The applied env-file mode must end the invocation with a single
    // compact `:: makevn doctor` block, not a second full report (the
    // duplicate-report regression fixed in 19ef7b4).
    let mut out: Vec<u8> = Vec::new();
    let disposition = super::handle_setup_mode(
        &Ok(Some(crate::doctor_setup_cli::ComposeMode::EnvFile(
            String::from("shared.env"),
        ))),
        &repo,
    )
    .expect("applied mode");
    assert!(matches!(disposition, super::SetupDisposition::Consumed));
    super::compact_report_into(&repo, &mut out).expect("compact refresh");
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.matches(":: makevn doctor").count(), 1, "{text}");
    assert!(
        text.contains("Compose environment file: shared.env"),
        "{text}"
    );

    // A rejected mode exits 2 and leaves the settings untouched; the
    // production failure path prints only stderr guidance, no doctor block.
    let config = repo.join(".makevn/config");
    let before = std::fs::read(&config).unwrap();
    let disposition = super::handle_setup_mode(
        &Ok(Some(crate::doctor_setup_cli::ComposeMode::EnvFile(
            String::from("missing.env"),
        ))),
        &repo,
    )
    .expect("rejected mode");
    assert!(matches!(disposition, super::SetupDisposition::Exit(2)));
    assert_eq!(std::fs::read(&config).unwrap(), before);
    std::fs::remove_dir_all(&repo).ok();
}

#[test]
fn reset_config_backs_up_settings_then_restores_the_default_config() {
    let repo = reset_fixture_repo("backup");
    let config = repo.join(".makevn/config");
    std::fs::write(
        &config,
        "MAKEVN_RUN_CMD='custom'\nMAKEVN_APP_HEALTH_URL='http://localhost:9999/health'\n",
    )
    .unwrap();
    std::fs::write(
        repo.join(".makevn/profile.env"),
        "MAKEVN_PROFILE_CODE_JAVA_VERSION=21\n",
    )
    .unwrap();
    super::reset_config_with_gate(&repo, false, true).unwrap();
    let backups: Vec<_> = std::fs::read_dir(repo.join(".makevn"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().contains("config-backup."))
        .collect();
    assert_eq!(backups.len(), 1, "{backups:?}");
    let backed_up = std::fs::read_to_string(backups[0].join("config")).unwrap();
    assert!(backed_up.contains("MAKEVN_RUN_CMD='custom'"), "{backed_up}");
    let backed_profile = std::fs::read_to_string(backups[0].join("profile.env")).unwrap();
    assert!(backed_profile.contains("MAKEVN_PROFILE_CODE_JAVA_VERSION=21"));
    // The reset rewrote the default configuration and kept the manifest.
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        crate::doctor_core::DEFAULT_CONFIG
    );
    assert!(repo.join(".makevn/manifest").is_file());
    assert!(repo.join(".makevn/profile.env").is_file());
    std::fs::remove_dir_all(repo).unwrap();
}
