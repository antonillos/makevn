//! Parsing, validation, and atomic persistence of MakeVN state files.
//!
//! Config files are shell-assignable `KEY=value` documents. Values arrive as
//! repository data and are parsed without evaluating shell commands: any
//! executable construct is rejected with a diagnostic naming the file and
//! line. Writers keep unrelated assignments and comments intact and replace
//! the file atomically under an advisory lock on the `.config.lock` sidecar
//! so concurrent Bash and Rust writers serialize.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// True for every state key owned by MakeVN's persisted settings.
pub(crate) fn is_managed_setting(key: &str) -> bool {
    key.starts_with("MAKEVN_")
}

#[derive(Debug)]
pub(crate) enum ConfigError {
    /// The file changed after it was read; the caller re-reads and restarts.
    Stale,
    Invalid(String),
}

impl ConfigError {
    pub(crate) fn message(&self) -> String {
        match self {
            ConfigError::Stale => "configuration changed while updating".to_string(),
            ConfigError::Invalid(message) => message.clone(),
        }
    }

    pub(crate) fn is_stale(&self) -> bool {
        matches!(self, ConfigError::Stale)
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Assignment {
    pub(crate) key: String,
    pub(crate) value: String,
}

pub(crate) fn is_key_char(char: char) -> bool {
    char.is_ascii_alphanumeric() || char == '_'
}

enum LineRole<'a> {
    Assignment(&'a str),
    Ignorable,
    Unsupported(String),
}

fn classify_line(line: &str) -> LineRole<'_> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return LineRole::Ignorable;
    }
    if let Some(value) = split_key_value(trimmed) {
        return LineRole::Assignment(value);
    }
    LineRole::Unsupported(unsupported_line_reason(trimmed))
}

/// The key must be one plain name directly followed by '=', and the value
/// must start with a character Bash would keep inside one assignment.
fn split_key_value(trimmed: &str) -> Option<&str> {
    let equals = trimmed.find('=')?;
    if !names_setting(&trimmed[..equals]) {
        return None;
    }
    // The value keeps its trailing whitespace and backslashes: printf %q
    // emits "trailing " as an escaped space and a literal backslash as a
    // doubled pair, both of which the reader must see. Only an escaped
    // space may open or continue a value; an unescaped one would make
    // Bash split the assignment apart.
    let value = &trimmed[equals + 1..];
    if value
        .chars()
        .next()
        .is_some_and(|first| matches!(first, '<' | '>' | '|' | '&' | ';' | '(' | '{' | '`' | ' '))
    {
        return None;
    }
    Some(value)
}

/// Whether the characters up to the first '=' form one plain setting name.
fn names_setting(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && key.chars().all(is_key_char)
}

/// Distinguish the two failure shapes for line diagnostics.
fn unsupported_line_reason(trimmed: &str) -> String {
    if trimmed
        .find('=')
        .is_some_and(|equals| names_setting(&trimmed[..equals]))
    {
        return String::from("expected KEY=value; unsupported shell construct");
    }
    String::from("expected a setting name")
}

/// Parse every assignment in a state file's text without evaluating it.
///
/// Comments and blank lines are ignorable; unknown plain keys still parse as
/// assignments so writers can preserve them. Unterminated quotes and
/// unsupported shell constructs abort the whole parse with the offending
/// line number.
pub(crate) fn parse_state_text(text: &str, label: &str) -> Result<Vec<Assignment>, ConfigError> {
    let mut assignments = Vec::new();
    let total_chunks = text.split('\n').count();
    for (offset, line) in text.split('\n').enumerate() {
        if line.is_empty() && offset + 1 == total_chunks {
            continue;
        }
        parse_state_line(line, offset + 1, label, &mut assignments)?;
    }
    Ok(assignments)
}

/// Classify and record one physical line of a state file.
fn parse_state_line(
    line: &str,
    line_number: usize,
    label: &str,
    assignments: &mut Vec<Assignment>,
) -> Result<(), ConfigError> {
    // Classify first: a comment may hold an unclosed quote and Bash
    // ignores the whole comment line regardless of its content.
    match classify_line(line) {
        LineRole::Ignorable => Ok(()),
        LineRole::Unsupported(reason) => Err(ConfigError::Invalid(format!(
            "{label} line {line_number}: {reason}"
        ))),
        LineRole::Assignment(payload) => {
            record_assignment(line, payload, line_number, label, assignments)
        }
    }
}

