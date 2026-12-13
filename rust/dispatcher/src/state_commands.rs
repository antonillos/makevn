//! The native CLI state commands: init, refresh, uninstall and profile
//! refresh, ported from `commands/init.sh`, `commands/refresh.sh` and
//! `commands/profile.sh` without the Bash backend.
//!
//! The public contract stays compatible with the legacy flow: the
//! state-command metadata and detail files drive the dashboard the same
//! way, and the printed items keep the legacy labels and exit codes.
use crate::{accent_text, dim_text};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The legacy `makevn_die` for state commands exit path: under the
/// interactive loader the reason goes to the dashboard detail file, like
/// `makevn_die` does when the frontend owns the loader; other runs keep
/// the plain stderr line.
pub(crate) fn die(message: &str) -> ! {
    if std::env::var_os("MAKEVN_FRONTEND").as_deref() == Some(std::ffi::OsStr::new("rust"))
        && std::env::var_os("MAKEVN_FRONTEND_OWNS_LOADER").as_deref()
            == Some(std::ffi::OsStr::new("1"))
    {
        let detail = std::env::var_os("MAKEVN_BACKEND_DETAIL_OUT");
        if let Some(detail) = detail.and_then(|path| {
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()
        }) {
            let mut detail = detail;
            let _ =
                std::io::Write::write_all(&mut detail, format!("Error: {message}\n").as_bytes());
        }
    }
    eprintln!("Error: {message}");
    std::process::exit(1);
}

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    let [command, marker, repo, flags @ ..] = args else {
        return Err("Missing repository for native state command".into());
    };
    if marker != "--repo" {
        return Err("Invalid native state command invocation".into());
    }
    execute(command, Path::new(repo), flags)
}

fn execute(command: &OsStr, repo: &Path, flags: &[OsString]) -> Result<(), String> {
    match command.to_str() {
        Some("init") | Some("refresh") => {
            let (force, dry_run) = init_options(command, flags)?;
            init(repo, force, dry_run)
        }
        Some("uninstall") => {
            uninstall_options(flags)?;
            uninstall(repo, flags.iter().any(|arg| arg == "--dry-run"))
        }
        Some("profile") => profile_subcommand(repo, flags),
        _ => Err(String::from("Unsupported native state command")),
    }
}

/// The legacy uninstall option parser: only --dry-run is accepted.
fn uninstall_options(flags: &[OsString]) -> Result<(), String> {
    for arg in flags {
        if arg != "--dry-run" {
            return Err(format!(
                "Unknown uninstall option: {}",
                arg.to_string_lossy()
            ));
        }
    }
    Ok(())
}

fn profile_subcommand(repo: &Path, flags: &[OsString]) -> Result<(), String> {
    // The legacy dispatch rejects everything except the bare subcommand
    // before touching state, so typos and unsupported flags cannot write.
    if flags.len() != 1 || flags[0] != OsStr::new("refresh") {
        return Err(String::from("Usage: makevn profile refresh"));
    }
    profile_refresh(repo)
}

/// The legacy option parsers reject anything else before any write.
fn init_options(command: &OsStr, flags: &[OsString]) -> Result<(bool, bool), String> {
    let mut force = false;
    let mut dry_run = false;
    for arg in flags {
        match arg.to_str() {
            Some("--force") => force = true,
            Some("--dry-run") => dry_run = true,
            _ => {
                return Err(format!(
                    "Unknown {} option: {}",
                    command.to_string_lossy(),
                    arg.to_string_lossy()
                ))
            }
        }
    }
    if command == OsStr::new("refresh") {
        force = true;
    }
    Ok((force, dry_run))
}

/// The command intro mirrors the legacy `print_command_intro`: dashboard
/// runs already label the command, so nothing is written. A command body
/// header like the dry-run report keeps the legacy `makevn_print_header`
/// split: detail text in dashboard runs, the dim-accent line otherwise.
fn print_header(title: &str) {
    if std::env::var_os("MAKEVN_FRONTEND_STATE_METADATA_OUT").is_some() {
        if title.starts_with("makevn ") {
            return;
        }
        let Some(detail) = std::env::var_os("MAKEVN_BACKEND_DETAIL_OUT") else {
            return;
        };
        if let Ok(mut out) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(detail)
        {
            let _ = writeln!(out, "{title}");
        }
        return;
    }
    println!("{} {}", dim_text("::"), accent_text(title));
}

