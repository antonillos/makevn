//! Repository detection ports shared by the doctor diagnosis.
//!
//! Each detector mirrors its Bash/Python reference (`compose_discovery.py`,
//! `karate_profiles.py`, and the detection helpers in `profile_detection.sh`)
//! while staying a focused function so the CRAP ratchet holds.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Which Compose stack a discovery walk collects candidates for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComposeKind {
    Boot,
    E2e,
}

const PRUNED_NAMES: &[&str] = &[".git", ".makevn", "target", "e2e", "karate"];

fn is_compose_file(name: &str) -> bool {
    matches!(name, "docker-compose.yml" | "docker-compose.yaml")
}

/// Recursively collect Compose candidates like compose_discovery.py: sorted
/// traversal, pruned directories (`e2e` and `karate` only for the boot scan),
/// dedupe by resolved path, and cycle-safe descent through directory links.
pub(crate) fn find_compose_files(repo_root: &Path, kind: ComposeKind) -> Vec<PathBuf> {
    let starts: Vec<PathBuf> = match kind {
        ComposeKind::Boot => vec![repo_root.to_path_buf()],
        ComposeKind::E2e => vec![repo_root.join("e2e"), repo_root.join("karate")],
    };
    let mut seen = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for start in starts {
        walk_compose(start, kind, &mut seen, &mut visited);
    }
    seen.into_iter().collect()
}

fn walk_compose(
    path: PathBuf,
    kind: ComposeKind,
    seen: &mut BTreeSet<PathBuf>,
    visited: &mut BTreeSet<PathBuf>,
) {
    if !path.exists() || !mark_visited(&path, visited) {
        return;
    }
    if path.is_dir() {
        walk_compose_children(path, kind, seen, visited);
    }
}

fn mark_visited(path: &Path, visited: &mut BTreeSet<PathBuf>) -> bool {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    visited.insert(canonical)
}

fn walk_compose_children(
    path: PathBuf,
    kind: ComposeKind,
    seen: &mut BTreeSet<PathBuf>,
    visited: &mut BTreeSet<PathBuf>,
) {
    let mut entries: Vec<PathBuf> = match fs::read_dir(&path) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .map(|e| e.path())
            .collect(),
        Err(_) => return,
    };
    entries.sort();
    for entry in entries {
        dispatch_compose_entry(entry, kind, seen, visited);
    }
}

fn dispatch_compose_entry(
    entry: PathBuf,
    kind: ComposeKind,
    seen: &mut BTreeSet<PathBuf>,
    visited: &mut BTreeSet<PathBuf>,
) {
    if is_pruned(entry.as_path(), kind) {
        return;
    }
    if entry.is_dir() {
        walk_compose(entry, kind, seen, visited);
    } else if is_compose_file(&compose_name(&entry)) {
        record_compose_file(entry, seen);
    }
}

fn compose_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_pruned(path: &Path, kind: ComposeKind) -> bool {
    match kind {
        ComposeKind::Boot => matches!(
            compose_name(path).as_str(),
            ".git" | ".makevn" | "target" | "e2e" | "karate"
        ),
        ComposeKind::E2e => matches!(compose_name(path).as_str(), ".git" | ".makevn" | "target"),
    }
}

fn record_compose_file(entry: PathBuf, seen: &mut BTreeSet<PathBuf>) {
    if let Ok(resolved) = entry.canonicalize() {
        seen.insert(resolved);
    }
}

/// The plugin, launcher or main-class signals that mark a runnable application
/// POM, mirroring makevn_detect_app_packaging_signal.
pub(crate) fn pom_has_app_packaging_signal(text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "spring-boot-maven-plugin",
        "quarkus-maven-plugin",
        "micronaut-maven-plugin",
        "<mainClass>",
        "<mainClassName>",
        "<mainClassname>",
    ];
    MARKERS.iter().any(|marker| text.contains(marker))
}

/// Server-dependency artifacts that make an application HTTP-served, mirroring
/// the SERVER_ARTIFACT pattern of http_server.py.
pub(crate) fn dependency_is_http_server(artifact: &str) -> bool {
    const SPRING_SERVERS: &[&str] = &["web", "actuator"];
    if artifact
        .strip_prefix("spring-boot-starter-")
        .is_some_and(|rest| {
            SPRING_SERVERS.iter().any(|server| rest == *server)
                || (rest != "actuator" && rest.starts_with("web"))
        })
    {
        return true;
    }
    const NON_SPRING: &[&str] = &[
        "quarkus-rest",
        "quarkus-rest-jackson",
        "quarkus-rest-jsonb",
        "quarkus-resteasy",
        "quarkus-resteasy-reactive",
        "quarkus-resteasy-reactive-jackson",
        "quarkus-vertx-http",
    ];
    NON_SPRING
        .iter()
        .any(|base| artifact == *base || artifact.starts_with(&format!("{base}-")))
        || artifact.starts_with("micronaut-http-server")
}

