//! The legacy `doctor --compose-env-file` and `doctor --compose-ports`
//! modes, ported from `commands/doctor.sh` and `common/doctor_setup.py`.
//!
//! Both flags validate through the shared setup core and leave every file
//! byte-for-byte unchanged on any rejected or conflicting input. Errors
//! print to stderr as `Doctor configuration unchanged: <reason>` and the
//! public doctor command exits 2, the code doctor.sh reports for both
//! invalid input and the setup helper's internal stale-token result.

use crate::doctor_core::DoctorDiagnosis;
use crate::doctor_setup::{self, SetupError, SetupSnapshot};
use serde_json::{Map, Value};
use std::ffi::OsString;

/// One parsed Compose configuration mode.
#[derive(Debug)]
pub(crate) enum ComposeMode {
    /// The selected shared environment file, empty to restore discovery.
    EnvFile(String),
    /// The raw ports proposal; parsed inside the setup flow so malformed
    /// JSON reports the setup wording, like the legacy json.loads site.
    Ports(String),
}

/// Parse the trailing doctor flags into one Compose setup mode.
///
/// Legacy rules preserved: each flag takes exactly one value that must not
/// look like an option, and both flags together are rejected.
pub(crate) fn compose_mode(args: &[OsString]) -> Result<Option<ComposeMode>, String> {
    let mut mode: Option<ComposeMode> = None;
    // None absent, Some pending: the legacy loop reads the value as the
    // next option-like token, so a trailing flag is an unknown option.
    let mut pending: Option<String> = None;
    for arg in args {
        let text = arg.to_string_lossy().into_owned();
        if let Some(parsed) = consume_pending(&mut pending, &text)? {
            mode = Some(parsed);
            continue;
        }
        start_flag(&text, &mode, &mut pending)?;
    }
    if let Some(flag) = pending {
        return Err(format!("{flag} requires a value."));
    }
    Ok(mode)
}

/// Consume the value token a pending flag expects; Some exits the loop with
/// the parsed mode, None keeps scanning.
fn consume_pending(
    pending: &mut Option<String>,
    text: &str,
) -> Result<Option<ComposeMode>, String> {
    let Some(flag) = pending.take() else {
        return Ok(None);
    };
    if text.starts_with("--") {
        return Err(format!("{flag} requires a value."));
    }
    Ok(Some(if flag == "--compose-env-file" {
        ComposeMode::EnvFile(text.to_owned())
    } else {
        ComposeMode::Ports(text.to_owned())
    }))
}

/// Classify one scanned token: start a flag, ignore global doctor flags,
/// or reject the unknown option.
fn start_flag(
    text: &str,
    mode: &Option<ComposeMode>,
    pending: &mut Option<String>,
) -> Result<(), String> {
    match text {
        "--compose-env-file" | "--compose-ports" => {
            if mode.is_some() {
                return Err(String::from(
                    "Use one Compose configuration option per doctor invocation.",
                ));
            }
            *pending = Some(text.to_owned());
        }
        "--compact" | "--reset-config" => {}
        other => return Err(format!("Unknown doctor option: {other}")),
    }
    Ok(())
}

/// Parse the ports proposal with the legacy json.loads failure text.
fn parse_ports(value: &str) -> Result<Map<String, Value>, String> {
    let parsed: Value = serde_json::from_str(value).map_err(|error| error.to_string())?;
    parsed.as_object().cloned().ok_or_else(|| {
        String::from(
            "compose_ports requires a nonempty object mapping environment names to host ports.",
        )
    })
}

/// Run one Compose setup mode against the passed worktree.
///
/// Returns the legacy exit code: 0 approved, 2 rejected, 3 stale token.
/// Every failure prints the legacy stderr guidance and changes no file.
pub(crate) fn run(repo: &std::path::Path, mode: &ComposeMode) -> i32 {
    let Some(diagnosis) = collect_diagnosis(repo) else {
        return 2;
    };
    let snapshot = SetupSnapshot::collect(repo, diagnosis.questions.clone());
    match apply_mode(mode, &diagnosis, &snapshot) {
        Ok(outcome) => report_outcome(&outcome),
        Err(error) => {
            if let Some(report) = error.port_report() {
                println!("Compose port result: {report}");
            }
            report(&error)
        }
    }
}

/// The fresh diagnosis the flagged modes validate against; failure prints
/// the legacy guidance and returns None for the caller's exit 2.
fn collect_diagnosis(repo: &std::path::Path) -> Option<DoctorDiagnosis> {
    match DoctorDiagnosis::collect(repo) {
        Ok(mut diagnosis) => {
            let (_, _) = diagnosis.interactive_setup();
            Some(diagnosis)
        }
        Err(message) => {
            eprintln!("Doctor configuration unchanged: {message}");
            None
        }
    }
}

/// Validate the answer through the shared setup core with the legacy
/// requirement order: the token comparison inside apply_answers runs
/// before answer validation.
fn apply_mode(
    mode: &ComposeMode,
    diagnosis: &DoctorDiagnosis,
    snapshot: &SetupSnapshot,
) -> Result<doctor_setup::ApplyOutcome, SetupError> {
    let answers = mode_answers(mode)?;
    let token = snapshot.token();
    doctor_setup::apply_answers(
        snapshot,
        if diagnosis.supported {
            doctor_setup::SUPPORTED
        } else {
            doctor_setup::UNSUPPORTED
        },
        &diagnosis.suggested_next,
        &token,
        &answers,
    )
}

/// The legacy stdout pair for an approved proposal: the human line and the
/// machine line the MCP layer parses into untrustedData.composePortResult.
fn report_outcome(outcome: &doctor_setup::ApplyOutcome) -> i32 {
    let doctor_setup::ApplyOutcome::PortsSaved { file, ports } = outcome else {
        return 0;
    };
    println!("Compose ports approved and saved to {file}.");
    let result = serde_json::json!({
        "status": "approved", "file": file, "ports": ports,
    });
    println!("Compose port result: {result}");
    0
}

/// The mode's answer keyed by its setting. Validation happens inside
/// apply_answers after the token check, matching the legacy order.
fn mode_answers(mode: &ComposeMode) -> Result<Map<String, Value>, SetupError> {
    let mut answers = Map::new();
    match mode {
        ComposeMode::EnvFile(value) => {
            answers.insert(
                String::from("compose_env_file"),
                Value::String(value.clone()),
            );
        }
        ComposeMode::Ports(raw) => {
            let parsed = parse_ports(raw).map_err(SetupError::Invalid)?;
            answers.insert(String::from("compose_ports"), Value::Object(parsed));
        }
    }
    Ok(answers)
}

fn report(error: &SetupError) -> i32 {
    eprintln!("Doctor configuration unchanged: {}", error.message());
    if error.is_stale() {
        3
    } else {
        2
    }
}

#[cfg(test)]
#[path = "doctor_setup_cli_test.rs"]
mod tests;
