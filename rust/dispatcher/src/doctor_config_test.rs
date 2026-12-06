use super::*;

use crate::doctor_config::{
    compose_update, ends_inside_quote, parse_state_text, quote_value, unquote_value,
    update_settings, ConfigError,
};
use std::fs;
use std::path::PathBuf;

fn temp_state_dir(name: &str) -> PathBuf {
    let stamp = format!("makevn-config-{}-{}", name, std::process::id());
    let path = std::env::temp_dir().join(stamp);
    fs::create_dir_all(&path).expect("temp dir");
    path
}

#[test]
fn quote_value_uses_shlex_rules() {
    assert_eq!(quote_value("plain"), "plain");
    assert_eq!(quote_value(""), "''");
    assert_eq!(quote_value("has space"), "'has space'");
    assert_eq!(quote_value("quo'te"), "'quo'\\''te'");
}

#[test]
fn unquote_value_reads_both_quote_styles() {
    assert_eq!(unquote_value("'a b/c'").as_deref(), Some("a b/c"));
    assert_eq!(
        unquote_value("\"tab\\tnl\\n\"").as_deref(),
        Some("tab\tnl\n")
    );
    assert_eq!(unquote_value("bare").as_deref(), Some("bare"));
    assert_eq!(unquote_value("'unterm"), None);
    assert_eq!(unquote_value("'don''t'"), None);
}

#[test]
fn parse_rejects_executable_constructs_with_paths() {
    let error = parse_state_text("$CMD", "config").expect_err("expansion");
    let ConfigError::Invalid(message) = &error else {
        panic!("unexpected error: {error:?}");
    };
    assert!(
        message.contains("config line 1"),
        "diagnostic needs file and line: {message}"
    );
    assert!(parse_state_text("KEY=`cmd`", "config").is_err());
    assert!(parse_state_text("KEY=$(cmd)", "config").is_err());
    assert!(parse_state_text("KEY=value\nOTHER=2\n", "config").is_ok());
    assert!(parse_state_text("KEY='multiline", "config").is_err());
    assert!(parse_state_text("KEY=one \\\nNEXT=2\n", "config").is_err());
    assert!(parse_state_text("# comment\n\nKEY=v\n", "config").is_ok());
}

#[test]
fn compose_update_preserves_unrelated_lines() {
    let updated = compose_update(
        "# header\nA='one'\nB=2\nA=two\n",
        &[("A", String::from("replaced"))],
    );
    assert_eq!(updated, "# header\nB=2\nA=replaced\n");
}

#[test]
fn update_preserves_unrelated_settings_and_comments() {
    let repo = temp_state_dir("preserve");
    fs::create_dir_all(repo.join(".makevn")).expect("state dir");
    let path = repo.join(".makevn/config");
    fs::write(
        &path,
        "# header comment\nMAKEVN_COMPOSE_FILE='one.yml'\nMAKEVN_CRAP_THRESHOLD=\"8\"\nMAKEVN_RUN_CMD=mvn\n",
    )
    .expect("config");
    let original = fs::read(&path).expect("read");
    update_settings(
        &path,
        &[("MAKEVN_COMPOSE_FILE", String::from("two.yml"))],
        Some(&original),
    )
    .expect("update");
    let text = fs::read_to_string(&path).expect("reread");
    assert_eq!(
        text,
        "# header comment\nMAKEVN_CRAP_THRESHOLD=\"8\"\nMAKEVN_RUN_CMD=mvn\nMAKEVN_COMPOSE_FILE=two.yml\n"
    );
    // Background: a legacy Bash consumer must still source the result.
    let parsed = parse_state_text(&text, "config").expect("reparse");
    assert!(
        parsed
            .iter()
            .any(|assignment| assignment.key == "MAKEVN_COMPOSE_FILE"
                && assignment.value == "two.yml")
    );
}

#[test]
fn update_rejects_stale_bytes_without_writing() {
    let repo = temp_state_dir("stale");
    fs::create_dir_all(repo.join(".makevn")).expect("state dir");
    let path = repo.join(".makevn/config");
    fs::write(&path, "MAKEVN_COMPOSE_FILE='one.yml'\n").expect("config");
    let original = fs::read(&path).expect("read");
    fs::write(&path, "MAKEVN_COMPOSE_FILE='changed.yml'\n").expect("mutate");
    let error = update_settings(
        &path,
        &[("MAKEVN_COMPOSE_FILE", String::from("two.yml"))],
        Some(&original),
    )
    .expect_err("stale");
    assert!(error.is_stale());
    assert_eq!(
        fs::read_to_string(&path).expect("intact"),
        "MAKEVN_COMPOSE_FILE='changed.yml'\n"
    );
}

#[test]
fn update_quotes_values_with_spaces_and_keeps_mode() {
    let repo = temp_state_dir("spacing");
    fs::create_dir_all(repo.join(".makevn")).expect("state dir");
    let path = repo.join(".makevn/config");
    fs::write(&path, "MAKEVN_RUN_CMD=mvn\n").expect("config");
    let mode = fs::metadata(&path).expect("meta").permissions().mode();
    update_settings(
        &path,
        &[(
            "MAKEVN_RUN_CMD",
            String::from("./mvnw -f 'dir with spaces/pom.xml'"),
        )],
        None,
    )
    .expect("update");
    let text = fs::read_to_string(&path).expect("reread");
    assert_eq!(
        fs::metadata(&path).expect("meta").permissions().mode(),
        mode
    );
    let parsed = parse_state_text(&text, "config").expect("parse");
    assert_eq!(parsed[0].value, "./mvnw -f 'dir with spaces/pom.xml'");
}

#[test]
fn ends_inside_quote_flags_multiline_starters() {
    assert!(ends_inside_quote("KEY=\"start"));
    assert!(ends_inside_quote("KEY='start"));
    assert!(!ends_inside_quote("KEY=\"closed\""));
    assert!(!ends_inside_quote("KEY=plain"));
    assert!(ends_inside_quote("KEY=\"esc\\\""));
}