fn print_item(label: &str, value: &str) {
    if let Some(detail) = std::env::var_os("MAKEVN_BACKEND_DETAIL_OUT") {
        if let Ok(mut out) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(detail)
        {
            let _ = writeln!(out, "{label}: {value}");
        }
        return;
    }
    println!("{} {label}: {value}", dim_text("\u{2502}"));
}

/// A plain stdout line the legacy always prints, even in dashboard runs:
/// the loader captures and replays this stream like the bash output.
fn print_plain(text: &str) {
    println!("{text}");
}

fn print_dim_plain(text: &str) {
    println!("{}", dim_text(text));
}

fn init(repo: &Path, force: bool, dry_run: bool) -> Result<(), String> {
    print_header("makevn init");
    // The legacy order: the unambiguous Maven guard runs before the manifest
    // check, and an existing manifest short-circuits even a dry run.
    crate::doctor_core::init_requires_maven(repo)?;
    if !force && repo.join(".makevn/manifest").is_file() {
        return already_initialized(repo, dry_run);
    }
    if dry_run {
        return dry_run_report(repo);
    }
    crate::doctor_core::native_init(repo, force)?;
    publish_created_state(repo)
}

/// The legacy "Already initialized." early return; a dry run stops before
/// the impact refresh.
fn already_initialized(repo: &Path, dry_run: bool) -> Result<(), String> {
    print_dim_plain("Already initialized.");
    if !dry_run {
        refresh_impact_state(repo);
        print_static_impact_item(repo);
    }
    Ok(())
}

/// Create the legacy logs directory, refresh the derived state and print the
/// legacy "Initialized makevn." items after the state files exist.
fn publish_created_state(repo: &Path) -> Result<(), String> {
    fs::create_dir_all(repo.join(".makevn/logs")).map_err(|error| error.to_string())?;
    refresh_impact_state(repo);
    print_static_impact_item(repo);
    print_dim_plain("Initialized makevn.");
    // The legacy prints the static trio after "Initialized makevn." even on
    // --force runs where the files already existed.
    print_item("created", ".makevn/config");
    print_item("created", ".makevn/profile.env");
    print_item("created", ".makevn/logs/");
    Ok(())
}

/// The legacy dry-run plan: no mutation, only the would-create report.
fn dry_run_report(repo: &Path) -> Result<(), String> {
    crate::doctor_core::init_requires_maven(repo)?;
    let state = repo.join(".makevn");
    print_header("Dry run");
    print_item("repo root", &repo.display().to_string());
    print_item("would create", &state.to_string_lossy());
    print_item("would create", &state.join("config").to_string_lossy());
    print_item("would create", &state.join("profile.env").to_string_lossy());
    print_item("would create", &state.join("logs").to_string_lossy());
    Ok(())
}

/// The legacy makevn_refresh_impact for init: persist the generated state
/// without printing the summary (the init call passes the init mode).
fn refresh_impact_state(repo: &Path) {
    let Some(base) = crate::doctor_core::detect_maven_base_path(repo)
        .ok()
        .flatten()
    else {
        return;
    };
    let _ = crate::doctor_impact::generate_state(repo, &base);
}

/// The legacy makevn_init_static_impact "Test impact" item: deferred lines
/// keep the run successful like the legacy helper.
fn print_static_impact_item(repo: &Path) {
    let install_root = std::env::var_os("MAKEVN_INSTALL_ROOT");
    let item = static_impact_summary(repo, install_root)
        .unwrap_or_else(|| String::from("deferred: run makevn doctor to select a compatible JDK"));
    print_item("Test impact", &item);
}

/// The static-impact summary the legacy python helper reports; a None keeps
/// the legacy deferred wording. The Java facts calculation still runs in the
/// shipped helper until #334 ports change analysis into Rust.
pub(crate) fn static_impact_summary(repo: &Path, install_root: Option<OsString>) -> Option<String> {
    let diagnosis = crate::doctor_core::DoctorDiagnosis::collect(repo).ok()?;
    let base = impact_base(&diagnosis)?;
    let java_home = impact_java_home(&diagnosis)?;
    let install_root = install_root?;
    let output = progressive_impact_output(&install_root, repo, &base, &java_home)?;
    Some(impact_item_text(&output))
}

