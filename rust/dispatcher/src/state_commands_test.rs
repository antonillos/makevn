use crate::state_commands::run;
use std::ffi::OsString;
use std::fs;
use std::path::Path;

fn maven_repo(name: &str) -> std::path::PathBuf {
    let repo = std::env::temp_dir().join(format!("makevn-state-{name}-{}", std::process::id()));
    fs::create_dir_all(repo.join(".git")).expect("git root");
    fs::write(
        repo.join("pom.xml"),
        "<project><modelVersion>4.0.0</modelVersion></project>",
    )
    .expect("pom");
    repo
}

fn args(command: &str, repo: &Path, flags: &[&str]) -> Vec<OsString> {
    let mut argv = vec![
        OsString::from(command),
        OsString::from("--repo"),
        OsString::from(repo.to_string_lossy().into_owned()),
    ];
    argv.extend(flags.iter().map(OsString::from));
    argv
}

#[test]
fn init_creates_the_legacy_files_then_reports_already_initialized() {
    let repo = maven_repo("init-basic");
    let outcome = run(&args("init", &repo, &[]));
    assert!(outcome.is_ok(), "{outcome:?}");
    assert!(repo.join(".makevn/config").is_file());
    assert!(repo.join(".makevn/profile.env").is_file());
    assert!(repo.join(".makevn/logs").is_dir());
    assert!(repo.join(".makevn/state.json").is_file());
    assert!(repo.join(".makevn/manifest").is_file());
    // Without force the repeat keeps every byte and reports itself done.
    let config = fs::read(repo.join(".makevn/config")).unwrap();
    let outcome = run(&args("init", &repo, &[]));
    assert!(outcome.is_ok(), "{outcome:?}");
    assert_eq!(fs::read(repo.join(".makevn/config")).unwrap(), config);
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn profile_refresh_reports_the_legacy_items() {
    let repo = maven_repo("profile-legacy");
    run(&args("init", &repo, &[])).expect("init");
    let outcome = run(&args("profile", &repo, &["refresh"]));
    assert!(outcome.is_ok(), "{outcome:?}");
    let profile = fs::read_to_string(repo.join(".makevn/profile.env")).unwrap();
    assert!(
        profile.contains("MAKEVN_PROFILE_GENERATED_AT="),
        "{profile}"
    );
    assert!(profile.contains("MAKEVN_PROFILE_"), "{profile}");
    // An uninitialized repository keeps the legacy wording exactly.
    let uninitialized = maven_repo("profile-uninitialized");
    let outcome = run(&args("profile", &uninitialized, &["refresh"]));
    assert_eq!(
        outcome.unwrap_err(),
        format!(
            "makevn is not initialized in {}. Run 'makevn init' first.",
            uninitialized.display()
        )
    );
    fs::remove_dir_all(&repo).ok();
    fs::remove_dir_all(&uninitialized).ok();
}

#[test]
fn uninstall_wording_matches_the_legacy() {
    let repo = maven_repo("uninstall-wording");
    let outcome = run(&args("uninstall", &repo, &[]));
    assert_eq!(
        outcome.unwrap_err(),
        format!("makevn is not initialized in {}", repo.display())
    );
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn init_dry_run_reports_without_any_mutation() {
    let repo = maven_repo("init-dry");
    let outcome = run(&args("init", &repo, &["--dry-run"]));
    assert!(outcome.is_ok(), "{outcome:?}");
    assert!(!repo.join(".makevn").exists());
    // The legacy short-circuit: an initialized repository reports itself
    // done even on a dry run, without the would-create plan.
    run(&args("init", &repo, &[])).expect("init");
    let outcome = run(&args("init", &repo, &["--dry-run"]));
    assert!(outcome.is_ok(), "{outcome:?}");
    // The dry run still rejects an unsupported repository like the legacy.
    let empty = std::env::temp_dir().join(format!("makevn-state-dry-empty-{}", std::process::id()));
    fs::create_dir_all(empty.join(".git")).unwrap();
    let outcome = run(&args("init", &empty, &["--dry-run"]));
    assert!(outcome.unwrap_err().contains("no Maven project detected"));
    assert!(!empty.join(".makevn").exists());
    fs::remove_dir_all(&repo).ok();
    fs::remove_dir_all(&empty).ok();
}

#[test]
fn refresh_regenerates_state_and_preserves_user_settings() {
    let repo = maven_repo("init-refresh");
    run(&args("init", &repo, &[])).expect("init");
    fs::write(repo.join(".makevn/config"), "MAKEVN_RUN_CMD='custom'\n").unwrap();
    let manifest = fs::read(repo.join(".makevn/manifest")).unwrap();
    let outcome = run(&args("refresh", &repo, &[]));
    assert!(outcome.is_ok(), "{outcome:?}");
    assert_eq!(
        fs::read_to_string(repo.join(".makevn/config")).unwrap(),
        "MAKEVN_RUN_CMD='custom'\n"
    );
    // The manifest is regenerated; its current-version line survives and the
    // manifest keeps its generated-at stamp (same-second reruns keep bytes).
    assert!(fs::read_to_string(repo.join(".makevn/manifest"))
        .unwrap()
        .contains(&format!(
            "makevn_version={}",
            crate::doctor_core::MAKEVN_VERSION
        )));
    assert!(manifest.starts_with(b"makevn_version="));
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn uninstall_requires_a_manifest_and_reports_the_dry_run() {
    let repo = maven_repo("uninstall");
    let outcome = run(&args("uninstall", &repo, &[]));
    assert!(outcome.unwrap_err().contains("makevn is not initialized"));
    let outcome = run(&args("uninstall", &repo, &["--dry-run"]));
    assert!(outcome.is_err(), "dry run without a manifest still fails");
    run(&args("init", &repo, &[])).expect("init");
    let outcome = run(&args("uninstall", &repo, &["--dry-run"]));
    assert!(outcome.is_ok(), "{outcome:?}");
    assert!(repo.join(".makevn").exists());
    let outcome = run(&args("uninstall", &repo, &[]));
    assert!(outcome.is_ok(), "{outcome:?}");
    assert!(!repo.join(".makevn").exists());
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn profile_refresh_rewrites_the_detected_profile() {
    let repo = maven_repo("profile-refresh");
    run(&args("init", &repo, &[])).expect("init");
    let profile = repo.join(".makevn/profile.env");
    fs::write(&profile, "MAKEVEN_STALE=1\n").unwrap();
    let outcome = run(&args("profile", &repo, &["refresh"]));
    assert!(outcome.is_ok(), "{outcome:?}");
    let text = fs::read_to_string(&profile).unwrap();
    assert!(text.contains("GENERATED_AT="), "{text}");
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn unknown_state_commands_and_flags_are_rejected() {
    let repo = maven_repo("unknown");
    assert!(run(&args("status", &repo, &[])).is_err());
    assert!(run(&args("profile", &repo, &[]))
        .unwrap_err()
        .contains("Usage: makevn profile refresh"));
    // Extra arguments after the subcommand die before any write, matching
    // cmd_profile_refresh.
    assert!(run(&args("profile", &repo, &["refresh", "--dry-run"]))
        .unwrap_err()
        .contains("Usage: makevn profile refresh"));
    assert!(!repo.join(".makevn").exists());
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn missing_or_misordered_invocations_fail_without_writes() {
    let repo = maven_repo("misordered");
    assert!(run(&[]).is_err());
    assert!(run(&[OsString::from("init"), OsString::from("repo")]).is_err());
    // The internal marker is rejected like any other malformed invocation.
    assert!(run(&[
        OsString::from("init"),
        OsString::from("--wrong"),
        OsString::from(&repo)
    ])
    .is_err());
    assert!(!repo.join(".makevn").exists());
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn uninstall_rejects_unknown_options_like_the_legacy() {
    let repo = maven_repo("uninstall-option");
    let outcome = run(&args("uninstall", &repo, &["--bogus"]));
    assert_eq!(
        outcome.unwrap_err(),
        "Unknown uninstall option: --bogus".to_owned()
    );
    assert!(!repo.join(".makevn").exists());
    fs::remove_dir_all(&repo).ok();
}

fn impact_process(status_code: i32, stdout: &str, stderr: &str) -> std::process::Output {
    std::process::Output {
        status: {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                std::process::ExitStatus::from_raw(status_code << 8)
            }
            #[cfg(windows)]
            {
                let _ = status_code;
                unreachable!("the fixture only runs on unix runners")
            }
        },
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
    }
}

#[test]
fn impact_item_text_matches_the_legacy_wording() {
    let deferred = "deferred: run makevn doctor to select a compatible JDK";
    // A successful helper prints its summary.
    assert_eq!(
        crate::state_commands::impact_item_text(&impact_process(0, "static map updated", "")),
        "static map updated"
    );
    // An empty stdout on success keeps the legacy deferred wording.
    assert_eq!(
        crate::state_commands::impact_item_text(&impact_process(0, "  \n", "")),
        deferred
    );
    // A failed helper defers with its stderr.
    assert_eq!(
        crate::state_commands::impact_item_text(&impact_process(1, "", "no python module\n")),
        "deferred: no python module"
    );
    // A failure without a reason keeps the legacy deferred wording too.
    assert_eq!(
        crate::state_commands::impact_item_text(&impact_process(1, "", "  ")),
        deferred
    );
}

#[test]
fn static_impact_summary_defers_without_context() {
    let repo = maven_repo("impact-deferred");
    // Without an install root the item keeps the run successful but silent
    // about details until doctor runs.
    assert_eq!(
        crate::state_commands::static_impact_summary(&repo, None),
        None
    );
    // A repository without Maven signals never reaches the helper either.
    let bare = std::env::temp_dir().join(format!("makevn-state-bare-{}", std::process::id()));
    fs::create_dir_all(bare.join(".git")).unwrap();
    assert_eq!(
        crate::state_commands::static_impact_summary(&bare, Some(OsString::from("/tmp"))),
        None
    );
    // An unresolved code Java home defers the item as well.
    // The maven fixture has no configured or resolvable Java home.
    assert_eq!(
        crate::state_commands::static_impact_summary(&repo, Some(OsString::from("/tmp"))),
        None
    );
    fs::remove_dir_all(&repo).ok();
    fs::remove_dir_all(&bare).ok();
}

#[test]
fn init_fails_when_the_logs_dir_is_occupied_by_a_file() {
    let repo = maven_repo("logs-file");
    run(&args("init", &repo, &[])).expect("first init");
    // Replace the logs directory with a regular file so create_dir_all
    // fails the way the legacy helper did.
    fs::remove_dir_all(repo.join(".makevn/logs")).unwrap();
    fs::write(repo.join(".makevn/logs"), "occupied").unwrap();
    let outcome = run(&args("init", &repo, &["--force"]));
    assert!(outcome.is_err(), "{outcome:?}");
    fs::remove_dir_all(&repo).ok();
}
