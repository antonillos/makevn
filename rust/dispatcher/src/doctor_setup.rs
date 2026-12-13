//! Structured doctor questions, the content-derived setup token, answer
//! validation, and answer application ported from
//! libexec/makevn/common/doctor_setup.py.
//!
//! CLI doctor, MCP doctor, and MCP doctor_configure share this core. The
//! setup token binds a set of questions to the exact bytes of the
//! worktree's .makevn/config at collect time, so any concurrent settings
//! change invalidates pending answers before they are applied.
//!
//! Token bytes must match doctor_setup.py: sha256 over
//! `json([resolved_repo, questions], sort_keys=True)` followed by NUL and
//! the raw config bytes. Python emits ensure-ASCII JSON with `", "` and
//! `": "` separators; the hand encoder below reproduces that byte range.

use crate::doctor_config::{update_settings, ConfigError};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Answer id -> managed .makevn/config environment variable.
pub(crate) const SETTINGS: &[(&str, &str)] = &[
    ("code_java_home", "MAKEVN_CODE_JAVA_HOME"),
    ("use_mvnd", "MAKEVN_USE_MVND"),
    ("boot_compose", "MAKEVN_COMPOSE_FILE"),
    ("e2e_compose", "MAKEVN_E2E_COMPOSE_FILE"),
    ("local_containers", "MAKEVN_LOCAL_CONTAINERS"),
    ("app_health_url", "MAKEVN_APP_HEALTH_URL"),
    ("karate_app_profiles", "MAKEVN_KARATE_APP_PROFILES"),
    ("compose_project_scope", "MAKEVN_COMPOSE_PROJECT_SCOPE"),
    ("compose_env_file", "MAKEVN_COMPOSE_ENV_FILE"),
    ("kafka_bootstrap_servers", "MAKEVN_KAFKA_BOOTSTRAP_SERVERS"),
];

pub(crate) fn setting_for(answer_id: &str) -> Option<&'static str> {
    SETTINGS
        .iter()
        .find(|(id, _)| *id == answer_id)
        .map(|(_, name)| *name)
}

/// The answer-presence requirements apply_answers enforces, in the legacy
/// wording the repository support status uses in the snapshot.
pub(crate) const SUPPORTED: &str = "supported";
pub(crate) const UNSUPPORTED: &str = "unsupported";

/// Exported answer settings excluding the compose-ports-only key.
fn answer_setting(answer_id: &str) -> Result<&'static str, SetupError> {
    setting_for(answer_id)
        .filter(|_| answer_id != "compose_ports")
        .ok_or_else(|| unknown_answer(answer_id))
}

fn unknown_answer(answer_id: &str) -> SetupError {
    SetupError::Invalid(format!(
        "Question {answer_id:?} is unknown or no longer pending; ask the updated questions."
    ))
}

#[derive(Debug)]
pub(crate) enum SetupError {
    /// Configuration or questions changed since the token was minted.
    Stale(String),
    Invalid(String),
    /// A rejected ports proposal: legacy guidance plus the machine report
    /// the CLI and MCP layers publish in Compose port result.
    RejectedPortProposal {
        message: String,
        report: Value,
    },
}

impl SetupError {
    pub(crate) fn message(&self) -> &str {
        match self {
            SetupError::Stale(message) | SetupError::Invalid(message) => message,
            SetupError::RejectedPortProposal { message, .. } => message,
        }
    }

    pub(crate) fn is_stale(&self) -> bool {
        matches!(self, SetupError::Stale(_))
    }