/// The Maven base the impact item needs; an unresolved base keeps the item
/// deferred.
fn impact_base(diagnosis: &crate::doctor_core::DoctorDiagnosis) -> Option<PathBuf> {
    let base = PathBuf::from(&diagnosis.maven_base_path);
    let has_components = base.components().next().is_some();
    has_components.then_some(base)
}

/// The code Java home honors the running diagnosis; an empty or unresolved
/// home keeps the item deferred.
fn impact_java_home(diagnosis: &crate::doctor_core::DoctorDiagnosis) -> Option<PathBuf> {
    let home = &diagnosis.java.code_java_home;
    if home.is_empty() || home == "unresolved" {
        return None;
    }
    Some(PathBuf::from(home))
}

/// Run the shipped init-summary helper; a failed launch keeps the item
/// deferred instead of failing the run.
fn progressive_impact_output(
    install_root: &OsStr,
    repo: &Path,
    base: &Path,
    java_home: &Path,
) -> Option<std::process::Output> {
    let java = java_home.join("bin/java");
    std::process::Command::new("python3")
        .arg(Path::new(install_root).join("libexec/makevn/common/progressive_impact.py"))
        .arg("init-summary")
        .arg(repo)
        .arg(base)
        .arg(java)
        .output()
        .ok()
}

/// The legacy item text: a successful helper prints its summary, a failed
/// one defers with its stderr, and an empty side keeps the item silent.
pub(crate) fn impact_item_text(output: &std::process::Output) -> String {
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if text.is_empty() {
            String::from("deferred: run makevn doctor to select a compatible JDK")
        } else {
            text
        }
    } else {
        let text = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if text.is_empty() {
            String::from("deferred: run makevn doctor to select a compatible JDK")
        } else {
            format!("deferred: {text}")
        }
    }
}

fn uninstall(repo: &Path, dry_run: bool) -> Result<(), String> {
    print_header("makevn uninstall");
    let manifest = repo.join(".makevn/manifest");
    if !manifest.is_file() {
        return Err(format!("makevn is not initialized in {}", repo.display()));
    }
    if dry_run {
        print_item("would remove", ".makevn/");
        return Ok(());
    }
    fs::remove_dir_all(repo.join(".makevn")).map_err(|error| error.to_string())?;
    print_plain(&crate::accent_text(&format!(
        "makevn removed from {}",
        repo.display()
    )));
    Ok(())
}

fn profile_refresh(repo: &Path) -> Result<(), String> {
    print_header("makevn profile refresh");
    let manifest = repo.join(".makevn/manifest");
    if !manifest.is_file() {
        return Err(format!(
            "makevn is not initialized in {}. Run 'makevn init' first.",
            repo.display()
        ));
    }
    let base = crate::doctor_core::detect_maven_base_path(repo)
        .ok()
        .flatten();
    crate::doctor_profile::refresh_profile(repo, base.as_deref())?;
    let application = crate::doctor_core::detected_profile_application(repo, base.as_deref());
    let detected = |name: &str| {
        application
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
            .unwrap_or_default()
    };
    print_plain(&crate::accent_text("Profile refreshed."));
    print_item("profile", ".makevn/profile.env");
    let cache = base
        .as_deref()
        .map(crate::doctor_profile::maven_cache_source)
        .unwrap_or("unresolved");
    print_item("cache source", cache);
    print_item(
        "Detected Karate app profiles",
        detected("KARATE_APP_PROFILES"),
    );
    print_item(
        "Karate profiles source",
        detected("KARATE_APP_PROFILES_SOURCE"),
    );
    print_item(
        "Karate profiles candidates",
        detected("KARATE_APP_PROFILES_CANDIDATES"),
    );
    print_item("workflows", &workflows_report(repo));
    let profile_path = repo.join(".makevn/profile.env");
    if !profile_path.is_file() {
        return Err(format!(
            "Profile refresh failed: {} was not created",
            profile_path.display()
        ));
    }
    Ok(())
}

/// The legacy MAKEVN_DETECTED_WORKFLOW_FILES wording: files on one line or
/// the literal 'none'.
fn workflows_report(repo: &Path) -> String {
    let files = crate::doctor_profile::workflow_files_sorted(repo);
    if files.is_empty() {
        return String::from("none");
    }
    files
        .iter()
        .filter_map(|path| path.strip_prefix(repo).ok())
        .map(|path| path.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}
