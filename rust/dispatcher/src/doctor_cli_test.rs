//! Tests for the native CLI doctor render parity.
use crate::doctor_cli::{impact_line, render};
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