    /// The rejected-proposal machine report, when this error is one.
    pub(crate) fn port_report(&self) -> Option<&Value> {
        match self {
            SetupError::RejectedPortProposal { report, .. } => Some(report),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Question {
    pub(crate) id: String,
    pub(crate) prompt: String,
    pub(crate) kind: QuestionKind,
    pub(crate) options: Vec<OptionValue>,
    pub(crate) suggested: Option<OptionValue>,
}

impl Question {
    /// JSON shape used in the MCP interactive_setup schema and echoed by
    /// the legacy Python helper.
    pub(crate) fn to_value(&self) -> Value {
        let options: Vec<Value> = self
            .options
            .iter()
            .map(|option| match option {
                OptionValue::Boolean(flag) => Value::Bool(*flag),
                OptionValue::Text(text) => Value::String(text.clone()),
            })
            .collect();
        let suggested = self.suggested.as_ref().map(|value| match value {
            OptionValue::Boolean(flag) => Value::Bool(*flag),
            OptionValue::Text(text) => Value::String(text.clone()),
        });
        json!({
            "id": self.id,
            "prompt": self.prompt,
            "type": self.kind.as_str(),
            "options": options,
            "suggestedValue": suggested,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuestionKind {
    Choice,
    Boolean,
    String,
}

impl QuestionKind {
    fn as_str(self) -> &'static str {
        match self {
            QuestionKind::Choice => "choice",
            QuestionKind::Boolean => "boolean",
            QuestionKind::String => "string",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OptionValue {
    Boolean(bool),
    Text(String),
}

/// Doctor snapshot inputs that decide which questions are pending.
///
/// The legacy helper received these as positional CLI arguments; the port
/// passes them inline from the collected snapshot.
pub(crate) struct QuestionInputs<'a> {
    pub(crate) boot_compose_candidates: &'a str,
    pub(crate) e2e_compose_candidates: &'a str,
    pub(crate) suggested_health_url: &'a str,
    pub(crate) karate_profile_candidates: &'a str,
    pub(crate) local_containers_pending: bool,
    pub(crate) health_pending: bool,
    pub(crate) profiles_pending: bool,
    pub(crate) java_homes: &'a str,
    pub(crate) java_recommended: &'a str,
    pub(crate) java_details: &'a str,
    pub(crate) mvnd_pending: bool,
    pub(crate) mvnd_pin: &'a str,
    pub(crate) karate_profiles_status: &'a str,
    pub(crate) karate_profiles_value: &'a str,
}

fn push_question(
    questions: &mut Vec<Question>,
    id: &str,
    prompt: String,
    kind: QuestionKind,
    options: Vec<OptionValue>,
    suggested: Option<OptionValue>,
) {
    questions.push(Question {
        id: id.to_string(),
        prompt,
        kind,
        options,
        suggested,
    });
}

fn compose_questions(questions: &mut Vec<Question>, id: &str, label: &str, candidates: &str) {
    if candidates.is_empty() {
        return;
    }
    let options = candidates
        .lines()
        .map(|line| OptionValue::Text(line.to_string()))
        .chain([OptionValue::Text("none".to_string())])
        .collect();
    push_question(
        questions,
        id,
        format!("Which Docker Compose file should {label} use? Select a candidate, none, or an absolute path to an existing file."),
        QuestionKind::Choice,
        options,
        None,
    );
}

fn local_containers_question(questions: &mut Vec<Question>) {
    push_question(
        questions,
        "local_containers",
        "Use LOCAL_CONTAINERS=TRUE by default for tests?".to_string(),
        QuestionKind::Boolean,
        vec![OptionValue::Boolean(true), OptionValue::Boolean(false)],
        None,
    );
}

fn health_question(questions: &mut Vec<Question>, suggested: &str) {
    push_question(
        questions,
        "app_health_url",
        "What HTTP health URL should MakeVN use to check the locally started application? Confirm the suggested URL or enter the correct one. A suggested URL is unverified. You can also specify only the port or path to change.".to_string(),
        QuestionKind::String,
        Vec::new(),
        Some(OptionValue::Text(suggested.to_string())),
    );
}

fn profiles_question(questions: &mut Vec<Question>, inputs: &QuestionInputs<'_>) {
    let ambiguous = inputs.karate_profiles_status == "ambiguous";
    let mut prompt = format!(
        "Which literal comma-separated Spring profiles should the Karate application use? Detected candidates: {}",
        inputs.karate_profile_candidates
    );
    let mut options = Vec::new();
    if !ambiguous {
        options.push(OptionValue::Text("@auto".to_string()));
        prompt.push_str(" Choose @auto to keep automatic profile selection.");
    }
    let suggested = if !ambiguous && !inputs.karate_profiles_value.is_empty() {
        Some(OptionValue::Text(inputs.karate_profiles_value.to_string()))
    } else {
        None
    };
    push_question(
        questions,
        "karate_app_profiles",
        prompt,
        QuestionKind::String,
        options,
        suggested,
    );
}

fn java_question(questions: &mut Vec<Question>, inputs: &QuestionInputs<'_>) {
    if inputs.java_homes.is_empty() {
        return;
    }
    let options = inputs
        .java_homes
        .lines()
        .map(|line| OptionValue::Text(line.to_string()))
        .collect();
    push_question(
        questions,
        "code_java_home",
        format!(
            "Which compatible JDK should this repository use? The lowest compatible major is recommended.\n{}",
            inputs.java_details
        ),
        QuestionKind::Choice,
        options,
        Some(OptionValue::Text(inputs.java_recommended.to_string())),
    );
}

fn mvnd_question(questions: &mut Vec<Question>, inputs: &QuestionInputs<'_>) {
    if !inputs.mvnd_pending {
        return;
    }
    push_question(
        questions,
        "use_mvnd",
        format!(
            "Use Maven Daemon by default for MCP formatting and named tests in this worktree? Project Maven selection: {}. The daemon uses its bundled Maven. Project Enforcer rules still apply.",
            inputs.mvnd_pin
        ),
        QuestionKind::Boolean,
        vec![OptionValue::Boolean(true), OptionValue::Boolean(false)],
        None,
    );
}

/// Collect the pending questions in the legacy invocation order.
pub(crate) fn collect_questions(inputs: &QuestionInputs<'_>) -> Vec<Question> {
    let mut questions = Vec::new();
    compose_questions(
        &mut questions,
        "boot_compose",
        "boot tests",
        inputs.boot_compose_candidates,
    );
    compose_questions(
        &mut questions,
        "e2e_compose",
        "Karate E2E",
        inputs.e2e_compose_candidates,
    );
    if inputs.local_containers_pending {
        local_containers_question(&mut questions);
    }
    if inputs.health_pending {
        health_question(&mut questions, inputs.suggested_health_url);
    }
    if inputs.profiles_pending {
        profiles_question(&mut questions, inputs);
    }
    java_question(&mut questions, inputs);
    mvnd_question(&mut questions, inputs);
    questions
}

pub(crate) fn setup_token(repo: &Path, questions: &[Question], config: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"[");
    let resolved = fs::canonicalize(repo)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| repo.to_string_lossy().into_owned());
    write_python_string(&mut hash, &resolved);
    hash.update(b", [");
    for (index, question) in questions.iter().enumerate() {
        if index > 0 {
            hash.update(b", ");
        }
        write_python_object(&mut hash, question);
    }
    hash.update(b"]]");
    hash.update([0u8]);
    hash.update(config);
    hex_digest(&hash.finalize())
}

fn hex_digest(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Write the ensure-ASCII JSON encoding of a Rust string as Python's
/// json.dumps would: control characters and non-ASCII become \uXXXX.
pub(crate) fn write_python_string(hash: &mut Sha256, value: &str) {
    hash.update(b"\"");
    for unit in value.encode_utf16() {
        write_python_unit(hash, u32::from(unit));
    }
    hash.update(b"\"");
}

/// Write one UTF-16 unit exactly as Python's ensure-ASCII JSON escapes it.
fn write_python_unit(hash: &mut Sha256, unsigned: u32) {
    match unsigned {
        0x22 => hash.update(b"\\\""),
        0x5c => hash.update(b"\\\\"),
        0x0a => hash.update(b"\\n"),
        0x0d => hash.update(b"\\r"),
        0x09 => hash.update(b"\\t"),
        _ => escaped_python_unit(hash, unsigned),
    }
}

/// Write printable ASCII or the remaining Python JSON escapes.
fn escaped_python_unit(hash: &mut Sha256, unsigned: u32) {
    match unsigned {
        0x08 => hash.update(b"\\b"),
        0x0c => hash.update(b"\\f"),
        0x20..=0x7e => hash.update([unsigned as u8]),
        _ => hash.update(format!("\\u{unsigned:04x}").as_bytes()),
    }
}

/// Serialize one question in the sort_keys order: id, options, prompt,
/// suggestedValue, type.
fn write_python_object(hash: &mut Sha256, question: &Question) {
    hash.update(b"{");
    write_python_kv(hash, "id", |hash| write_python_string(hash, &question.id));
    write_python_options(hash, &question.options);
    write_python_kv(hash, "prompt", |hash| {
        write_python_string(hash, &question.prompt)
    });
    write_python_suggested(hash, question.suggested.as_ref());
    hash.update(b", ");
    let kind = question.kind.as_str().as_bytes();
    hash.update(b"\"type\": \"");
    hash.update(kind);
    hash.update(b"\"");
    hash.update(b"}");
}

/// Write the grouped options array with Python list separators.
fn write_python_options(hash: &mut Sha256, options: &[OptionValue]) {
    hash.update(b", \"options\": [");
    for (index, option) in options.iter().enumerate() {
        if index > 0 {
            hash.update(b", ");
        }
        write_python_option_value(hash, option);
    }
    hash.update(b"], ");
}

/// Write one option: JSON booleans stay booleans, text is JSON-encoded.
fn write_python_option_value(hash: &mut Sha256, option: &OptionValue) {
    match option {
        OptionValue::Boolean(flag) => {
            hash.update(if *flag { &b"true"[..] } else { &b"false"[..] });
        }
        OptionValue::Text(text) => write_python_string(hash, text),
    }
}

/// Write the suggestedValue member with Python's null for absence.
fn write_python_suggested(hash: &mut Sha256, suggested: Option<&OptionValue>) {
    hash.update(b", \"suggestedValue\": ");
    match suggested {
        Some(option) => write_python_option_value(hash, option),
        None => hash.update(b"null"),
    }
}

fn write_python_kv(hash: &mut Sha256, key: &str, write: impl FnOnce(&mut Sha256)) {
    hash.update(b"\"");
    hash.update(key.as_bytes());
    hash.update(b"\": ");
    write(hash);
}

/// Validate a health URL exactly as doctor_setup.py: a full-match
/// https?://[^\s]+ URL, here without a regex dependency.
pub(crate) fn valid_health_url(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    !rest.is_empty() && !rest.chars().any(|char| char.is_whitespace())
}

/// Validate comma-separated literal Spring profile names.
pub(crate) fn valid_profiles(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    value.split(',').all(|part| !part.is_empty())
        && value
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || matches!(char, '_' | '.' | '-' | ','))
}

/// Parse comma-separated Kafka bootstrap endpoints with the legacy regex
/// `(?:\[([a-fA-F0-9:.]+)\]|([a-zA-Z0-9_.-]+)):([0-9]{1,5})` and its
/// 1..=65535 port range.
pub(crate) fn parse_kafka_endpoints(value: &str) -> Result<Vec<(String, u16)>, SetupError> {
    let mut endpoints = Vec::new();
    for part in value.split(',') {
        let Some((host, port)) = parse_single_endpoint(part.trim()) else {
            return Err(SetupError::Invalid(
                "kafka_bootstrap_servers requires a comma-separated list of Kafka host:port endpoints".to_string(),
            ));
        };
        let Ok(number) = port.parse::<u16>() else {
            return Err(SetupError::Invalid(
                "kafka_bootstrap_servers requires a comma-separated list of Kafka host:port endpoints".to_string(),
            ));
        };
        if number == 0 {
            return Err(SetupError::Invalid(
                "kafka_bootstrap_servers requires a comma-separated list of Kafka host:port endpoints".to_string(),
            ));
        }
        endpoints.push((host, number));
    }
    if endpoints.len() > 8 {
        return Err(SetupError::Invalid(
            "kafka_bootstrap_servers allows at most eight endpoints".to_string(),
        ));
    }
    Ok(endpoints)
}

/// Match one host:port endpoint without a regex engine.
fn parse_single_endpoint(part: &str) -> Option<(String, String)> {
    let colon = part.rfind(':')?;
    let (host_part, port) = part.split_at(colon);
    Some((
        parse_endpoint_host(host_part)?,
        parse_endpoint_port(&port[1..])?,
    ))
}

/// Validate the endpoint port: 1..5 ASCII digits; 1..=65535 checked later.
fn parse_endpoint_port(port: &str) -> Option<String> {
    if port.is_empty() || !port.chars().all(|char| char.is_ascii_digit()) || port.len() > 5 {
        return None;
    }
    Some(port.to_string())
}

/// Validate the endpoint host: bracketed IPv6 or a bare hostname.
fn parse_endpoint_host(host_part: &str) -> Option<String> {
    if let Some(stripped) = host_part.strip_prefix('[') {
        return parse_ipv6_host(stripped);
    }
    if host_part.is_empty()
        || !host_part
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || matches!(char, '_' | '.' | '-'))
    {
        return None;
    }
    Some(host_part.to_string())
}

/// Validate a bracketed IPv6 literal without nested brackets or spaces.
fn parse_ipv6_host(stripped: &str) -> Option<String> {
    let bare = stripped.strip_suffix(']')?;
    if bare.is_empty()
        || !bare
            .chars()
            .all(|char| char.is_ascii_hexdigit() || char == ':' || char == '.')
    {
        return None;
    }
    Some(format!("[{bare}]"))
}

/// Validate a proposed compose environment-file answer resolved against the
/// worktree root.
pub(crate) fn validated_env_file(repo: &Path, value: &str) -> Result<String, SetupError> {
    if value.chars().any(|char| matches!(char, '\0' | '\r' | '\n')) {
        return Err(SetupError::Invalid(
            "compose_env_file requires a single-line path or an empty string.".to_string(),
        ));
    }
    if value.is_empty() {
        return Ok(value.to_string());
    }
    let path = repo.join(value);
    if path == repo.join(".makevn/config")
        || path
            .canonicalize()
            .ok()
            .zip(repo.join(".makevn/config").canonicalize().ok())
            .is_some_and(|(selected, config)| selected == config)
    {
        return Err(SetupError::Invalid(
            "Select a Compose environment file other than .makevn/config.".to_string(),
        ));
    }
    if !path.is_file() {
        return Err(SetupError::Invalid(format!(
            "Compose environment file {value:?} must be an existing file. Resolve relative paths from the worktree root."
        )));
    }
    Ok(value.to_string())
}

/// Validate explicit worktree-scoped preference answers.
fn explicit_worktree_setting(answer_id: &str, value: &str) -> Result<String, SetupError> {
    if answer_id == "compose_project_scope" {
        if value != "compose" && value != "worktree" {
            return Err(SetupError::Invalid(
                "compose_project_scope must be compose or worktree.".to_string(),
            ));
        }
        return Ok(value.to_string());
    }
    if value.chars().any(|char| matches!(char, '\0' | '\r' | '\n')) {
        return Err(SetupError::Invalid(
            "kafka_bootstrap_servers requires a single-line string.".to_string(),
        ));
    }
    if !value.is_empty() {
        parse_kafka_endpoints(value)?;
    }
    Ok(value.to_string())
}

/// Map validated answers onto managed setting names and persisted values.
///
/// Question-backed answers must still be pending; the three preference
/// answers may be saved at any time. Booleans persist TRUE/FALSE, health
pub(crate) fn answer_updates(
    repo: &Path,
    questions: &[Question],
    answers: &serde_json::Map<String, Value>,
) -> Result<Vec<(&'static str, String)>, SetupError> {
    if answers.is_empty() {
        return Err(SetupError::Invalid(
            "answers must be a nonempty object keyed by question id.".to_string(),
        ));
    }
    let mut updates = Vec::with_capacity(answers.len());
    for (answer_id, value) in answers {
        updates.push(persisted_answer(repo, questions, answer_id, value)?);
    }
    Ok(updates)
}

/// Map one validated answer onto its managed setting and persisted value.
///
/// compose_ports is submitted through its own flow and must never appear
/// beside ordinary answers.
fn persisted_answer(
    repo: &Path,
    questions: &[Question],
    answer_id: &str,
    value: &Value,
) -> Result<(&'static str, String), SetupError> {
    if answer_id == "compose_ports" {
        return Err(SetupError::Invalid(
            "Submit compose_ports separately from other doctor answers.".to_string(),
        ));
    }
    if answer_id == "compose_env_file" {
        return compose_env_file_update(repo, answer_id, value);
    }
    if matches!(
        answer_id,
        "compose_project_scope" | "kafka_bootstrap_servers"
    ) {
        return explicit_answer_update(answer_id, value);
    }
    let persisted = question_answer_update(questions, answer_id, value)?;
    Ok((answer_setting(answer_id)?, persisted))
}

/// Validate and persist a worktree-scoped preference answer.
fn explicit_answer_update(
    answer_id: &str,
    value: &Value,
) -> Result<(&'static str, String), SetupError> {
    let value = value
        .as_str()
        .ok_or_else(|| value_error(answer_id, "single-line string"))?;
    let value = explicit_worktree_setting(answer_id, value)?;
    Ok((setting_for(answer_id).unwrap(), value))
}

/// Validate one compose environment-file answer resolved against the repo.
fn compose_env_file_update(
    repo: &Path,
    answer_id: &str,
    value: &Value,
) -> Result<(&'static str, String), SetupError> {
    let value = value
        .as_str()
        .ok_or_else(|| value_error(answer_id, "single-line string"))?;
    let value = validated_env_file(repo, value)?;
    Ok((setting_for(answer_id).unwrap(), value))
}

/// Validate one answer that must still be a pending question.
fn question_answer_update(
    questions: &[Question],
    answer_id: &str,
    value: &Value,
) -> Result<String, SetupError> {
    let question = questions
        .iter()
        .find(|question| question.id == answer_id)
        .ok_or_else(|| unknown_answer(answer_id))?;
    match question.kind {
        QuestionKind::Boolean => boolean_answer_update(answer_id, value),
        QuestionKind::Choice => choice_answer_update(question, answer_id, value),
        QuestionKind::String => string_answer_update(question, answer_id, value),
    }
}

/// Persist a boolean answer: TRUE, FALSE for mvnd, or empty otherwise.
fn boolean_answer_update(answer_id: &str, value: &Value) -> Result<String, SetupError> {
    let Value::Bool(flag) = value else {
        return Err(SetupError::Invalid(format!(
            "{answer_id} requires a boolean answer."
        )));
    };
    if *flag {
        return Ok(String::from("TRUE"));
    }
    Ok(if answer_id == "use_mvnd" {
        String::from("FALSE")
    } else {
        String::new()
    })
}

/// Validate a choice answer against its offered options, allowing an
/// absolute existing Compose file when the question offers compose paths.
fn choice_answer_update(
    question: &Question,
    answer_id: &str,
    value: &Value,
) -> Result<String, SetupError> {
    let text = line_answer_text(answer_id, value)?.to_string();
    let offered = question
        .options
        .iter()
        .any(|option| option == &OptionValue::Text(text.clone()));
    if offered {
        return Ok(text);
    }
    if matches!(answer_id, "boot_compose" | "e2e_compose") {
        if Path::new(&text).is_absolute() && Path::new(&text).is_file() {
            return Ok(text);
        }
        return Err(SetupError::Invalid(format!(
            "{answer_id} requires an absolute path to an existing Compose file or none."
        )));
    }
    Err(SetupError::Invalid(format!(
        "{answer_id} must select a currently available option."
    )))
}

/// Validate a string answer: single line plus the per-answer content rule.
fn string_answer_update(
    question: &Question,
    answer_id: &str,
    value: &Value,
) -> Result<String, SetupError> {
    let text = line_answer_text(answer_id, value)?.to_string();
    let offered = question
        .options
        .iter()
        .any(|option| option == &OptionValue::Text(text.clone()));
    if answer_id == "app_health_url" && !valid_health_url(&text) {
        return Err(SetupError::Invalid(
            "Use an HTTP(S) health URL without whitespace.".to_string(),
        ));
    }
    if answer_id == "karate_app_profiles" && !offered && !valid_profiles(&text) {
        return Err(SetupError::Invalid(
            "Use a comma-separated list of literal Spring profile names.".to_string(),
        ));
    }
    Ok(text)
}

/// Require a single-line string payload for the answer.
fn line_answer_text<'a>(answer_id: &str, value: &'a Value) -> Result<&'a str, SetupError> {
    let text = value
        .as_str()
        .ok_or_else(|| value_error(answer_id, "single-line string"))?;
    if text.chars().any(|char| matches!(char, '\0' | '\n' | '\r')) {
        return Err(value_error(answer_id, "single-line string"));
    }
    Ok(text)
}

fn value_error(answer_id: &str, requirement: &str) -> SetupError {
    SetupError::Invalid(format!("{answer_id} requires a {requirement}."))
}

/// The current state of one worktree's doctor setup, captured as bytes.
pub(crate) struct SetupSnapshot {
    pub(crate) repo: PathBuf,
    pub(crate) questions: Vec<Question>,
    pub(crate) config: Option<Vec<u8>>,
    pub(crate) config_path: PathBuf,
    pub(crate) compose_env_file: String,
    pub(crate) boot_compose_file: String,
    pub(crate) e2e_compose_file: String,
}

impl SetupSnapshot {
    pub(crate) fn collect(repo: &Path, questions: Vec<Question>) -> SetupSnapshot {
        let config_path = repo.join(".makevn/config");
        let config = fs::read(&config_path).ok();
        let (assignments, compose_env_file) = config
            .as_deref()
            .and_then(|bytes| {
                let assignments = crate::doctor_config::parse_state_text(
                    &String::from_utf8_lossy(bytes),
                    "config",
                )
                .ok()?;
                let compose_env_file = assignments
                    .iter()
                    .filter(|entry| entry.key == "MAKEVN_COMPOSE_ENV_FILE")
                    .next_back()
                    .map(|entry| entry.value.clone());
                Some((assignments, compose_env_file))
            })
            .unwrap_or_else(|| (Vec::new(), None));
        let (boot_compose_file, e2e_compose_file) =
            crate::doctor_core::compose_snapshot_files(repo, &assignments);
        SetupSnapshot {
            repo: repo.to_path_buf(),
            questions,
            config,
            config_path,
            compose_env_file: compose_env_file.unwrap_or_default(),
            boot_compose_file,
            e2e_compose_file,
        }
    }

    pub(crate) fn token(&self) -> String {
        setup_token(
            &self.repo,
            &self.questions,
            self.config.as_deref().unwrap_or(b""),
        )
    }
}

/// Outcome of applying validated answers to the worktree configuration.
#[derive(Debug)]
pub(crate) enum ApplyOutcome {
    Saved,
    /// The approved ports proposal and the envelope the legacy CLI and MCP
    /// layers print: status, file, ports.
    PortsSaved {
        file: String,
        ports: Value,
    },
}

/// Validate the request token, then atomically apply the answers.
///
/// The requirements mirror doctor_setup.py apply_answers: a supported
/// repository, no pending initialization recommendation, both request and
/// snapshot tokens matching the freshly recomputed token, and a single
/// compose_ports answer submitted alone.
pub(crate) fn apply_answers(
    snapshot: &SetupSnapshot,
    repository_support_status: &str,
    suggested_next: &str,
    request_token: &str,
    answers: &serde_json::Map<String, Value>,
) -> Result<ApplyOutcome, SetupError> {
    if repository_support_status != "supported" {
        return Err(SetupError::Invalid(
            "No Maven project detected; configuration was not changed.".to_string(),
        ));
    }
    if !suggested_next.is_empty() {
        return Err(SetupError::Invalid(
            "Follow doctor's initialization recommendation before answering setup questions."
                .to_string(),
        ));
    }
    let token = snapshot.token();
    if request_token != token {
        return Err(SetupError::Stale(
            "Doctor configuration or questions changed; ask the updated questions before applying answers."
                .to_string(),
        ));
    }
    if answers.len() == 1 && answers.contains_key("compose_ports") {
        return apply_compose_ports(snapshot, &answers["compose_ports"]);
    }
    let updates = answer_updates(&snapshot.repo, &snapshot.questions, answers)?;
    save_answer_updates(snapshot, &updates)
}

fn save_answer_updates(
    snapshot: &SetupSnapshot,
    updates: &[(&str, String)],
) -> Result<ApplyOutcome, SetupError> {
    let original = snapshot.config.as_deref().ok_or_else(|| {
        SetupError::Stale(
            "Configuration was unavailable; run doctor and ask the updated questions.".to_string(),
        )
    })?;
    update_settings(&snapshot.config_path, updates, Some(original))
        .map_err(into_setup_error)
        .map(|()| ApplyOutcome::Saved)
}

fn into_setup_error(error: ConfigError) -> SetupError {
    if error.is_stale() {
        SetupError::Stale(
            "Configuration changed; run doctor and ask the updated questions.".to_string(),
        )
    } else {
        SetupError::Invalid(error.message())
    }
}

/// Apply a compose_ports answer after full validation of the proposal.
///
/// The port binding validation itself (resolved Compose models, host
/// availability) is delegated to the docker core during the doctor
/// integration layer; this entry point guards the configuration contract:
/// exactly the proposal object, a selecting env file, and the atomic
/// managed-block rewrite inside the existing config lock.
pub(crate) fn apply_compose_ports(
    snapshot: &SetupSnapshot,
    ports: &Value,
) -> Result<ApplyOutcome, SetupError> {
    let proposal = compose_ports_proposal(ports)?;
    let original_env = reject_conflicts(prepare_candidate(snapshot, proposal)?)?;
    // The whole transaction runs under the config lock, like the legacy
    // apply_compose_ports config_lock block: the drift check, the env
    // write, the first-time pin, and any recovery see a stable config,
    // so a concurrent edit cannot slip between check and write.
    let _lock = crate::doctor_config::hold_exclusive_lock(&snapshot.config_path)
        .map_err(|message| SetupError::Invalid(message))?;
    publish_env(snapshot, &original_env)?;
    pin_default_selection(snapshot, &original_env)?;
    Ok(ApplyOutcome::PortsSaved {
        file: original_env.path.display().to_string(),
        ports: Value::Object(proposal.clone()),
    })
}

/// The single atomic environment-file write, with the legacy env-file
/// race wording that differs from the config one.
fn publish_env(
    snapshot: &SetupSnapshot,
    original_env: &VerifiedCandidate,
) -> Result<(), SetupError> {
    // Called with the config lock held, like the legacy save_ports inside
    // config_lock: the config re-read cannot race a concurrent editor, and
    // the env file is written under its own file lock with the expectation
    // observed before the config could change.
    reject_config_drift(snapshot)?;
    crate::doctor_config::publish_env_bytes_locked(
        &original_env.path,
        original_env.content.as_bytes(),
        &original_env.original,
    )
    .map_err(|error| {
        if error.is_stale() {
            SetupError::Invalid(String::from(
                "The Compose environment file changed during validation. Submit the proposal again.",
            ))
        } else {
            into_setup_error(error)
        }
    })
}

/// The verified candidate with conflicting proposals rejected up front:
/// verification errors pass through with their machine report, and
/// nonempty conflict lists reject with the legacy report.
fn reject_conflicts(original_env: VerifiedCandidate) -> Result<VerifiedCandidate, SetupError> {
    match &original_env.verified {
        Err(error) => {
            let message = error.message().to_owned();
            let report = error.port_report().cloned();
            Err(match report {
                Some(report) => SetupError::RejectedPortProposal { message, report },
                None => SetupError::Invalid(message),
            })
        }
        Ok(conflicts) if conflicts.is_empty() => Ok(original_env),
        Ok(conflicts) => Err(rejected_proposal_error(conflicts)),
    }
}

/// The legacy rejected-report error: guidance plus the machine report.
fn rejected_proposal_error(conflicts: &[crate::compose_docker::Conflict]) -> SetupError {
    SetupError::RejectedPortProposal {
        message: conflicts
            .iter()
            .map(|conflict| conflict.reason.clone())
            .collect::<Vec<_>>()
            .join("; "),
        report: serde_json::json!({
            "status": "rejected",
            "conflicts": conflicts.iter().map(|c| c.report.clone()).collect::<Vec<_>>(),
        }),
    }
}

/// The legacy save_selection: a first-time proposal pins the default
/// `.env` selection in the config, and a failed pin rolls the env write
/// back so both files stay consistent.
fn pin_default_selection(
    snapshot: &SetupSnapshot,
    original_env: &VerifiedCandidate,
) -> Result<(), SetupError> {
    if !snapshot.compose_env_file.is_empty() {
        return Ok(());
    }
    match crate::doctor_config::update_settings_locked(
        &snapshot.config_path,
        &[("MAKEVN_COMPOSE_ENV_FILE", String::from(".env"))],
        snapshot.config.as_deref().unwrap_or_default(),
    ) {
        Ok(()) => Ok(()),
        Err(error) => {
            restore_env_bytes(original_env)?;
            // The legacy pin branch reports the ports-context staleness.
            Err(if error.is_stale() {
                SetupError::Stale(String::from(
                    "Configuration changed; run doctor and submit the proposal again.",
                ))
            } else {
                into_setup_error(error)
            })
        }
    }
}

/// The staged candidate: the rewritten environment text verified by the
/// full Docker chain before the caller publishes it.
struct VerifiedCandidate {
    path: std::path::PathBuf,
    content: String,
    original: Vec<u8>,
    /// Whether the target environment file existed before the proposal.
    originally_absent: bool,
    verified: Result<Vec<crate::compose_docker::Conflict>, SetupError>,
}

/// Build the candidate environment text, stage it next to the target, run
/// the verification chain over it, and always remove the staged file.
fn prepare_candidate(
    snapshot: &SetupSnapshot,
    proposal: &serde_json::Map<String, Value>,
) -> Result<VerifiedCandidate, SetupError> {
    let path = compose_env_file_path(snapshot)?;
    let (original, content, originally_absent) = compose_ports_content(&path, proposal)?;
    let stacks = crate::compose_docker::stack_files_for(
        &snapshot.boot_compose_file,
        &snapshot.e2e_compose_file,
    );
    let candidate = stage_candidate(&path, &content)?;
    let verified = crate::compose_docker::verify_chain(
        &snapshot.repo,
        &stacks,
        candidate.path(),
        &validated_ports(proposal),
        content.as_bytes(),
    )
    .map_err(SetupError::Invalid);
    Ok(VerifiedCandidate {
        path,
        content,
        original,
        originally_absent,
        verified,
    })
}

fn compose_ports_content(
    path: &Path,
    proposal: &serde_json::Map<String, Value>,
) -> Result<(Vec<u8>, String, bool), SetupError> {
    let originally_absent = !path.exists();
    let original = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(SetupError::Invalid(error.to_string())),
    };
    let text = std::str::from_utf8(&original).map_err(|error| {
        SetupError::Invalid(format!(
            "Invalid UTF-8 in Compose environment file: {error}"
        ))
    })?;
    let content = compose_ports_file_text(text, proposal)?;
    Ok((original, content, originally_absent))
}

/// Write the candidate scratch file beside the target environment file.
fn stage_candidate(
    path: &Path,
    content: &str,
) -> Result<crate::doctor_config::StagedFile, SetupError> {
    let mut candidate = crate::doctor_config::staged_file(path).map_err(into_setup_error)?;
    crate::doctor_config::write_staged(&mut candidate, content.as_bytes(), 0o600)
        .map_err(SetupError::Invalid)?;
    Ok(candidate)
}

fn compose_ports_proposal(ports: &Value) -> Result<&serde_json::Map<String, Value>, SetupError> {
    let proposal = ports.as_object().ok_or_else(|| {
        SetupError::Invalid(
            "compose_ports requires a nonempty object mapping environment names to host ports."
                .to_string(),
        )
    })?;
    if proposal.is_empty() {
        return Err(SetupError::Invalid(
            "compose_ports requires a nonempty object mapping environment names to host ports."
                .to_string(),
        ));
    }
    for (name, value) in proposal {
        proposed_port(name, value)?;
        if std::env::var_os(name).is_some() {
            return Err(SetupError::Invalid(format!(
                "{name} is exported in the current environment and would override the environment file."
            )));
        }
    }
    Ok(proposal)
}

/// The proposal as validated integer ports for the Docker chain.
fn validated_ports(
    proposal: &serde_json::Map<String, Value>,
) -> std::collections::BTreeMap<String, u16> {
    proposal
        .iter()
        .map(|(name, value)| {
            let port = u16::try_from(value.as_u64().expect("validated integer ports"))
                .expect("validated port range");
            (name.clone(), port)
        })
        .collect()
}

/// The legacy staleness gate before the env-file write: the config bytes
/// must still match the snapshot's; otherwise the proposal is rejected with
/// the stale-token wording and no file changes.
fn reject_config_drift(snapshot: &SetupSnapshot) -> Result<(), SetupError> {
    let current = std::fs::read(&snapshot.config_path).ok();
    if current.as_deref() != snapshot.config.as_deref() {
        return Err(SetupError::Stale(
            "Doctor configuration or questions changed; ask the updated questions before applying answers."
                .to_string(),
        ));
    }
    Ok(())
}

/// The legacy recovery for a failed selection pin: restore the exact
/// original environment-file state, removing a first-time file entirely.
fn restore_env_bytes(original_env: &VerifiedCandidate) -> Result<(), SetupError> {
    if original_env.originally_absent {
        // The legacy guard: only remove the file we wrote, leaving a file a
        // concurrent writer has already replaced; failures propagate.
        if std::fs::read(&original_env.path)
            .is_ok_and(|current| current == original_env.content.as_bytes())
        {
            std::fs::remove_file(&original_env.path)
                .map_err(|error| SetupError::Invalid(error.to_string()))?;
        }
        return Ok(());
    }
    if std::fs::read(&original_env.path)
        .is_ok_and(|current| current != original_env.content.as_bytes())
    {
        // The file already moved past the written content; nothing to undo.
        return Ok(());
    }
    crate::doctor_config::publish_env_bytes_locked(
        &original_env.path,
        &original_env.original,
        &original_env.content.as_bytes(),
    )
    .map_err(|error| {
        if error.is_stale() {
            SetupError::Invalid(String::from(
                "The Compose environment file changed during validation. Submit the proposal again.",
            ))
        } else {
            into_setup_error(error)
        }
    })
}

/// The environment file the proposal writes, mirroring the legacy guard
/// chain: a configured selection or `.env`, never the config itself, and
/// always a regular in-worktree file.
fn compose_env_file_path(snapshot: &SetupSnapshot) -> Result<std::path::PathBuf, SetupError> {
    let relative = if snapshot.compose_env_file.is_empty() {
        String::from(".env")
    } else {
        snapshot.compose_env_file.clone()
    };
    let path = snapshot.repo.join(&relative);
    if path == snapshot.config_path
        || (path
            .canonicalize()
            .ok()
            .zip(snapshot.config_path.canonicalize().ok())
            .is_some_and(|(selected, config)| selected == config))
    {
        return Err(SetupError::Invalid(
            "Select a Compose environment file other than .makevn/config.".to_string(),
        ));
    }
    if path.is_symlink() || (path.exists() && !path.is_file()) {
        return Err(SetupError::Invalid(
            "The Compose environment file must be a regular file in this worktree.".to_string(),
        ));
    }
    Ok(path)
}

fn valid_port_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphabetic() || first == '_')
        && chars.all(|char| char.is_ascii_alphanumeric() || char == '_')
}