/// Reject multiline values and unsupported quoting, then store the line.
fn record_assignment(
    line: &str,
    payload: &str,
    line_number: usize,
    label: &str,
    assignments: &mut Vec<Assignment>,
) -> Result<(), ConfigError> {
    if ends_inside_quote(line) {
        return Err(ConfigError::Invalid(format!(
            "{label} line {line_number}: unterminated quoted value; multiline values are not supported"
        )));
    }
    let (key, value) = split_assignment(line, payload)
        .map_err(|reason| ConfigError::Invalid(format!("{label} line {line_number}: {reason}")))?;
    assignments.push(Assignment { key, value });
    Ok(())
}

/// Split one confirmed single-line assignment into its key and value.
pub(crate) fn split_assignment(line: &str, payload: &str) -> Result<(String, String), String> {
    // classify_line guarantees '=' directly follows the key.
    let equals = line
        .find('=')
        .ok_or_else(|| String::from("assignment without '='"))?;
    let key: String = line[..equals].trim_start_matches([' ', '\t']).to_string();
    let first_ok = key
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    if !first_ok || !key.chars().all(is_key_char) {
        return Err(format!("unsupported setting name: {key}"));
    }
    let Some(value) = unquote_value(payload) else {
        return Err(format!("unsupported quoting in value for {key}"));
    };
    Ok((key, value))
}

/// Unquote a value payload written in any supported state-file form.
///
/// Supported forms: single-quoted strings with the shlex doubling for
/// interior quotes, double-quoted strings with backslash escapes, and
/// unquoted values with Bash backslash escapes as the legacy fallback
/// writer emits with printf %q, including dollar-single-quoted values.
/// Rejects unquoted expansions, unmatched quotes, and concatenation.
pub(crate) fn unquote_value(payload: &str) -> Option<String> {
    if let Some(quoted) = payload.strip_prefix("$'") {
        return unquote_ansi_c(quoted.as_bytes());
    }
    let chars: Vec<char> = payload.chars().collect();
    match chars.first() {
        Some('\'') => unquote_single(&chars),
        Some('"') => unquote_double(&chars),
        _ => unquote_bare(&chars),
    }
}

/// Decode the named and three-digit octal escapes emitted by Bash printf %q.
fn unquote_ansi_c(mut bytes: &[u8]) -> Option<String> {
    let mut value = Vec::new();
    while let Some((&byte, rest)) = bytes.split_first() {
        bytes = rest;
        match byte {
            b'\'' if bytes.is_empty() => return String::from_utf8(value).ok(),
            b'\'' | 0 => return None,
            b'\\' => value.push(read_ansi_c_escape(&mut bytes)?),
            _ => value.push(byte),
        }
    }
    None
}

fn read_ansi_c_escape(bytes: &mut &[u8]) -> Option<u8> {
    let (&escape, rest) = bytes.split_first()?;
    *bytes = rest;
    let byte = match escape {
        b'a' => 7,
        b'b' => 8,
        b'E' | b'e' => 27,
        b'f' => 12,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'v' => 11,
        b'\\' | b'\'' => escape,
        b'0'..=b'3' => {
            let [second @ b'0'..=b'7', third @ b'0'..=b'7', tail @ ..] = rest else {
                return None;
            };
            *bytes = tail;
            (escape - b'0') * 64 + (second - b'0') * 8 + (third - b'0')
        }
        _ => return None,
    };
    (byte != 0).then_some(byte)
}

/// Read an unquoted value.
///
/// The line the backend loads with `source` must stay one assignment, so
/// outside quotes only the safe character set is free; anything else must
/// appear as a backslash escape, exactly the form the Bash fallback writer
/// emits with `printf %q` (escaped space, escaped quote, doubled
/// backslash). An escape takes exactly one literal character. Expansion
/// characters stay rejected wherever they appear unescaped.
fn unquote_bare(chars: &[char]) -> Option<String> {
    let mut value = String::new();
    let mut escaped = false;
    for char in chars {
        if escaped {
            value.push(*char);
            escaped = false;
            continue;
        }
        if *char == '\\' {
            escaped = true;
            continue;
        }
        if matches!(
            char,
            '$' | '\u{60}' | '\'' | '"' | '<' | '>' | '|' | '&' | ';' | '(' | '{'
        ) {
            return None;
        }
        // Bash operators and word separators are ASCII. UTF-8 locales
        // can leave non-ASCII path characters unquoted in printf %q output.
        if !(char.is_ascii_alphanumeric() || (!char.is_ascii() && !char.is_control()))
            && !matches!(
                char,
                '_' | '-' | '.' | '/' | ':' | '@' | '%' | '+' | '=' | ','
            )
        {
            return None;
        }
        value.push(*char);
    }
    if escaped {
        return None;
    }
    Some(value)
}

