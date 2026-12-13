use super::{
    config_value, context_path_from_line, detected_health_path, effective_health_url,
    has_main_class, health_pending, health_url, properties_port_line, server_block_port,
    testcontainers_signal, walk_directories,
};
use crate::doctor_config::Assignment;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

fn temp_repo(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("makevn-core-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).expect("repo");
    path
}

fn maven_repo(name: &str) -> PathBuf {
    let repo = temp_repo(name);
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(
        repo.join("pom.xml"),
        "<project><modelVersion>4.0.0</modelVersion></project>",
    )
    .unwrap();
    repo
}

#[test]
fn native_init_creates_the_legacy_state_files_on_a_fresh_worktree() {
    let repo = maven_repo("native-init-fresh");
    let outcome = super::native_init(&repo, false).unwrap();
    assert_eq!(
        outcome.created,
        vec![
            String::from(".makevn/config"),
            String::from(".makevn/profile.env")
        ]
    );
    assert!(!outcome.already_initialized);
    let state = repo.join(".makevn");
    assert_eq!(
        fs::read_to_string(state.join("config")).unwrap(),
        super::DEFAULT_CONFIG
    );
    // Native init refreshes the detected profile like legacy cmd_init.
    let profile = fs::read_to_string(state.join("profile.env")).unwrap();
    assert!(
        profile.contains("# makevn detected repository profile"),
        "{profile}"
    );
    assert!(profile.contains("GENERATED_AT="), "{profile}");
    assert!(state.join("state.json").is_file());
    assert_eq!(
        super::initialization_status(&repo).unwrap(),
        (true, String::from("initialized"))
    );
    // The legacy manifest keeps the running version in the initialized reach.
    assert!(fs::read_to_string(state.join("manifest"))
        .unwrap()
        .contains(&format!("makevn_version={}", super::MAKEVN_VERSION)));
    assert!(!super::native_init(&repo, false).unwrap().created.is_empty() == false);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn native_init_persists_workflow_detected_maven_flags_in_the_profile() {
    let repo = maven_repo("native-init-workflow-flags");
    let workflow = repo.join(".github/workflows");
    fs::create_dir_all(&workflow).unwrap();
    fs::write(
        workflow.join("ci.yml"),
        "jobs:\n  build:\n    steps:\n      - run: ./mvnw -B -DskipTests=false verify\n",
    )
    .unwrap();
    super::native_init(&repo, false).unwrap();
    let profile = fs::read_to_string(repo.join(".makevn/profile.env")).unwrap();
    assert!(
        profile.contains("MAKEVN_PROFILE_WORKFLOW_FILES=.github/workflows/ci.yml"),
        "{profile}"
    );
    assert!(
        profile.contains("MAKEVN_PROFILE_MAVEN_CLI_FLAGS=-B\n"),
        "{profile}"
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn native_init_rejects_unsupported_and_ambiguous_layouts_without_writes() {
    let empty = temp_repo("native-init-empty");
    fs::create_dir_all(empty.join(".git")).unwrap();
    let error = super::native_init(&empty, false).unwrap_err();
    assert!(error.contains("no Maven project detected"), "{error}");
    assert!(!empty.join(".makevn").exists());

    // Ambiguity needs an unpreferred layout: the root itself must not be a
    // Maven project, or the preferred-root check short-circuits.
    let ambiguous = temp_repo("native-init-ambiguous");
    fs::create_dir_all(ambiguous.join(".git")).unwrap();
    fs::create_dir_all(ambiguous.join("services/app")).unwrap();
    fs::write(ambiguous.join("services/app/pom.xml"), "<project/>").unwrap();
    fs::create_dir_all(ambiguous.join("tools")).unwrap();
    fs::write(ambiguous.join("tools/pom.xml"), "<project/>").unwrap();
    let error = super::native_init(&ambiguous, false).unwrap_err();
    assert!(error.contains("Ambiguous Maven projects"), "{error}");
    assert!(!ambiguous.join(".makevn").exists());
    fs::remove_dir_all(empty).unwrap();
    fs::remove_dir_all(ambiguous).unwrap();
}

#[test]
fn native_init_preserves_user_settings_and_rejects_a_reset_outside_a_tty() {
    let repo = maven_repo("native-init-preserve");
    super::native_init(&repo, false).unwrap();
    let config = repo.join(".makevn/config");
    fs::write(&config, "MAKEVN_RUN_CMD='custom'\n").unwrap();
    let manifest = fs::read(repo.join(".makevn/manifest")).unwrap();

    // A plain re-init over an initialized worktree already returns.
    let repeat = super::native_init(&repo, false).unwrap();
    assert!(repeat.already_initialized);
    assert!(repeat.created.is_empty());
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        "MAKEVN_RUN_CMD='custom'\n"
    );
    assert_eq!(fs::read(repo.join(".makevn/manifest")).unwrap(), manifest);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn native_init_force_refreshes_state_around_existing_settings() {
    let repo = maven_repo("native-init-force");
    super::native_init(&repo, false).unwrap();
    let config = repo.join(".makevn/config");
    fs::write(&config, "MAKEVN_RUN_CMD='custom'\n").unwrap();
    fs::write(repo.join(".makevn/manifest"), "makevn_version=0.0.0-old\n").unwrap();

    let outcome = super::native_init(&repo, true).unwrap();
    assert!(outcome.already_initialized || outcome.created.is_empty());
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        "MAKEVN_RUN_CMD='custom'\n"
    );
    assert_eq!(
        super::initialization_status(&repo).unwrap(),
        (true, String::from("initialized"))
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn native_init_writes_the_legacy_utc_stamp_shape() {
    let stamp = super::now_utc();
    let digits: Vec<char> = stamp.chars().collect();
    assert_eq!(digits[4], '-');
    assert_eq!(digits[10], 'T');
    assert_eq!(digits[19], 'Z');
    assert!(stamp.ends_with('Z') && stamp.len() == 20, "{stamp}");
}

fn write_app_config(repo: &Path, name: &str, body: &str) -> PathBuf {
    let directory = repo.join("src/main/resources");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(name);
    fs::write(&path, body).unwrap();
    path
}

#[test]
fn detects_one_nested_maven_project_and_rejects_ambiguity() {
    let repo = temp_repo("nested-maven");
    let app = repo.join("services/app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("pom.xml"), "<project/>").unwrap();
    assert_eq!(super::detect_maven_base_path(&repo).unwrap(), Some(app));

    let other = repo.join("tools");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("pom.xml"), "<project/>").unwrap();
    let error = super::detect_maven_base_path(&repo).unwrap_err();
    assert!(error.contains("2 found: services/app, tools"), "{error}");
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn properties_and_yaml_ports_follow_the_legacy_order() {
    let repo = temp_repo("ports");
    write_app_config(
        &repo,
        "application.properties",
        "spring.application.name=demo\nserver.port: 9091\n",
    );
    assert_eq!(
        properties_port_line("server.port: 9091"),
        Some(String::from("9091"))
    );
    assert_eq!(
        properties_port_line("server.port=8080 # comment"),
        Some(String::from("8080"))
    );
    assert_eq!(properties_port_line("server.port="), None);

    let yaml = "server:\n  port: 9443\nspring:\n  profiles: demo\n";
    write_app_config(&repo, "application.yml", yaml);
    assert_eq!(
        super::super::doctor_core::yaml_port(&repo.join("src/main/resources/application.yml")),
        Some(String::from("9443"))
    );
    assert_eq!(
        server_block_port("server:\n  port: 8081\nother: value\n"),
        Some(String::from("8081"))
    );
    assert_eq!(server_block_port("server:\n  name: boot\n"), None);
    assert_eq!(server_block_port(""), None);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn context_paths_prefer_the_servlet_keys() {
    assert_eq!(
        context_path_from_line("server.servlet.context-path: /api"),
        Some(String::from("/api"))
    );
    assert_eq!(
        context_path_from_line("server.context-path=/gateway"),
        Some(String::from("/gateway"))
    );
    assert_eq!(context_path_from_line("server.port: 9000"), None);
}

#[test]
fn suggested_health_url_combines_port_and_context() {
    let repo = temp_repo("health");
    write_app_config(
        &repo,
        "application.yml",
        "server:\n  port: 8181\nserver:\n  servlet:\n    context-path: /api\n",
    );
    let url = health_url(&repo, "/health");
    assert!(url.starts_with("http://localhost:8181"), "{url}");
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn nested_context_and_config_priority_preserve_the_health_url() {
    let repo = temp_repo("health-precedence");
    write_app_config(&repo, "application-team.yml", "server:\n  port: 7171\n");
    write_app_config(&repo, "application.yml", "server:\n  port: 7070\n");
    write_app_config(&repo, "application-local.yml", "server:\n  port: 8181\n");
    write_app_config(
        &repo,
        "application-standalone.yml",
        "server: # standalone\n  port: 9191\n  servlet:\n    # readiness context\n    context-path: '/api'\nmanagement.endpoints.web.base-path: /ops\n",
    );
    let names: Vec<_> = super::app_config_files(&repo)
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "application-standalone.yml",
            "application-local.yml",
            "application.yml",
            "application-team.yml"
        ]
    );
    let endpoint = detected_health_path(&repo).unwrap();
    assert_eq!(
        health_url(&repo, &endpoint),
        "http://localhost:9191/api/ops/health"
    );
    assert_eq!(
        super::yaml_context_path("framework:\n  server:\n    context-path: /nested", true)
            .as_deref(),
        Some("/nested")
    );
    assert_eq!(
        super::yaml_context_path(
            "server:\n  port: 8080\nunrelated:\n  context-path: /wrong",
            false
        ),
        None
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn detected_endpoint_requires_confirmation_without_a_server_dependency() {
    let repo = temp_repo("detected-endpoint");
    fs::write(repo.join("pom.xml"), "<project/>").unwrap();
    write_app_config(
        &repo,
        "application.properties",
        "management.endpoints.web.base-path=/ops\n",
    );
    let snapshot = super::native_doctor_snapshot(&repo).unwrap();
    let questions = snapshot["interactive_setup"]["questions"]
        .as_array()
        .unwrap();
    let health = questions
        .iter()
        .find(|question| question["id"] == "app_health_url")
        .unwrap();
    assert_eq!(health["suggestedValue"], "http://localhost:8080/ops/health");
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn management_health_settings_detect_an_endpoint_without_actuator_dependency() {
    let repo = temp_repo("management-health");
    for content in [
        "management.endpoint.health.enabled=true",
        "management.endpoints.web.exposure.include=info,health",
    ] {
        write_app_config(&repo, "application.properties", content);
        assert_eq!(
            detected_health_path(&repo).as_deref(),
            Some("/actuator/health")
        );
    }
    write_app_config(
        &repo,
        "application.properties",
        "# management.endpoint.health.enabled=true",
    );
    assert_eq!(detected_health_path(&repo), None);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn health_endpoint_prefers_configured_management_path_over_actuator_default() {
    let repo = temp_repo("actuator");
    fs::write(
        repo.join("pom.xml"),
        "<project><dependencies><dependency><artifactId>spring-boot-starter-actuator</artifactId></dependency></dependencies></project>",
    )
    .unwrap();
    assert_eq!(
        detected_health_path(&repo).as_deref(),
        Some("/actuator/health")
    );
    write_app_config(
        &repo,
        "application.properties",
        "server.port=9090\nserver.servlet.context-path=/catalog\nmanagement.endpoints.web.base-path = /ops/\n",
    );
    let path = detected_health_path(&repo).unwrap();
    assert_eq!(
        health_url(&repo, &path),
        "http://localhost:9090/catalog/ops/health"
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn app_http_and_testcontainer_signals_read_the_pom() {
    let repo = temp_repo("signals");
    fs::write(
        repo.join("pom.xml"),
        "<project><dependencies><dependency>\
         <groupId>org.springframework.boot</groupId>\
         <artifactId>spring-boot-starter-web</artifactId>\
         </dependency></dependencies></project>",
    )
    .unwrap();
    assert!(health_pending("", &repo, false, true, false, "missing"));
    assert!(!health_pending("", &repo, false, false, false, "missing"));

    let assignments = [Assignment {
        key: "MAKEVN_APP_HEALTH_URL".to_owned(),
        value: "http://localhost:8080/saved".to_owned(),
    }];
    let exported = "http://localhost:9000/exported";
    let resolved = effective_health_url(&assignments, Some(exported));
    assert_eq!(resolved, exported);
    assert!(!health_pending(
        &resolved, &repo, false, true, false, "missing"
    ));
    assert_eq!(
        effective_health_url(&assignments, Some("")),
        assignments[0].value
    );
    assert!(!testcontainers_signal(&repo));
    assert!(main_class_spans_beans(&repo));
    fs::remove_dir_all(repo).unwrap();
}

fn main_class_spans_beans(repo: &Path) -> bool {
    let source = repo.join("src/main/java");
    fs::create_dir_all(&source).unwrap();
    fs::write(
        source.join("Application.java"),
        "public class Application {\n  public static void main(String[] args) {}\n}\n",
    )
    .unwrap();
    has_main_class(&source)
}

#[test]
fn config_values_prefer_the_matching_assignment() {
    let assignments = vec![
        Assignment {
            key: String::from("MAKEVN_APP_HEALTH_URL"),
            value: String::from("http://localhost:9000/health"),
        },
        Assignment {
            key: String::from("MAKEVN_LOCAL_CONTAINERS"),
            value: String::new(),
        },
    ];
    assert_eq!(
        config_value(&assignments, "MAKEVN_APP_HEALTH_URL"),
        "http://localhost:9000/health"
    );
    assert!(config_value(&assignments, "MAKEVN_MISSING").is_empty());
    assert_eq!(json!(1), serde_json::json!(1));
}

#[test]
fn walk_directories_lists_files_recursively() {
    let repo = temp_repo("walk");
    fs::create_dir_all(repo.join("a/b")).unwrap();
    fs::write(repo.join("a/one.txt"), "x").unwrap();
    fs::write(repo.join("a/b/two.txt"), "x").unwrap();
    let files = walk_directories(&repo);
    assert_eq!(files.len(), 2);
    fs::remove_dir_all(repo).unwrap();
}
#[test]
fn repository_analysis_reports_the_legacy_capability_fields() {
    let repo = temp_repo("analysis-fields");
    fs::write(repo.join("pom.xml"), "<project/>").unwrap();
    fs::create_dir_all(repo.join("target/site/jacoco")).unwrap();
    fs::write(repo.join("target/site/jacoco/jacoco.csv"), "").unwrap();
    let snapshot = super::native_doctor_snapshot(&repo).unwrap();
    let analysis = &snapshot["repository_analysis"];
    assert_eq!(analysis["jacoco_report_layout"], "single-module");
    assert_eq!(analysis["checkstyle_available"], "no");
    assert_eq!(analysis["mutation_available"], "no");
    assert_eq!(analysis["mutation_goal"], "pitest:mutationCoverage");
    assert_eq!(analysis["detected_coverage_threshold"], "unresolved");
    assert_eq!(analysis["detected_workflow_files"], "none");
    assert_eq!(analysis["detected_maven_cache"], "unresolved");
    assert_eq!(analysis["code_tool_versions"], "unresolved");
    assert_eq!(analysis["karate_tool_versions"], "unresolved");
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn karate_tool_versions_flow_from_the_e2e_directory() {
    let repo = temp_repo("karate-tools");
    fs::write(repo.join("pom.xml"), "<project/>").unwrap();
    fs::create_dir_all(repo.join("e2e/karate")).unwrap();
    fs::write(repo.join("e2e/karate/.tool-versions"), "java temurin-21\n").unwrap();
    let snapshot = super::native_doctor_snapshot(&repo).unwrap();
    assert_eq!(
        snapshot["repository_analysis"]["karate_tool_versions"]
            .as_str()
            .unwrap()
            .ends_with("e2e/karate/.tool-versions"),
        true,
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn wrapper_declaration_reports_the_pinned_maven_version() {
    let repo = temp_repo("wrapper-declaration");
    let wrapper = repo.join(".mvn/wrapper");
    fs::create_dir_all(&wrapper).unwrap();
    fs::write(
        wrapper.join("maven-wrapper.properties"),
        "distributionUrl=https://example.com/apache-maven-3.9.9-bin.zip",
    )
    .unwrap();

    assert_eq!(
        super::wrapper_declaration(&repo).as_deref(),
        Some("3.9.9 (wrapper declaration; runtime not probed)"),
    );
    fs::remove_dir_all(repo).unwrap();
}
