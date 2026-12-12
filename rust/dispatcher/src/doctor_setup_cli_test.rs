use super::*;
use std::fs;

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn compose_mode_extracts_a_single_flag_with_value() {
    let mode = compose_mode(&args(&["--compose-env-file", "custom env"])).expect("env file mode");
    assert!(matches!(mode, Some(ComposeMode::EnvFile(value)) if value == "custom env"));

    let raw = r#"{"BOOT_PORT": 36511}"#;
    let mode = compose_mode(&args(&["--compose-ports", raw])).expect("ports mode");
    assert!(
        matches!(&mode, Some(ComposeMode::Ports(stored)) if stored == raw),
        "{mode:?}"
    );
}

#[test]
fn compose_mode_flags_stay_compatible_with_the_legacy_rules() {
    assert_eq!(
        compose_mode(&args(&["--compose-ports"])).expect_err("missing value"),
        "--compose-ports requires a value."
    );
    assert_eq!(
        compose_mode(&args(&["--compose-env-file", "--compact"])).expect_err("option as value"),
        "--compose-env-file requires a value."
    );
    assert_eq!(
        compose_mode(&args(&[
            "--compose-env-file",
            "a.env",
            "--compose-ports",
            "{}"
        ]))
        .expect_err("both flags"),
        "Use one Compose configuration option per doctor invocation."
    );
    assert_eq!(
        compose_mode(&args(&["--unknown"])).expect_err("unknown option"),
        "Unknown doctor option: --unknown"
    );
    assert!(compose_mode(&args(&["--compact", "--reset-config"])).is_ok());
}

#[test]
fn compose_ports_keeps_legacy_value_rules() {
    // Malformed and non-object proposals stay accepted by the parser and
    // rejected inside the setup flow with the setup wording.
    let mode = compose_mode(&args(&["--compose-ports", "not-json"])).expect("raw ports");
    assert!(matches!(mode, Some(ComposeMode::Ports(raw)) if raw == "not-json"));

    // The empty env-file value clears the selection, the legacy smoke path.
    let mode = compose_mode(&args(&["--compose-env-file", ""])).expect("empty env file");
    assert!(matches!(mode, Some(ComposeMode::EnvFile(value)) if value.is_empty()));
}

#[test]
fn parse_ports_reports_the_legacy_json_guidance() {
    assert!(parse_ports("not-json").is_err());
    assert!(parse_ports("[1,2]").is_err());
    // An empty object parses; the nonempty requirement is enforced later,
    // inside the shared setup core, like the legacy flow.
    assert!(parse_ports("{}").is_ok());
}

/// A supported initialized repository the flagged modes can act on.
fn setup_repo(name: &str) -> std::path::PathBuf {
    let repo = std::env::temp_dir().join(format!("makevn-setup-cli-{name}-{}", std::process::id()));
    fs::create_dir_all(repo.join(".git")).expect("git root");
    fs::create_dir_all(repo.join(".makevn")).expect("state dir");
    fs::write(
        repo.join(".makevn/manifest"),
        format!("makevn_version={}\n", crate::doctor_core::MAKEVN_VERSION),
    )
    .expect("manifest");
    fs::write(repo.join(".makevn/profile.env"), "").expect("profile");
    fs::write(repo.join(".makevn/state.json"), "{}").expect("state");
    fs::write(repo.join(".makevn/config"), "").expect("config");
    fs::write(
        repo.join("pom.xml"),
        "<project><dependencies><dependency><groupId>org.testcontainers</groupId><artifactId>testcontainers</artifactId></dependency></dependencies></project>\n",
    )
    .expect("pom");
    repo
}

#[test]
fn run_applies_the_env_file_selection_with_the_legacy_output() {
    let repo = setup_repo("env-run");
    fs::write(repo.join("custom.env"), "OTHER=1\n").expect("env");
    let exit = run(
        &repo,
        &ComposeMode::EnvFile(String::from("custom.env")),
    );
    assert_eq!(exit, 0);
    let config = fs::read_to_string(repo.join(".makevn/config")).unwrap();
    assert!(config.contains("MAKEVN_COMPOSE_ENV_FILE=custom.env"), "{config}");
    // An unknown selection keeps the config and reports exit 2.
    let before = fs::read(&repo.join(".makevn/config")).unwrap();
    let exit = run(
        &repo,
        &ComposeMode::EnvFile(String::from("missing.env")),
    );
    assert_eq!(exit, 2);
    assert_eq!(fs::read(&repo.join(".makevn/config")).unwrap(), before);
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn run_reports_the_legacy_exit_codes_for_invalid_and_stale() {
    let repo = setup_repo("codes");
    // An unparseable proposal reports the setup wording and exit 2.
    let exit = run(&repo, &ComposeMode::Ports(String::from("not-json")));
    assert_eq!(exit, 2);
    // The config was never created in the proposal's absent target.
    assert!(!repo.join(".env").exists());
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn mode_answers_parse_errors_use_the_setup_wording() {
    let error = mode_answers(&ComposeMode::Ports(String::from("[1]")))
        .expect_err("non-object");
    assert!(error.message().contains("compose_ports requires"), "{error:?}");
    let answers = mode_answers(&ComposeMode::Ports(String::from("{}")))
        .expect("empty object parses");
    assert_eq!(
        answers.get("compose_ports"),
        Some(&serde_json::json!({})),
        "{answers:?}"
    );
    let answers = mode_answers(&ComposeMode::EnvFile(String::new()))
        .expect("empty env file");
    assert_eq!(
        answers.get("compose_env_file"),
        Some(&serde_json::Value::String(String::new())),
    );
}

#[test]
fn collect_diagnosis_reports_unsupported_repositories_and_applies_modes() {
    let empty = std::env::temp_dir().join(format!("makevn-setup-cli-empty-{}", std::process::id()));
    fs::create_dir_all(empty.join(".git")).expect("git");
    // An unsupported repo's diagnosis still exists; the mode fails.
    assert!(collect_diagnosis(&empty).is_some());
    let exit = run(
        &empty,
        &ComposeMode::EnvFile(String::from("whatever.env")),
    );
    assert_eq!(exit, 2);
    fs::remove_dir_all(&empty).ok();
}

#[test]
fn report_outcome_prints_only_port_approvals() {
    assert_eq!(report_outcome(&doctor_setup::ApplyOutcome::Saved), 0);
    let outcome = doctor_setup::ApplyOutcome::PortsSaved {
        file: String::from("/worktree/.env"),
        ports: serde_json::json!({"KAFKA_PORT": 36520}),
    };
    assert_eq!(report_outcome(&outcome), 0);
}