/// Read a single-quoted value with either writer's literal apostrophe splice.
fn unquote_single(chars: &[char]) -> Option<String> {
    let quote: char = '\'';
    let mut value = String::new();
    let mut rest = &chars[1..];
    if rest.is_empty() {
        return None;
    }
    loop {
        let position = rest.iter().position(|char| *char == quote)?;
        value.extend(rest[..position].iter());
        let tail = &rest[position + 1..];
        if tail.is_empty() {
            return Some(value);
        }
        rest = match tail {
            ['\\', '\'', '\'', rest @ ..] | ['"', '\'', '"', '\'', rest @ ..] => rest,
            _ => return None,
        };
        value.push(quote);
    }
}

/// Read a double-quoted value with backslash escapes.
/// Read a double-quoted value with Bash inside-quote semantics: a
/// backslash is literal unless it escapes '$', backtick, '"', '\\', or a
/// line break. Unescaped expansions are rejected, never interpreted.
///
/// The trailing content after the closing quote must be empty; anything
/// else (concatenation, comment) is unsupported repository state.
fn unquote_double(chars: &[char]) -> Option<String> {
    let mut value = String::new();
    let mut index = 1;
    while index < chars.len() {
        let char = chars[index];
        if char == '"' {
            return if index + 1 == chars.len() {
                Some(value)
            } else {
                None
            };
        }
        if char != '\\' {
            if char == '$' || char == '`' {
                // The supported generators never emit unescaped expansion
                // inside double quotes; reject instead of evaluating.
                return None;
            }
            value.push(char);
            index += 1;
            continue;
        }
        let Some(escaped) = chars.get(index + 1) else {
            // A trailing backslash inside double quotes is a literal or a
            // line continuation; both are outside the generated forms.
            return None;
        };
        match escaped {
            '$' | '`' | '"' | '\\' => {
                value.push(*escaped);
                index += 2;
            }
            '\n' => {
                value.push('\n');
                index += 2;
            }
            // Bash keeps the backslash before any other character.
            _ => {
                value.push('\\');
                index += 1;
            }
        }
    }
    None
}

/// Detect a value whose closing quote is missing on this physical line.
pub(crate) fn ends_inside_quote(line: &str) -> bool {
    let Some((_, payload)) = line.split_once('=') else {
        return false;
    };
    let value_line = payload.trim_start();
    let chars: Vec<char> = value_line.chars().collect();
    match chars.first() {
        Some('\'') => unquote_single(&chars).is_none(),
        Some('"') => unquote_double(&chars).is_none(),
        _ => false,
    }
}

/// Quote a value with Python shlex.quote semantics so Rust-written settings
/// stay readable by the legacy Bash consumers and vice versa.
pub(crate) fn quote_value(value: &str) -> String {
    if value.is_empty() {
        return String::from("''");
    }
    let safe = value.chars().all(|char| {
        char.is_ascii_alphanumeric()
            || matches!(
                char,
                '_' | '-' | '.' | '/' | ':' | '@' | '%' | '+' | '=' | ','
            )
    });
    if safe {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn sidecar_lock_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut lock_name = String::from(".");
    lock_name.push_str(&file_name);
    lock_name.push_str(".lock");
    path.with_file_name(lock_name)
}

/// Acquire an exclusive advisory lock on the sidecar next to `path`.
///
/// The lock file name is stable across atomic replacements, matching the
/// Python `config_lock` contract of `.makevn/.config.lock`.
pub(crate) fn hold_exclusive_lock(path: &Path) -> Result<LockGuard, String> {
    let lock_path = sidecar_lock_path(path);
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&lock_path)
        .map_err(|error| format!("{}: {error}", lock_path.display()))?;
    LockGuard::acquire(file, lock_path)
}

pub(crate) struct LockGuard {
    #[allow(dead_code)]
    file: Option<fs::File>,
    #[allow(dead_code)]
    path: PathBuf,
}

impl LockGuard {
    fn acquire(file: fs::File, path: PathBuf) -> Result<LockGuard, String> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if result != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(LockGuard {
            file: Some(file),
            path,
        })
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        self.file.take();
        // Dropping the handle releases the advisory flock.
    }
}

