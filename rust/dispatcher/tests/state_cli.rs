//! End-to-end state-command coverage against the real dispatcher binary in
//! an installed-runtimelike layout: bin/makevn resolves, the state commands
//! reach the native CLI marker with no Bash or Python backend available.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Installed(PathBuf);

impl Installed {
    fn layout(bin: &Path) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "makevn-state-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("libexec/makevn")).unwrap();
        // Avoid opening the executable for writing while parallel tests spawn.
        let executable = root.join("bin/makevn");
        if fs::hard_link(bin, &executable).is_err() {
            fs::copy(bin, &executable).unwrap();
        }
        // The dispatcher only requires backend.sh to exist when it falls back
        // to the Bash backend; state commands never read it.
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for entry in ["common.sh", "backend.sh"] {
            let source = manifest_dir.join("libexec/makevn").join(entry);
            if source.is_file() {
                fs::copy(&source, root.join("libexec/makevn").join(entry)).unwrap();
            } else {
                fs::write(root.join("libexec/makevn").join(entry), "").unwrap();
            }
        }
        Self(root)
    }

    fn makevn(&self) -> Command {
        let mut command = Command::new(self.0.join("bin/makevn"));
        command.env_remove("MAKEVN_INSTALL_ROOT");
        command.env("MAKEVN_VERSION", "test");
        command.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
        command
    }

    fn run(&self, repo: &Path, args: &[&str]) -> Output {
        let mut command = self.makevn();
        command
            .arg("--repo")
            .arg(repo)
            .args(args)
            .output()
            .expect("run the state command")
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn maven_repo(name: &str) -> PathBuf {
    let repo = std::env::temp_dir().join(format!(
        "makevn-state-cli-repo-{}-{}",
        std::process::id(),
        name
    ));
    let _ = fs::remove_dir_all(&repo);
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(
        repo.join("pom.xml"),
        "<project><modelVersion>4.0.0</modelVersion></project>",
    )
    .unwrap();
    repo
}

fn plain(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn error_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn init_report_matches_the_legacy_layout_on_a_fresh_repository() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    let repo = maven_repo("fresh");
    // Plain runs keep the legacy standalone heading, item order and the
    // dispatcher's completion footer.
    let output = installed.run(&repo, &["init"]);
    assert!(output.status.success(), "{}", plain(&output));
    let report = plain(&output);
    for expected in [
        ":: makevn init",
        "│ Test impact: deferred: run makevn doctor to select a compatible JDK",
        "Initialized makevn.",
        "│ created: .makevn/config",
        "│ created: .makevn/profile.env",
        "│ created: .makevn/logs/",
    ] {
        assert!(report.contains(expected), "{report:?} lacks {expected:?}");
    }
    assert!(
        report.starts_with(":: makevn init\n│ Test impact:"),
        "{report:?}"
    );
    assert!(
        report
            .lines()
            .any(|line| line.starts_with("[ok] ") && line.ends_with("s")),
        "{report:?}"
    );
    assert!(repo.join(".makevn/config").is_file());
    assert!(repo.join(".makevn/profile.env").is_file());
    assert!(repo.join(".makevn/logs").is_dir());
    assert!(repo.join(".makevn/state.json").is_file());
    assert!(repo.join(".makevn/manifest").is_file());
    // A repeat reports itself initialized without rewriting the config.
    let config = fs::read(repo.join(".makevn/config")).unwrap();
    let output = installed.run(&repo, &["init"]);
    assert!(output.status.success(), "{}", plain(&output));
    assert!(
        plain(&output).contains("Already initialized."),
        "{}",
        plain(&output)
    );
    assert_eq!(fs::read(repo.join(".makevn/config")).unwrap(), config);
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn dashboard_run_reports_items_through_the_detail_file_only() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    let repo = maven_repo("dashboard");
    let metadata = std::env::temp_dir().join(format!(
        "makevn-state-cli-meta-{}-dashboard",
        std::process::id()
    ));
    let detail = std::env::temp_dir().join(format!(
        "makevn-state-cli-detail-{}-dashboard",
        std::process::id()
    ));
    let output = installed
        .makevn()
        .arg("--repo")
        .arg(&repo)
        .arg("init")
        .env("MAKEVN_FRONTEND_STATE_METADATA_OUT", &metadata)
        .env("MAKEVN_BACKEND_DETAIL_OUT", &detail)
        .output()
        .expect("run the dashboard init");
    let stdout = plain(&output);
    assert!(
        !stdout.contains("makevn init"),
        "no duplicate title: {stdout:?}"
    );
    assert!(stdout.contains("Initialized makevn."), "{stdout:?}");
    // The detail file carries the items like the legacy detail contract, and
    // never the command title the dashboard already labels.
    let text = fs::read_to_string(&detail).unwrap_or_default();
    assert!(
        !text.contains("makevn init"),
        "dashboard runs label the command themselves: {text:?}"
    );
    assert!(
        text.contains("created:") && text.contains("Test impact:"),
        "stdout={stdout:?}; stderr={:?}; detail={:?}",
        error_text(&output),
        detail
    );
    fs::remove_file(&metadata).ok();
    fs::remove_file(&detail).ok();
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn init_dry_run_without_mutation_and_unknown_options_rejected() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    let repo = maven_repo("dry");
    let output = installed.run(&repo, &["init", "--dry-run"]);
    assert!(output.status.success(), "{}", plain(&output));
    assert!(
        plain(&output).contains("would create"),
        "{}",
        plain(&output)
    );
    assert!(!repo.join(".makevn").exists());
    let output = installed.run(&repo, &["init", "--bogus"]);
    assert!(!output.status.success());
    assert!(
        error_text(&output).contains("Unknown init option: --bogus"),
        "{}",
        error_text(&output)
    );
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn init_force_refreshes_manifest_without_touching_user_config() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    let repo = maven_repo("force");
    installed.run(&repo, &["init"]);
    fs::write(repo.join(".makevn/config"), "MAKEVN_RUN_CMD='custom'\n").unwrap();
    let output = installed.run(&repo, &["init", "--force"]);
    assert!(output.status.success(), "{}", plain(&output));
    assert_eq!(
        fs::read_to_string(repo.join(".makevn/config")).unwrap(),
        "MAKEVN_RUN_CMD='custom'\n"
    );
    assert!(fs::read_to_string(repo.join(".makevn/manifest"))
        .unwrap()
        .starts_with("makevn_version="),);
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn uninstall_removes_state_and_the_dry_run_keeps_it() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    let repo = maven_repo("uninstall");
    let output = installed.run(&repo, &["uninstall"]);
    assert!(!output.status.success());
    assert!(
        error_text(&output).starts_with("Error: makevn is not initialized in"),
        "{}",
        error_text(&output)
    );
    installed.run(&repo, &["init"]);
    let output = installed.run(&repo, &["uninstall", "--dry-run"]);
    assert!(output.status.success(), "{}", error_text(&output));
    assert!(repo.join(".makevn").exists());
    let output = installed.run(&repo, &["uninstall"]);
    assert!(output.status.success(), "{}", error_text(&output));
    assert!(
        plain(&output).contains("makevn removed from"),
        "{}",
        plain(&output)
    );
    assert!(!repo.join(".makevn").exists());
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn profile_refresh_rewrites_the_profile_and_lists_legacy_items() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    let repo = maven_repo("profile");
    installed.run(&repo, &["init"]);
    let output = installed.run(&repo, &["profile", "refresh"]);
    assert!(output.status.success(), "{}", error_text(&output));
    let stdout = plain(&output);
    assert!(stdout.contains("Profile refreshed."), "{stdout}");
    assert!(stdout.contains("profile: .makevn/profile.env"), "{stdout}");
    assert!(stdout.contains("cache source:"), "{stdout}");
    assert!(stdout.contains("workflows: none"), "{stdout}");
    let profile = fs::read_to_string(repo.join(".makevn/profile.env")).unwrap();
    assert!(
        profile.contains("MAKEVN_PROFILE_GENERATED_AT="),
        "{profile}"
    );
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn init_tolerates_the_dashboard_compact_option() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    let repo = maven_repo("compact-init");
    // backend.sh consumed --compact for state commands; the dispatcher
    // forwards it to the native handler only to drop it.
    let output = installed.run(&repo, &["init", "--compact"]);
    assert!(output.status.success(), "{}", error_text(&output));
    assert!(repo.join(".makevn/manifest").is_file());
    // Plain all-options order keeps the same contract.
    let output = installed.run(&repo, &["--compact", "init"]);
    assert!(output.status.success(), "{}", error_text(&output));
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn dashboard_failure_records_the_error_in_the_detail_file() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    // A repository without Maven signals dies like the legacy: plain runs
    // keep the stderr line and remove nothing, and dashboard runs add the
    // detail line plus the quick log path the summary surfaces.
    let repo = maven_repo("dashboard-failure");
    // Remove the Maven signals so the init rejection applies.
    fs::remove_file(repo.join("pom.xml")).unwrap();
    let metadata = std::env::temp_dir().join(format!(
        "makevn-state-cli-meta-{}-failure",
        std::process::id()
    ));
    let detail = std::env::temp_dir().join(format!(
        "makevn-state-cli-detail-{}-failure",
        std::process::id()
    ));
    let output = installed
        .makevn()
        .arg("--repo")
        .arg(&repo)
        .arg("init")
        .env("MAKEVN_FRONTEND", "rust")
        .env("MAKEVN_FRONTEND_OWNS_LOADER", "1")
        .env("MAKEVN_FRONTEND_STATE_METADATA_OUT", &metadata)
        .env("MAKEVN_BACKEND_DETAIL_OUT", &detail)
        .output()
        .expect("run the failing dashboard init");
    assert!(!output.status.success());
    assert!(!repo.join(".makevn").exists());
    let text = fs::read_to_string(&detail).unwrap_or_default();
    assert!(
        text.contains(
            "Error: Cannot initialize makevn: no Maven project detected. No local configuration was created or updated."
        ),
        "{text:?}"
    );
    fs::remove_file(&metadata).ok();
    fs::remove_file(&detail).ok();
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn non_maven_repositories_reject_init_like_the_legacy() {
    let installed = Installed::layout(Path::new(env!("CARGO_BIN_EXE_makevn")));
    let repo = maven_repo("unsupported");
    fs::remove_file(repo.join("pom.xml")).unwrap();
    let output = installed.run(&repo, &["init", "--dry-run"]);
    assert!(!output.status.success());
    assert!(
        error_text(&output).contains("no Maven project detected"),
        "{}",
        error_text(&output)
    );
    assert!(!repo.join(".makevn").exists());
    fs::remove_dir_all(&repo).ok();
}
