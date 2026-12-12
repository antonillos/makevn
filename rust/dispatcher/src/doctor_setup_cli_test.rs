use super::*;
use serde_json::json;

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn compose_mode_extracts_a_single_flag_with_value() {
    let mode = compose_mode(&args(&["--compose-env-file", "custom env"])).expect("env file mode");
    assert!(matches!(mode, Some(ComposeMode::EnvFile(value)) if value == "custom env"));

    let mode =
        compose_mode(&args(&["--compose-ports", r#"{"BOOT_PORT": 36511}"#])).expect("ports mode");
    match mode {
        Some(ComposeMode::Ports(ports)) => {
            assert_eq!(ports.get("BOOT_PORT"), Some(&json!(36511)));
        }
        other => panic!("ports mode expected: {other:?}"),
    }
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
fn compose_ports_reject_malformed_json_before_any_write() {
    assert!(compose_mode(&args(&["--compose-ports", "not-json"])).is_err());
    assert!(compose_mode(&args(&["--compose-ports", "[1,2]"])).is_err());
}