fn proposed_port(name: &str, value: &Value) -> Result<u64, SetupError> {
    value
        .as_u64()
        .filter(|port| valid_port_name(name) && (1..=65535).contains(port))
        .ok_or_else(|| {
            SetupError::Invalid(format!(
                "Invalid Compose port proposal for {name:?}; use an environment name and an integer from 1 to 65535."
            ))
        })
}

/// Rebuild the managed port block and synchronize assignments elsewhere in
/// the environment file (the legacy `file_with_ports`).
pub(crate) fn compose_ports_file_text(
    original: &str,
    ports: &serde_json::Map<String, Value>,
) -> Result<String, SetupError> {
    let (body, mut managed) = read_port_block(original)?;
    for (name, value) in ports {
        let port = proposed_port(name, value)?;
        managed.insert(name.clone(), port.to_string());
    }
    let body = rewrite_dotenv_ports(&body, &managed);
    let mut output = format!("{PORT_BLOCK_HEADER}\n");
    for (key, value) in &managed {
        output.push_str(key);
        output.push('=');
        output.push_str(value);
        output.push('\n');
    }
    output.push_str(PORT_BLOCK_FOOTER);
    output.push('\n');
    output.push_str(&body);
    Ok(output)
}

pub(crate) const PORT_BLOCK_HEADER: &str = "# BEGIN MAKEVN COMPOSE PORTS";
pub(crate) const PORT_BLOCK_FOOTER: &str = "# END MAKEVN COMPOSE PORTS";