/// Replace only the listed settings in a locked state file.
///
/// When `expect` is set, the on-disk bytes must still equal it before the
/// replacement is published; any concurrent change aborts with `Stale` and
/// leaves the original untouched. Unrelated assignments and comments are
/// preserved verbatim; updated values are appended in shlex.quote form.
pub(crate) fn update_settings(
    path: &Path,
    updates: &[(&str, String)],
    expect: Option<&[u8]>,
) -> Result<(), ConfigError> {
    let _lock = hold_exclusive_lock(path).map_err(ConfigError::Invalid)?;
    let original = fs::read(path).map_err(|error| ConfigError::Invalid(error.to_string()))?;
    if let Some(expected) = expect {
        if original.as_slice() != expected {
            return Err(ConfigError::Stale);
        }
    }
    // Validate the complete file before changing anything: invalid UTF-8 or
    // unsupported shell syntax anywhere aborts the update byte-for-byte.
    let text = std::str::from_utf8(&original)
        .map_err(|error| ConfigError::Invalid(format!("config is not valid UTF-8: {error}")))?
        .to_string();
    parse_state_text(&text, &path.display().to_string())?;
    let content = compose_update(&text, updates);
    let mode = fs::metadata(path)
        .map(|metadata| metadata.permissions().mode())
        .map_err(|error| ConfigError::Invalid(error.to_string()))?;
    // The staged file cleans itself up on drop until the rename publishes
    // it, so any failure here (including the read below) leaves nothing
    // behind that could wedge the next save attempt.
    let mut staged = staged_file(path)?;
    if let Err(error) = write_staged(&mut staged, content.as_bytes(), mode) {
        return Err(ConfigError::Invalid(error));
    }
    let current = fs::read(path).map_err(|error| ConfigError::Invalid(error.to_string()))?;
    if current.as_slice() != original.as_slice() {
        return Err(ConfigError::Stale);
    }
    fs::rename(staged.path(), path).map_err(|error| ConfigError::Invalid(error.to_string()))?;
    staged.mark_published();
    Ok(())
}

/// Create an exclusive staged file next to `path` with owner-only mode.
///
/// `create_new` guarantees the name was free, so no concurrent writer or
/// attacker can pre-place content there. A pid+nanosecond suffix with a
/// short retry loop keeps concurrent attempts from colliding; the `Drop`
/// impl below removes a leftover file so a failed read can never wedge
/// the next save.
fn staged_file(path: &Path) -> Result<StagedFile, ConfigError> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Retry on collision: create_new refuses an existing name, and a
    // second writer sharing the same pid+nanosecond suffix must still
    // find a free name.
    let suffix = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.subsec_nanos())
            .unwrap_or_default()
    };
    let mut attempt = 0u32;
    let (staged_path, file) = loop {
        let candidate = path.with_file_name(format!(
            ".{name}-{}-{}",
            std::process::id(),
            suffix() + attempt
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(_) if attempt < 8 => attempt += 1,
            Err(error) => {
                return Err(ConfigError::Invalid(format!(
                    "{}: {error}",
                    candidate.display()
                )))
            }
        }
    };
    Ok(StagedFile {
        file,
        path: staged_path,
        published: false,
    })
}

struct StagedFile {
    file: fs::File,
    path: PathBuf,
    /// Set once rename publishes the file; the drop cleanup then skips it.
    published: bool,
}

impl StagedFile {
    fn path(&self) -> &Path {
        &self.path
    }

    fn mark_published(&mut self) {
        self.published = true;
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Write the staged content and apply the original file's permissions.
///
/// Mode adjustment failures abort the update instead of silently writing
/// a replacement readable by other users.
fn write_staged(staged: &mut StagedFile, content: &[u8], mode: u32) -> Result<(), String> {
    staged
        .file
        .write_all(content)
        .map_err(|error| error.to_string())?;
    staged
        .file
        .set_permissions(fs::Permissions::from_mode(mode))
        .map_err(|error| error.to_string())
}

/// Rebuild the file text with the listed assignments replaced in place.
pub(crate) fn compose_update(text: &str, updates: &[(&str, String)]) -> String {
    let mut content = String::new();
    for line in text.split_inclusive('\n') {
        let updated = updates.iter().any(|(key, _)| {
            line.strip_prefix(*key)
                .and_then(|rest| rest.strip_prefix('='))
                .is_some()
        });
        if !updated {
            content.push_str(line);
        }
    }
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    for (key, value) in updates {
        content.push_str(key);
        content.push('=');
        content.push_str(&quote_value(value));
        content.push('\n');
    }
    content
}

/// Read every assignment from a state file, or None when it is absent.
pub(crate) fn read_assignments(
    path: &Path,
    label: &str,
) -> Result<Option<Vec<Assignment>>, String> {
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            parse_state_text(&text, label)
                .map(Some)
                .map_err(|error| error.message())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
#[path = "doctor_config_test.rs"]
mod tests;
