//! The legacy `doctor --compose-env-file` and `doctor --compose-ports`
//! modes, ported from `commands/doctor.sh` and `common/doctor_setup.py`.
//!
//! Both flags validate through the shared setup core and leave every file
//! byte-for-byte unchanged on any rejected or conflicting input. Errors
//! print to stderr as `Doctor configuration unchanged: <reason>` with the
//! legacy exit codes: 0 on success, 2 on invalid input or rejected
//! proposals, and 3 when concurrent configuration changes invalidated the
//! setup token.

use crate::doctor_core::DoctorDiagnosis;
use crate::doctor_setup::{self, SetupError, SetupSnapshot};
use serde_json::{Map, Value};
use std::ffi::OsString;

/// One parsed Compose configuration mode.
#[derive(Debug)]
pub(crate) enum ComposeMode {
    /// The selected shared environment file, empty to restore discovery.
    EnvFile(String),
    /// The proposed environment-variable-to-host-port mapping.
    Ports(Map<String, Value>),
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
        if let Some(flag) = pending.take() {
            if text.starts_with("--") {
                return Err(format!("{flag} requires a value."));
            }
            mode = Some(if flag == "--compose-env-file" {
                ComposeMode::EnvFile(text)
            } else {
                ComposeMode::Ports(parse_ports(&text)?)
            });
            continue;
        }
        match text.as_str() {
            "--compose-env-file" | "--compose-ports" => {
                if mode.is_some() {
                    return Err(String::from(
                        "Use one Compose configuration option per doctor invocation.",
                    ));
                }
                pending = Some(text);
            }
            "--compact" | "--reset-config" => {}
            other => return Err(format!("Unknown doctor option: {other}")),
        }
    }
    if let Some(flag) = pending {
        return Err(format!("{flag} requires a value."));
    }
    Ok(mode)
}

fn parse_ports(value: &str) -> Result<Map<String, Value>, String> {
    // The guidance prefix is added once by the caller; the message here
    // stays the bare reason, like the legacy diagnostic.
    let parsed: Value =
        serde_json::from_str(value).map_err(|error| error.to_string())?;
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
    let mut diagnosis = match DoctorDiagnosis::collect(repo) {
        Ok(diagnosis) => diagnosis,
        Err(message) => {
            eprintln!("Doctor configuration unchanged: {message}");
            return 2;
        }
    };
    let (_, _) = diagnosis.interactive_setup();
    let snapshot = SetupSnapshot::collect(repo, diagnosis.questions.clone());
    let answers = match mode_answers(mode) {
        Ok(answers) => answers,
        Err(error) => return report(&error),
    };
    let token = snapshot.token();
    let outcome = doctor_setup::apply_answers(
        &snapshot,
        if diagnosis.supported {
            doctor_setup::SUPPORTED
        } else {
            doctor_setup::UNSUPPORTED
        },
        &diagnosis.suggested_next,
        &token,
        &answers,
    );
    match outcome {
        Ok(doctor_setup::ApplyOutcome::PortsSaved { file, ports }) => {
            println!("Compose ports approved and saved to {file}.");
            let result = serde_json::json!({
                "status": "approved", "file": file, "ports": ports,
            });
            println!("Compose port result: {result}");
            0
        }
        Ok(_) => 0,
        Err(error) => {
            if let Some(report) = error.port_report() {
                println!("Compose port result: {report}");
            }
            report(&error)
        }
    }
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
        ComposeMode::Ports(ports) => {
            answers.insert(
                String::from("compose_ports"),
                Value::Object(ports.clone()),
            );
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
