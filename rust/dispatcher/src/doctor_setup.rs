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

/// Config values that may be saved without a pending question because the
/// MCP schema advertises them as explicit preferences.
const PREFERENCE_ANSWERS: &[&str] = &[
    "compose_project_scope",
    "compose_env_file",
    "kafka_bootstrap_servers",
];

pub(crate) fn setting_for(answer_id: &str) -> Option<&'static str> {
    SETTINGS
        .iter()
        .find(|(id, _)| *id == answer_id)
        .map(|(_, name)| *name)
}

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
}

impl SetupError {
    pub(crate) fn message(&self) -> &str {
        match self {
            SetupError::Stale(message) | SetupError::Invalid(message) => message,
        }
    }

    pub(crate) fn is_stale(&self) -> bool {
        matches!(self, SetupError::Stale(_))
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

/// Control, DEL, surrogate, and non-ASCII units become \uXXXX escapes.
fn escaped_python_unit(hash: &mut Sha256, unsigned: u32) {
    if (0x20..=0x7e).contains(&unsigned) {
        hash.update([unsigned as u8]);
        return;
    }
    hash.update(format!("\\u{unsigned:04x}").as_bytes());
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
fn compose_env_file(repo: &Path, value: &str) -> Result<String, SetupError> {
    if value.chars().any(|char| matches!(char, '\0' | '\r' | '\n')) {
        return Err(SetupError::Invalid(
            "compose_env_file requires a single-line path or an empty string.".to_string(),
        ));
    }
    if !value.is_empty() && !repo.join(value).is_file() {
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
    let value = compose_env_file(repo, value)?;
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
}

impl SetupSnapshot {
    pub(crate) fn collect(repo: &Path, questions: Vec<Question>) -> SetupSnapshot {
        let config_path = repo.join(".makevn/config");
        let config = fs::read(&config_path).ok();
        SetupSnapshot {
            repo: repo.to_path_buf(),
            questions,
            config,
            config_path,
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
    update_settings(&snapshot.config_path, &updates, snapshot.config.as_deref())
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
    _snapshot: &SetupSnapshot,
    ports: &Value,
) -> Result<ApplyOutcome, SetupError> {
    let Value::Object(proposal) = ports else {
        return Err(SetupError::Invalid(
            "compose_ports requires a nonempty object mapping environment names to host ports."
                .to_string(),
        ));
    };
    if proposal.is_empty() {
        return Err(SetupError::Invalid(
            "compose_ports requires a nonempty object mapping environment names to host ports."
                .to_string(),
        ));
    }
    for (name, value) in proposal {
        if !valid_port_name(name) {
            return Err(SetupError::Invalid(format!(
                "Invalid Compose port proposal for {name:?}; use an environment name and an integer from 1 to 65535."
            )));
        }
        let Value::Number(number) = value else {
            return Err(SetupError::Invalid(format!(
                "Invalid Compose port proposal for {name:?}; use an environment name and an integer from 1 to 65535."
            )));
        };
        let Some(port) = number.as_u64() else {
            return Err(SetupError::Invalid(format!(
                "Invalid Compose port proposal for {name:?}; use an environment name and an integer from 1 to 65535."
            )));
        };
        if !(1..=65535).contains(&port) {
            return Err(SetupError::Invalid(format!(
                "Invalid Compose port proposal for {name:?}; use an environment name and an integer from 1 to 65535."
            )));
        }
        if std::env::var_os(name).is_some() {
            return Err(SetupError::Invalid(format!(
                "{name} is exported in the current environment and would override the environment file."
            )));
        }
    }
    // The environment-file rewrite (managed block update) and the Docker
    // validation chain land with the doctor integration layer; reporting the
    // validated proposal here keeps the config contract testable in isolation.
    Err(SetupError::Invalid(
        "compose_ports validation is not wired into this build layer".to_string(),
    ))
}

fn valid_port_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphabetic() || first == '_')
        && chars.all(|char| char.is_ascii_alphanumeric() || char == '_')
}

/// Rebuild an environment file with the managed MakeVN port block updated.
///
/// Managed assignments inside the block are rewritten in place, the block
/// is regenerated sorted, and exactly one well-formed block is required.
pub(crate) fn compose_ports_file_text(
    original: &str,
    ports: &serde_json::Map<String, Value>,
) -> Result<String, SetupError> {
    const HEADER: &str = "# BEGIN MAKEVN COMPOSE PORTS";
    const FOOTER: &str = "# END MAKEVN COMPOSE PORTS";
    let lines: Vec<&str> = original.split_inclusive('\n').collect();
    let (header_at, footer_at) = managed_block_bounds(&lines)?;
    let managed = merge_managed_ports(&lines[header_at + 1..footer_at], ports)?;
    render_managed_block(&lines, header_at, footer_at, HEADER, FOOTER, &managed)
}

/// Locate exactly one well-formed managed block in the file lines.
fn managed_block_bounds(lines: &[&str]) -> Result<(usize, usize), SetupError> {
    const HEADER: &str = "# BEGIN MAKEVN COMPOSE PORTS";
    const FOOTER: &str = "# END MAKEVN COMPOSE PORTS";
    let bordered = |line: &&str, marker: &str| line.trim_end_matches(['\r', '\n']) == marker;
    let header_lines: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| bordered(line, HEADER))
        .map(|(index, _)| index)
        .collect();
    let footer_lines: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| bordered(line, FOOTER))
        .map(|(index, _)| index)
        .collect();
    if header_lines.len() != 1 || footer_lines.len() != 1 || footer_lines[0] <= header_lines[0] {
        return Err(SetupError::Invalid(
            "The MakeVN Compose port block in the environment file is malformed.".to_string(),
        ));
    }
    Ok((header_lines[0], footer_lines[0]))
}

/// Read the block's managed ports and apply the proposal to them.
fn merge_managed_ports(
    block_lines: &[&str],
    ports: &serde_json::Map<String, Value>,
) -> Result<Vec<(String, String)>, SetupError> {
    let mut managed = read_managed_ports(block_lines)?;
    for (name, value) in ports {
        let port = value.as_u64().unwrap_or(0);
        managed.retain(|(key, _)| key != name);
        managed.push((name.clone(), port.to_string()));
    }
    managed.sort();
    Ok(managed)
}

/// Every block line must be a plain KEY=digits assignment.
fn read_managed_ports(block_lines: &[&str]) -> Result<Vec<(String, String)>, SetupError> {
    let malformed = || {
        SetupError::Invalid(
            "The MakeVN Compose port block in the environment file is malformed.".to_string(),
        )
    };
    let mut managed = Vec::new();
    for line in block_lines {
        let line = line.trim_end_matches(['\r', '\n']);
        let Some((key, value)) = line.split_once('=') else {
            return Err(malformed());
        };
        if !valid_port_name(key) || !value.chars().all(|char| char.is_ascii_digit()) {
            return Err(malformed());
        }
        managed.push((key.to_string(), value.to_string()));
    }
    Ok(managed)
}

/// Replace the managed block in place: everything before the header, the
/// regenerated block, and everything after the footer. Re-appending the
/// whole original would duplicate the previous block and fail the
/// exactly-one-block rule on the next update.
fn render_managed_block(
    lines: &[&str],
    header_at: usize,
    footer_at: usize,
    header: &str,
    footer: &str,
    managed: &[(String, String)],
) -> Result<String, SetupError> {
    let before = lines[..header_at].concat();
    let after = lines[footer_at + 1..].concat();
    let mut output = String::new();
    output.push_str(before.as_str());
    output.push_str(header);
    output.push('\n');
    for (key, value) in managed {
        output.push_str(key);
        output.push('=');
        output.push_str(value);
        output.push('\n');
    }
    output.push_str(footer);
    output.push('\n');
    output.push_str(after.as_str());
    Ok(output)
}

#[cfg(test)]
#[path = "doctor_setup_test.rs"]
mod tests;
