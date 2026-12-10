//! Tests for the native doctor CLI seam in the dispatcher root.
use super::*;

#[test]
fn doctor_invocation_parts_splits_and_defaults_without_repo() {
    let args: Vec<OsString> = vec![
        "doctor".into(),
        "--repo".into(),
        "/repo".into(),
        "--compact".into(),
    ];
    let (command, repo, rest) = doctor_invocation_parts(&args).expect("parts");
    assert_eq!(command, "doctor");
    assert_eq!(repo, "/repo");
    assert_eq!(rest, vec![OsString::from("--compact")]);
}

#[test]
fn doctor_invocation_parts_requires_a_repo_marker_and_value() {
    let without_marker: Vec<OsString> = vec!["doctor".into()];
    assert!(doctor_invocation_parts(&without_marker).is_none());
    let without_value: Vec<OsString> = vec!["doctor".into(), "--repo".into()];
    assert!(doctor_invocation_parts(&without_value).is_none());
}

#[test]
fn defer_doctor_to_backend_keeps_setup_flags_on_the_legacy_path() {
    let flags: Vec<OsString> = vec!["--reset-config".into()];
    assert!(defer_doctor_to_backend(&flags));
    let flags: Vec<OsString> = vec!["--compose-ports".into(), "{}".into()];
    assert!(defer_doctor_to_backend(&flags));
    let flags: Vec<OsString> = vec!["--compact".into()];
    assert!(!defer_doctor_to_backend(&flags));
}

#[test]
fn is_compact_flag_matches_only_the_literal_flag() {
    assert!(is_compact_flag(&OsString::from("--compact")));
    assert!(!is_compact_flag(&OsString::from("--compact=output")));
}

#[test]
fn native_doctor_run_renders_a_supported_repo() {
    let repo = std::env::temp_dir().join(format!("makevn-seam-{}", std::process::id()));
    std::fs::create_dir_all(&repo).expect("fixture");
    std::fs::write(
        repo.join("pom.xml"),
        "<project><modelVersion>4.0.0</modelVersion><groupId>x</groupId><artifactId>x</artifactId><version>1</version></project>",
    )
    .expect("pom");
    let invocation = BackendInvocation {
        args: vec![
            OsString::from("doctor"),
            OsString::from("--repo"),
            OsString::from(repo.to_string_lossy().into_owned()),
            OsString::from("--compact"),
        ],
        frontend_loader: false,
        tail: false,
        compact: true,
    };
    let run = native_doctor_run(&invocation, Duration::from_secs(1))
        .expect("native run")
        .expect("native doctor handled");
    assert_eq!(run.exit_code, 0);
    assert_eq!(run.summary.title, "makevn doctor");
}

#[test]
fn native_doctor_run_defers_setup_flags_to_the_backend() {
    let invocation = BackendInvocation {
        args: vec![
            OsString::from("doctor"),
            OsString::from("--repo"),
            OsString::from(".".to_owned()),
            OsString::from("--reset-config"),
        ],
        frontend_loader: false,
        tail: false,
        compact: false,
    };
    let deferred = native_doctor_run(&invocation, Duration::from_secs(1))
        .expect("native run");
    assert!(deferred.is_none());
}

#[test]
fn native_doctor_run_ignores_non_doctor_commands() {
    let invocation = BackendInvocation {
        args: vec![
            OsString::from("init"),
            OsString::from("--repo"),
            OsString::from(".".to_owned()),
        ],
        frontend_loader: false,
        tail: false,
        compact: false,
    };
    let ignored = native_doctor_run(&invocation, Duration::from_secs(1))
        .expect("native run");
    assert!(ignored.is_none());
}
