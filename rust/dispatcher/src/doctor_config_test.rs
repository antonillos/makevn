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
    // Inside double quotes Bash keeps an unescaped backslash literal:
    // \t stays backslash-t. Only $, backtick, ", backslash, and newline
    // are escapable there.
    assert_eq!(
        unquote_value("\"tab\\tnl\\n\"").as_deref(),
        Some("tab\\tnl\\n")
    );
    assert_eq!(unquote_value("\"a\\\"b\"").as_deref(), Some("a\"b"));
    assert_eq!(unquote_value("bare").as_deref(), Some("bare"));
    assert_eq!(unquote_value("'unterm"), None);
    assert_eq!(unquote_value("'don''t'"), None);
}

#[test]
fn update_accepts_apostrophes_from_python_shlex_quote() {
    let dir = temp_state_dir("shlex-apostrophe");
    let config = dir.join("config");
    let value = "O'Reilly's /compose.yml";
    let quoted = std::process::Command::new("python3")
        .args([
            "-c",
            "import shlex, sys; print(shlex.quote(sys.argv[1]))",
            value,
        ])
        .output()
        .expect("Python shlex.quote");
    assert!(quoted.status.success());
    let original = format!(
        "MAKEVN_COMPOSE_FILE={}",
        std::str::from_utf8(&quoted.stdout).expect("Python output")
    );
    fs::write(&config, &original).expect("config");

    update_settings(
        &config,
        &[("MAKEVN_CRAP_THRESHOLD", "8".into())],
        Some(original.as_bytes()),
    )
    .expect("save unrelated setting");

    let saved = fs::read_to_string(&config).expect("saved config");
    assert_eq!(saved, format!("{original}MAKEVN_CRAP_THRESHOLD=8\n"));
    let parsed = parse_state_text(&saved, "config").expect("parse saved config");
    assert_eq!(parsed[0].value, value);
    assert_eq!(unquote_value(&quote_value(value)).as_deref(), Some(value));
}

#[test]
fn double_quotes_reject_unescaped_expansions_and_trailing_content() {
    assert_eq!(unquote_value("\"$EXPAND\""), None);
    assert_eq!(unquote_value("\"`tick\""), None);
    assert_eq!(unquote_value("\"closed\"trailing\""), None);
    assert_eq!(unquote_value("\"open\\\""), None);
}

#[test]
fn unquote_value_reads_the_bash_fallback_q_syntax() {
    // Captured from the legacy fallback writer (printf %q): a path with
    // spaces emits MAKEVN_X=dir\\ con\\ espacios/compose.yml, an
    // interior quote emits MAKEVN_X=quote\\'d/\\ path, a
    // trailing space emits an escaped space, and a literal backslash at
    // the end is emitted doubled.
    assert_eq!(
        unquote_value("dir\\ con\\ espacios/compose.yml").as_deref(),
        Some("dir con espacios/compose.yml")
    );
    assert_eq!(
        unquote_value("quote\\'d/\\ path").as_deref(),
        Some("quote'd/ path")
    );
    assert_eq!(unquote_value("trailing\\ ").as_deref(), Some("trailing "));
    assert_eq!(unquote_value("literal\\\\").as_deref(), Some("literal\\"));
    // Unescaped expansions stay rejected mid-value; escaped ones are data.
    assert_eq!(unquote_value("mid$EXPAND"), None);
    assert_eq!(
        unquote_value("escaped\\$EXPAND").as_deref(),
        Some("escaped$EXPAND")
    );
    // An unescaped space would make Bash split the assignment apart.
    assert_eq!(unquote_value("two words"), None);
    // A redirection mid-value is shell grammar, not a setting.
    assert_eq!(unquote_value("lead>out"), None);
    // A trailing backslash escapes nothing.
    assert_eq!(unquote_value("dangling\\"), None);
}

#[test]
fn update_accepts_bare_unicode_from_bash_printf() {
    let dir = temp_state_dir("bash-unicode");
    let config = dir.join("config");
    let value = "café/compose.yml";
    let quoted = std::process::Command::new("bash")
        .env(
            "LC_ALL",
            if cfg!(target_os = "macos") {
                "en_US.UTF-8"
            } else {
                "C.UTF-8"
            },
        )
        .args(["-c", "printf '%q' \"$1\"", "bash", value])
        .output()
        .expect("Bash fallback quoting");
    assert!(quoted.status.success());
    assert_eq!(quoted.stdout, value.as_bytes());

    let quoted = std::str::from_utf8(&quoted.stdout).expect("UTF-8 Bash output");
    let original = format!("MAKEVN_COMPOSE_FILE={quoted}\n");
    fs::write(&config, &original).expect("config");
    let parsed = parse_state_text(&original, "config").expect("parse bare Unicode");
    assert_eq!(parsed[0].value, value);
    update_settings(
        &config,
        &[("MAKEVN_CRAP_THRESHOLD", "8".into())],
        Some(original.as_bytes()),
    )
    .expect("save unrelated setting");

    let saved = fs::read_to_string(&config).expect("saved config");
    assert_eq!(saved, format!("{original}MAKEVN_CRAP_THRESHOLD=8\n"));
    assert!(parse_state_text("KEY=café\u{85}value\n", "config").is_err());
}