/// The managed `NAME=port` block span, plus the bytes outside it.
pub(crate) fn read_port_block(
    original: &str,
) -> Result<(String, BTreeMap<String, String>), SetupError> {
    static BLOCK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?m)^# BEGIN MAKEVN COMPOSE PORTS\r?\n",
            r"((?:[A-Za-z_][A-Za-z0-9_]*=[0-9]+\r?\n)+)",
            r"# END MAKEVN COMPOSE PORTS(?:\r?\n|\z)",
        ))
        .expect("valid managed port block pattern")
    });
    let count = |marker: &str| original.lines().filter(|line| *line == marker).count();
    match BLOCK.captures(original) {
        None if count(PORT_BLOCK_HEADER) == 0 && count(PORT_BLOCK_FOOTER) == 0 => {
            Ok((original.to_owned(), BTreeMap::new()))
        }
        Some(block) if count(PORT_BLOCK_HEADER) == 1 && count(PORT_BLOCK_FOOTER) == 1 => {
            let span = block.get(0).expect("entire matched block").range();
            let assignments = block.get(1).expect("matched assignments").as_str();
            let managed = assignments
                .lines()
                .filter_map(|line| line.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect();
            let body = [&original[..span.start], &original[span.end..]].concat();
            Ok((body, managed))
        }
        _ => Err(SetupError::Invalid(
            "The MakeVN Compose port block in the environment file is malformed.".to_string(),
        )),
    }
}

/// Replace the value of whole dotenv assignments for the managed names,
/// keeping each line's shape (the legacy DOTENV_ASSIGNMENT pass).
pub(crate) fn rewrite_dotenv_ports(original: &str, managed: &BTreeMap<String, String>) -> String {
    static ASSIGNMENT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?m)^([ \t]*(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_]*)[ \t]*[=:][ \t]*)",
            r#"('(?:\\.|[^'\\])*'|"(?:\\.|[^"\\])*"|[^'"\r\n][^\r\n]*?|)"#,
            r"((?:[ \t]+#[^\r\n]*)?[ \t]*\r?)$",
        ))
        .expect("valid dotenv assignment pattern")
    });
    ASSIGNMENT
        .replace_all(original, |parts: &regex::Captures<'_>| {
            if let Some(port) = managed.get(&parts[2]) {
                format!("{}{port}{}", &parts[1], &parts[4])
            } else {
                parts[0].to_owned()
            }
        })
        .into_owned()
}

#[cfg(test)]
#[path = "doctor_setup_test.rs"]
mod tests;
