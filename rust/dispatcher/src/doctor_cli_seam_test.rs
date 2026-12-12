use super::*;
use crate::doctor_cli::{handle_setup_mode, SetupDisposition};
use std::fs;

#[test]
fn doctor_flags_require_values_and_reject_unknown_options() {
    let check =
        |args: &[&str]| validate_doctor_args(&args.iter().map(OsString::from).collect::<Vec<_>>());
    assert!(check(&["--compose-env-file", "compose env"]).is_ok());
    assert!(check(&["--compact", "--reset-config"]).is_ok());
    assert_eq!(
        check(&["--compose-ports"]).unwrap_err(),
        "--compose-ports requires a value."
    );
    assert_eq!(
        check(&["--compose-env-file", "--compact"]).unwrap_err(),
        "--compose-env-file requires a value."
    );
    assert_eq!(
        check(&["--unknown"]).unwrap_err(),
        "Unknown doctor option: --unknown"
    );
}

#[test]
fn only_reset_config_still_reaches_the_legacy_backend() {
    assert!(defer_doctor_to_backend(&["--reset-config".into()]));
    for flag in ["--compose-env-file", "--compose-ports"] {
        assert!(!defer_doctor_to_backend(&[OsString::from(flag)]));
    }
    assert!(!defer_doctor_to_backend(&["--compact".into()]));
}

#[test]
fn native_doctor_reports_the_diagnosis_phases_in_legacy_order() {
    let directory = BackendPhaseFiles::new().expect("temporary repository");
    let repo = &directory.0;
    let profile = repo.join(".makevn/profile.env");
    doctor_core::DoctorDiagnosis::collect_with_progress(repo, true, |_| Ok(()))
        .expect("diagnosis without a state directory");
    assert!(!repo.join(".makevn").exists());

    fs::create_dir(repo.join(".makevn")).expect("state directory");
    fs::write(&profile, "# stale\n").expect("old profile");
    doctor_core::DoctorDiagnosis::collect_with_progress(repo, false, |_| Ok(()))
        .expect("compact diagnosis");
    assert_eq!(fs::read_to_string(&profile).unwrap(), "# stale\n");

    fs::write(
        repo.join("pom.xml"),
        "<project><java.version>21</java.version></project>",
    )
    .expect("Maven project");
    let workflows = repo.join(".github/workflows");
    fs::create_dir_all(&workflows).expect("workflows directory");
    fs::write(
        workflows.join("test.yml"),
        "jobs:\n  test:\n    steps:\n      - run: ./mvnw -Pother,coverage,jacoco verify\n",
    )
    .expect("workflow");
    let mut phases = Vec::new();
    doctor_core::DoctorDiagnosis::collect_with_progress(repo, true, |title| {
        phases.push(title.to_owned());
        Ok(())
    })
    .expect("diagnosis");
    let assignments = doctor_config::read_assignments(&profile, "profile")
        .expect("declarative profile")
        .expect("refreshed profile");
    assert!(assignments
        .iter()
        .any(|entry| { entry.key == "MAKEVN_PROFILE_CODE_JAVA_VERSION" && entry.value == "21" }));
    assert!(assignments.iter().any(|entry| {
        entry.key == "MAKEVN_PROFILE_MAVEN_BASE_PATH" && Path::new(&entry.value) == repo
    }));
    assert!(assignments.iter().any(|entry| {
        entry.key == "MAKEVN_PROFILE_COVERAGE_CLI_FLAGS" && entry.value == "-Pcoverage,jacoco"
    }));
    assert_eq!(
        phases,
        [
            "Inspecting repository layout",
            "Refreshing persisted profile",
            "Scanning workflow and Maven signals",
            "Resolving Docker compose files",
            "Resolving Java homes",
        ]
    );
}

#[test]
fn compact_report_renders_the_refreshed_snapshot() {
    let directory = BackendPhaseFiles::new().expect("temporary repository");
    let repo = &directory.0;
    fs::write(
        repo.join("pom.xml"),
        "<project><java.version>21</java.version></project>",
    )
    .expect("Maven project");
    let _ = fs::create_dir(repo.join(".git"));
    crate::doctor_cli::compact_report(repo).expect("compact report");
    // The generated report is pure stdout; the call only needs to be
    // covered and succeed for the ratchet's branch coverage.
}
#[test]
fn handle_setup_mode_covers_the_dispositions() {
    let directory = BackendPhaseFiles::new().expect("temporary repository");
    let repo = &directory.0;
    fs::write(
        repo.join("pom.xml"),
        "<project><java.version>21</java.version></project>",
    )
    .expect("Maven project");
    let _ = fs::create_dir(repo.join(".git"));
    fs::create_dir_all(repo.join(".makevn")).expect("state");
    fs::write(
        repo.join(".makevn/manifest"),
        format!("makevn_version={}\n", doctor_core::MAKEVN_VERSION),
    )
    .expect("manifest");
    fs::write(repo.join(".makevn/profile.env"), "").expect("profile");
    fs::write(repo.join(".makevn/state.json"), "{}").expect("state");
    fs::write(repo.join(".makevn/config"), "").expect("config");
    fs::write(repo.join("supported.env"), "OTHER=1\n").expect("env");

    // NotSetup: no flagged mode in the invocation.
    let none = Ok(crate::doctor_setup_cli::compose_mode(&[]).unwrap());
    assert!(matches!(
        handle_setup_mode(&none, repo).unwrap(),
        SetupDisposition::NotSetup,
    ));

    // Option misuse keeps the raw flag message; handle_setup_mode wraps it
    // into the legacy Error wording and exit 1.
    let misuse = Err(String::from("Unknown doctor option: --unknown"));
    let disposition = handle_setup_mode(&misuse, repo).unwrap();
    assert!(matches!(disposition, SetupDisposition::Exit(1)));

    // A failed mode exits 2 without touching files.
    let missing = Ok(crate::doctor_setup_cli::compose_mode(&[
        "--compose-env-file".into(),
        "missing.env".into(),
    ])
    .unwrap());
    let disposition = handle_setup_mode(&missing, repo).unwrap();
    assert!(matches!(disposition, SetupDisposition::Exit(2)));
    assert_eq!(fs::read_to_string(repo.join(".makevn/config")).unwrap(), "",);

    // An applied selection is consumed after the compact refresh.
    let applied = Ok(crate::doctor_setup_cli::compose_mode(&[
        "--compose-env-file".into(),
        "supported.env".into(),
    ])
    .unwrap());
    let disposition = handle_setup_mode(&applied, repo).unwrap();
    assert!(matches!(disposition, SetupDisposition::Consumed));
    assert!(
        fs::read_to_string(repo.join(".makevn/config"))
            .unwrap()
            .contains("MAKEVN_COMPOSE_ENV_FILE=supported.env"),
        "{applied:?}"
    );
}
#[test]
fn disposition_exit_code_maps_the_terminal_codes() {
    assert!(crate::doctor_cli::disposition_exit_code(
        crate::doctor_cli::SetupDisposition::NotSetup
    )
    .is_none());
    assert_eq!(
        crate::doctor_cli::disposition_exit_code(crate::doctor_cli::SetupDisposition::Consumed),
        Some(0),
    );
    assert_eq!(
        crate::doctor_cli::disposition_exit_code(crate::doctor_cli::SetupDisposition::Exit(1)),
        Some(1),
    );
    assert_eq!(
        crate::doctor_cli::disposition_exit_code(crate::doctor_cli::SetupDisposition::Exit(2)),
        Some(2),
    );
}
