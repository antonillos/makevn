use super::*;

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