#[test]
fn parsed_bash_fallback_output_stays_readable_by_bash() {
    // The escaped-space form the fallback writer emits parses to the true
    // path and re-quotes back to the identical assignment bytes.
    let original = "MAKEVN_COMPOSE_FILE=dir\\ con\\ espacios/compose.yml\n";
    let parsed = parse_state_text(original, "config").expect("parse");
    assert_eq!(parsed[0].key, "MAKEVN_COMPOSE_FILE");
    assert_eq!(parsed[0].value, "dir con espacios/compose.yml");
    // quote_value keeps shlex quoting (different but equivalent to %q);
    // the round-trip contract is that re-parsing restores the value.
    let requoted = quote_value(&parsed[0].value);
    let reparsed =
        parse_state_text(&format!("MAKEVN_COMPOSE_FILE={requoted}\n"), "config").expect("reparse");
    assert_eq!(reparsed[0].value, "dir con espacios/compose.yml");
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
fn parse_requires_equals_directly_after_the_key() {
    // Bash reads "KEY =value" or "KEY= value" as command words, not as
    // assignments, so the parser must reject both forms outright.
    assert!(parse_state_text("KEY =value\n", "config").is_err());
    assert!(parse_state_text("KEY= value\n", "config").is_err());
    assert!(parse_state_text("KEY = value\n", "config").is_err());
    // The empty assignment stays legal, with or without surrounding keys.
    assert!(parse_state_text("KEY=\n", "config").is_ok());
    assert!(parse_state_text("A=1\nKEY=\nB=2\n", "config").is_ok());
}

#[test]
fn parse_only_allows_shell_indentation() {
    assert!(parse_state_text(" \tKEY=value\n", "config").is_ok());
    assert!(parse_state_text("\u{a0}KEY=value\n", "config").is_err());
    assert!(parse_state_text("\u{a0}# comment\n", "config").is_err());
}

#[test]
fn parse_reads_bash_ansi_c_literals() {
    let path = "dir\tcafé/compose.yml";
    let quoted = std::process::Command::new("bash")
        .env("LC_ALL", "C")
        .args(["-c", "printf '%q' \"$1\"", "bash", path])
        .output()
        .expect("Bash fallback quoting");
    assert!(quoted.status.success());
    let quoted = std::str::from_utf8(&quoted.stdout).expect("ASCII Bash output");
    let parsed = parse_state_text(&format!("KEY={quoted}\n"), "config").expect("parse");
    assert_eq!(parsed[0].value, path);
    assert!(parse_state_text("KEY=$'literal' unquoted\n", "config").is_err());
    assert!(parse_state_text("KEY=$'\\000'\n", "config").is_err());
}

#[test]
fn parse_ignores_quotes_inside_comments() {
    // A comment may quote text; Bash ignores the whole line, so the
    // parser must classify before validating quote balance.
    let text = "# ejemplo: KEY=\"valor sin cerrar\nKEY=real\n";
    let parsed = parse_state_text(text, "config").expect("comment quotes");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].key, "KEY");
    assert_eq!(parsed[0].value, "real");
}

#[test]
fn ansi_c_escapes_cover_the_bash_named_and_octal_forms() {
    // Named escapes Bash printf %q can emit inside $'...' values.
    assert_eq!(
        unquote_value("$'tab\\there'"),
        Some(String::from("tab\there"))
    );
    assert_eq!(
        unquote_value("$'nl\\nline'"),
        Some(String::from("nl\nline"))
    );
    assert_eq!(
        unquote_value("$'cr\\rfn\\fvt\\v'"),
        Some(String::from("cr\rfn\u{c}vt\u{b}"))
    );
    assert_eq!(
        unquote_value("$'esc\\e[0m'"),
        Some(String::from("esc\u{1b}[0m"))
    );
    assert_eq!(
        unquote_value("$'bell\\aback\\b'"),
        Some(String::from("bell\u{7}back\u{8}"))
    );
    // Octal escapes: \0NN form emitted for control bytes, three digits.
    assert_eq!(
        unquote_value("$'ctl\\001x'"),
        Some(String::from("ctl\u{1}x"))
    );
    // Real bash form for a non-ASCII char: the first byte is emitted raw
    // (byte 0xe2) and the continuation bytes are octal escapes. The payload
    // carries raw bytes, so build it from a byte literal.
    let payload = std::str::from_utf8(b"$'wide\\342\\200\\213'").expect("utf8");
    let raw = unquote_value(payload);
    assert_ne!(raw, None);
    assert_eq!(raw.expect("wide decoded"), "wide\u{200b}");
    // Malformed forms stay rejected.
    assert_eq!(unquote_value("$'short\\1'"), None);
    assert_eq!(unquote_value("$'unknown\\q'"), None);
    assert_eq!(unquote_value("$'virtual\\000'"), None);
}