/// Artifacts the actuator-only check accepts, mirroring http_server.py.
pub(crate) fn dependency_is_actuator(artifact: &str) -> bool {
    artifact == "spring-boot-starter-actuator"
}

/// Dependency scopes the detection accepts, mirroring http_server.py.
pub(crate) fn scope_is_applicable(scope: &str) -> bool {
    matches!(scope, "compile" | "runtime" | "provided" | "system" | "")
}

/// The literal Spring profile evidence carried by one matched line.
pub(crate) struct ProfileHit {
    pub(crate) value: String,
    pub(crate) valid: bool,
}

/// Extract `SPRING_PROFILES_ACTIVE`/`--spring.profiles.active` values from a
/// line, mirroring the PATTERN/VALID rules of karate_profiles.py.
pub(crate) fn profile_hits(line: &str) -> Vec<ProfileHit> {
    let mut hits = Vec::new();
    for segment in collect_value_segments(line) {
        if let Some(after) = extract_activation_value(&segment) {
            for value in after.split(' ').map(|raw| raw.trim()) {
                if value.is_empty() {
                    continue;
                }
                let valid = is_valid_profile_list(value);
                hits.push(ProfileHit {
                    value: value.to_owned(),
                    valid,
                });
            }
        }
    }
    hits
}

fn extract_activation_value(segment: &str) -> Option<String> {
    for key in ACTIVATION_KEYS {
        if let Some(position) = locate_key(segment, key) {
            let rest = &segment[position + key.len()..];
            if let Some(value) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('=')) {
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
    }
    segment
        .find("--spring.profiles.active=")
        .map(|marker| segment[marker + "--spring.profiles.active=".len()..].to_owned())
}

const ACTIVATION_KEYS: &[&str] = &["SPRING_PROFILES_ACTIVE", "spring.profiles.active"];

fn locate_key(haystack: &str, key: &str) -> Option<usize> {
    let bytes = haystack.as_bytes();
    let search = haystack.find(key)?;
    // The Python regex anchors the key, so reject prefixes like
    // NOT_SPRING_PROFILES_ACTIVE that merely contain it.
    if search > 0 {
        let previous = bytes[search - 1] as char;
        if previous.is_ascii_alphanumeric() || previous == '_' {
            return None;
        }
    }
    Some(search)
}

fn collect_value_segments(line: &str) -> Vec<String> {
    let without_comment = line.split('#').next().unwrap_or(line);
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for character in without_comment.chars() {
        if let Some(open) = quote {
            if character == open {
                quote = None;
            } else {
                current.push(character);
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                segments.push(std::mem::take(&mut current));
                quote = Some(character);
            }
            _ => current.push(character),
        }
    }
    segments.push(current);
    segments.retain(|segment| {
        segment.contains("SPRING_PROFILES_ACTIVE") || segment.contains("spring.profiles.active")
    });
    segments
}

fn is_valid_profile_list(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ',' | '.' | '-'))
        && !value.starts_with(',')
        && !value.ends_with(',')
}

/// Whether the karate token appears as a word, mirroring KARATE_TOKEN.
pub(crate) fn line_is_karate_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let token = b"karate";
    let mut from = 0;
    while let Some(position) = lower[from..].find("karate") {
        let start = from + position;
        let end = start + token.len();
        let before_ok = start == 0 || !is_word_byte(bytes[start - 1]);
        let after_ok = end >= bytes.len() || !is_word_byte(bytes[end]);
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
}

/// Whether the line begins a karate makevn/mvnw command, mirroring
/// KARATE_COMMAND.
pub(crate) fn line_is_karate_command(line: &str) -> bool {
    command_shape(strip_step_marker(line))
}

fn strip_step_marker(line: &str) -> &str {
    let trimmed = line.trim_start();
    let trimmed = trimmed
        .strip_prefix('-')
        .map(str::trim_start)
        .unwrap_or(trimmed);
    trimmed
        .strip_prefix("run:")
        .map(str::trim_start)
        .unwrap_or(trimmed)
}

fn command_shape(command: &str) -> bool {
    const KARATE_COMMANDS: &[&str] = &["makevn karate-test", "makevn karate-all"];
    if KARATE_COMMANDS
        .iter()
        .any(|shape| command.starts_with(shape))
    {
        return true;
    }
    let invocation =
        command.starts_with("./mvnw") || command.starts_with("mvnw") || command.starts_with("mvn ");
    invocation && command.contains("-f") && command.contains("karate/pom.xml")
}

#[cfg(test)]
#[path = "doctor_detection_test.rs"]
mod tests;