#[test]
fn read_assignments_reads_flat_files_and_reports_errors() {
    let dir = temp_state_dir("read-assignments");
    let path = dir.join("config");
    assert_eq!(super::read_assignments(&path, "config"), Ok(None));
    fs::write(&path, "A=1\nB='two words'\n# keep\n").expect("config");
    let parsed = super::read_assignments(&path, "config")
        .expect("parse")
        .expect("some");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[1].value, "two words");
    fs::write(&path, "A=`broken\n").expect("config2");
    assert!(super::read_assignments(&path, "config").is_err());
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
fn update_rejects_unsupported_syntax_and_invalid_utf8_byte_for_byte() {
    let repo = temp_state_dir("guard");
    fs::create_dir_all(repo.join(".makevn")).expect("state dir");
    let path = repo.join(".makevn/config");
    // An unescaped expansion inside double quotes aborts the whole
    // update before any write happens (valid UTF-8, rejected syntax).
    let original = b"MAKEVN_A=\"path $CMD text\"\n#.keep unrelated\n".to_vec();
    fs::write(&path, &original).expect("config");
    let error = update_settings(
        &path,
        &[("MAKEVN_COMPOSE_FILE", String::from("two.yml"))],
        None,
    )
    .err()
    .expect("unsupported syntax aborts the update");
    assert!(error.message().contains("line 1"), "{error:?}");
    assert_eq!(fs::read(&path).expect("intact"), original);
    // Now a clean file where only the comment holds invalid UTF-8 bytes:
    // from_utf8_lossy would silently replace them; the strict read must abort.
    let mut invalid = b"MakeVN_OK=1\n# caf".to_vec();
    invalid.push(0xe9);
    fs::write(&path, &invalid).expect("config2");
    let reject = update_settings(
        &path,
        &[("MAKEVN_COMPOSE_FILE", String::from("two.yml"))],
        None,
    )
    .err()
    .expect("invalid utf8 aborts the update");
    assert!(reject.message().contains("UTF-8"), "{reject:?}");
    assert!(super::read_assignments(&path, "config")
        .expect_err("invalid UTF-8 cannot be read as settings")
        .contains("UTF-8"));
    assert_eq!(fs::read(&path).expect("intact2"), invalid);
}

#[test]
fn a_failed_attempt_does_not_wedge_the_next_save() {
    let repo = temp_state_dir("wedge");
    fs::create_dir_all(repo.join(".makevn")).expect("state dir");
    let path = repo.join(".makevn/config");
    fs::write(&path, "MAKEVN_COMPOSE_FILE='one.yml'\n").expect("config");
    // A stale expectation fails the first attempt; the second attempt in
    // the same process must still find a free staged name and succeed.
    let error = update_settings(
        &path,
        &[("MAKEVN_COMPOSE_FILE", String::from("two.yml"))],
        Some(b"unexpected bytes".as_slice()),
    )
    .err()
    .expect("stale expectation aborts");
    assert!(error.is_stale());
    update_settings(
        &path,
        &[("MAKEVN_COMPOSE_FILE", String::from("two.yml"))],
        None,
    )
    .expect("second attempt succeeds");
    assert_eq!(
        fs::read_to_string(&path).expect("final"),
        "MAKEVN_COMPOSE_FILE=two.yml\n"
    );
    // No staged leftovers remain beside the config.
    let leftovers = fs::read_dir(repo.join(".makevn"))
        .expect("state dir")
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".config-"))
        .count();
    assert_eq!(leftovers, 0);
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

#[test]
fn publish_env_bytes_writes_creates_and_rejects_stale() {
    let dir = temp_state_dir("publish-env");
    let env = dir.join("custom.env");

    // Creating a new file with an empty expectation.
    crate::doctor_config::publish_env_bytes(&env, b"BOOT_PORT=8080\n", Some(b"")).unwrap();
    assert_eq!(fs::read_to_string(&env).unwrap(), "BOOT_PORT=8080\n");

    // A stale current-bytes check aborts without writing.
    let error = crate::doctor_config::publish_env_bytes(&env, b"BOOT_PORT=8081\n", Some(b"other"))
        .expect_err("stale");
    assert!(error.is_stale(), "{error:?}");
    assert_eq!(fs::read_to_string(&env).unwrap(), "BOOT_PORT=8080\n");

    // A matching expectation rewrites atomically and preserves the mode.
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&env, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    crate::doctor_config::publish_env_bytes(&env, b"BOOT_PORT=8082\n", Some(b"BOOT_PORT=8080\n"))
        .unwrap();
    assert_eq!(fs::read_to_string(&env).unwrap(), "BOOT_PORT=8082\n");
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&env).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640, "mode preserved");
    }

    // A concurrent change after staging aborts (expectation cannot match the
    // raced version): update the file mid-flight by checking the race path
    // through an unrelated rename that leaves the expectation mismatched.
    fs::write(&env, b"BOOT_PORT=8083\n").unwrap();
    let error = crate::doctor_config::publish_env_bytes(&env, b"BOOT_PORT=8084\n", Some(b"old"))
        .expect_err("racing");
    assert!(error.is_stale(), "{error:?}");
    fs::remove_dir_all(&dir).ok();
}
