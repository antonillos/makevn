use crate::doctor_config::update_settings;
use crate::doctor_setup::{
    answer_updates, collect_questions, parse_kafka_endpoints, proposed_port, setup_token,
    valid_health_url, valid_profiles, OptionValue, Question, QuestionInputs, QuestionKind, SetupError,
};
use regex::{Captures, Regex};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;

const PORT_BLOCK_HEADER: &str = "# BEGIN MAKEVN COMPOSE PORTS";
const PORT_BLOCK_FOOTER: &str = "# END MAKEVN COMPOSE PORTS";

/// Rebuild the managed block and synchronize assignments elsewhere in the file.
fn compose_ports_file_text(
    original: &str,
    ports: &serde_json::Map<String, Value>,
) -> Result<String, SetupError> {
    let (body, mut managed) = read_port_block(original)?;
    for (name, value) in ports {
        let port = proposed_port(name, value)?;
        managed.insert(name, port.to_string());
    }
    let body = rewrite_dotenv_ports(&body, &managed);
    let mut output = format!("{PORT_BLOCK_HEADER}\n");
    for (key, value) in managed {
        output.push_str(key);
        output.push('=');
        output.push_str(&value);
        output.push('\n');
    }
    output.push_str(PORT_BLOCK_FOOTER);
    output.push('\n');
    output.push_str(&body);
    Ok(output)
}

fn read_port_block(original: &str) -> Result<(String, BTreeMap<&str, String>), SetupError> {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?m)^# BEGIN MAKEVN COMPOSE PORTS\r?\n",
            r"((?:[A-Za-z_][A-Za-z0-9_]*=[0-9]+\r?\n)+)",
            r"# END MAKEVN COMPOSE PORTS(?:\r?\n|\z)",
        ))
        .expect("valid managed port block pattern")
    });
    let count = |marker| original.lines().filter(|line| *line == marker).count();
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
                .map(|(key, value)| (key, value.to_owned()))
                .collect();
            let body = [&original[..span.start], &original[span.end..]].concat();
            Ok((body, managed))
        }
        _ => Err(SetupError::Invalid(
            "The MakeVN Compose port block in the environment file is malformed.".to_string(),
        )),
    }
}

fn rewrite_dotenv_ports(original: &str, managed: &BTreeMap<&str, String>) -> String {
    // Match whole assignments so a key-like line inside a quoted value is data.
    static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?m)^([ \t]*(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_]*)[ \t]*[=:][ \t]*)",
            r#"('(?:\\.|[^'\\])*'|"(?:\\.|[^"\\])*"|[^'"\r\n][^\r\n]*?|)"#,
            r"((?:[ \t]+#[^\r\n]*)?[ \t]*\r?)$",
        ))
        .expect("valid dotenv assignment pattern")
    });
    ASSIGNMENT
        .replace_all(original, |parts: &Captures<'_>| {
            if let Some(port) = managed.get(&parts[2]) {
                format!("{}{port}{}", &parts[1], &parts[4])
            } else {
                parts[0].to_owned()
            }
        })
        .into_owned()
}

fn temp_repo(name: &str) -> PathBuf {
    let stamp = format!("makevn-doctor-{}-{}", name, std::process::id());
    let path = std::env::temp_dir().join(stamp);
    fs::create_dir_all(&path).expect("temp repo");
    path
}

fn write_config(repo: &std::path::Path, text: &str) {
    fs::create_dir_all(repo.join(".makevn")).expect("state dir");
    fs::write(repo.join(".makevn/config"), text).expect("config");
}

fn sample_questions() -> Vec<Question> {
    vec![
        Question {
            id: String::from("boot_compose"),
            prompt: String::from("Which Docker Compose file should boot tests use?"),
            kind: QuestionKind::Choice,
            options: vec![
                OptionValue::Text(String::from("a/b.yml")),
                OptionValue::Text(String::from("none")),
            ],
            suggested: None,
        },
        Question {
            id: String::from("use_mvnd"),
            prompt: String::from("Use Maven Daemon?"),
            kind: QuestionKind::Boolean,
            options: vec![OptionValue::Boolean(true), OptionValue::Boolean(false)],
            suggested: None,
        },
    ]
}

#[test]
fn token_matches_the_legacy_python_encoder() {
    // Vectors produced by libexec/makevn/common/doctor_setup.py setup_token
    // with question() objects serialized through json.dumps(sort_keys=True).
    // Both paths are fixed and nonexistent, so Path.resolve() stays lexical
    // and the digests are identical on Linux and macOS.
    let repo = PathBuf::from("/nonexistent-makevn-token/repo with spaces");
    let token = setup_token(
        &repo,
        &sample_questions(),
        b"MAKEVN_COMPOSE_ENV_FILE=/x\npayload \"quotes\" are ok\n",
    );
    assert_eq!(
        token,
        "b09b68985adf5b9eeb13f31e58bfcc23dbb57d93f9f4d443a24013da4af0988a"
    );
    let accent = Question {
        id: String::from("p"),
        prompt: String::from("señal ñ 漢字"),
        kind: QuestionKind::String,
        options: Vec::new(),
        suggested: None,
    };
    let token = setup_token(
        &PathBuf::from("/nonexistent-makevn-token/café"),
        &[accent],
        b"",
    );
    assert_eq!(
        token,
        "7f7a677f8e1d6272d9cd290a2f7fa4fbb4e53702db4f23b77a2c5013da033ccb"
    );
}

#[test]
fn token_binds_the_real_worktree_path_after_resolution() {
    // A symlink to the same directory must hash to the canonical token:
    // fs::canonicalize is what binds the token to the worktree identity.
    let base = std::env::temp_dir().join(format!("makevn-token-{}", std::process::id()));
    fs::create_dir_all(&base).expect("temp repo");
    let repo = base.join("café");
    fs::create_dir_all(&repo).expect("accent dir");
    let link = base.join("link-to-repo");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&repo, &link).expect("symlink");
    let questions = sample_questions();
    let direct = setup_token(&repo, &questions, b"");
    #[cfg(unix)]
    {
        let through_link = setup_token(&link, &questions, b"");
        assert_eq!(direct, through_link);
    }
    #[cfg(not(unix))]
    {
        assert_eq!(direct, setup_token(&repo, &questions, b""));
    }
    fs::remove_dir_all(&base).expect("cleanup");
}

#[test]
fn update_preserves_unrelated_settings_and_comments() {
    let repo = temp_repo("preserve");
    write_config(
        &repo,
        "# header comment\nMAKEVN_COMPOSE_FILE='one.yml'\nMAKEVN_CRAP_THRESHOLD=\"8\"\nMAKEVN_RUN_CMD=mvn\n",
    );
    let original = fs::read(repo.join(".makevn/config")).expect("read");
    update_settings(
        &repo.join(".makevn/config"),
        &[("MAKEVN_COMPOSE_FILE", String::from("two.yml"))],
        Some(&original),
    )
    .expect("update");
    let text = fs::read_to_string(repo.join(".makevn/config")).expect("reread");
    assert_eq!(
        text,
        "# header comment\nMAKEVN_CRAP_THRESHOLD=\"8\"\nMAKEVN_RUN_CMD=mvn\nMAKEVN_COMPOSE_FILE=two.yml\n"
    );
}

#[test]
fn update_rejects_stale_bytes_without_writing() {
    let repo = temp_repo("stale");
    write_config(&repo, "MAKEVN_COMPOSE_FILE='one.yml'\n");
    let original = fs::read(repo.join(".makevn/config")).expect("read");
    fs::write(
        repo.join(".makevn/config"),
        "MAKEVN_COMPOSE_FILE='changed.yml'\n",
    )
    .expect("mutate");
    let error = update_settings(
        &repo.join(".makevn/config"),
        &[("MAKEVN_COMPOSE_FILE", String::from("two.yml"))],
        Some(&original),
    )
    .expect_err("stale");
    assert!(error.is_stale());
    assert_eq!(
        fs::read_to_string(repo.join(".makevn/config")).expect("intact"),
        "MAKEVN_COMPOSE_FILE='changed.yml'\n"
    );
}

#[test]
fn collected_questions_match_the_legacy_order_and_texts() {
    let inputs = QuestionInputs {
        boot_compose_candidates: "docker-compose.yml\ndocker-compose.test.yml",
        e2e_compose_candidates: "",
        suggested_health_url: "http://localhost:8080/actuator/health",
        karate_profile_candidates: "dev,qa",
        local_containers_pending: true,
        health_pending: true,
        profiles_pending: true,
        java_homes: "",
        java_recommended: "",
        java_details: "",
        mvnd_pending: true,
        mvnd_pin: "Maven Wrapper (mvnw): mvnw 3.9",
        karate_profiles_status: "missing",
        karate_profiles_value: "",
    };
    let questions = collect_questions(&inputs);
    let ids: Vec<&str> = questions
        .iter()
        .map(|question| question.id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![
            "boot_compose",
            "local_containers",
            "app_health_url",
            "karate_app_profiles",
            "use_mvnd"
        ]
    );
    let boot = questions.first().expect("boot question");
    assert_eq!(boot.kind, QuestionKind::Choice);
    assert_eq!(
        boot.options,
        vec![
            OptionValue::Text(String::from("docker-compose.yml")),
            OptionValue::Text(String::from("docker-compose.test.yml")),
            OptionValue::Text(String::from("none")),
        ]
    );
    let profiles = questions
        .iter()
        .find(|question| question.id == "karate_app_profiles")
        .expect("profiles question");
    assert_eq!(
        profiles.options,
        vec![OptionValue::Text(String::from("@auto"))]
    );

    let mut inputs = QuestionInputs {
        karate_profiles_status: "resolved",
        karate_profiles_value: "dev",
        ..inputs
    };
    let mut profiles = Vec::new();
    super::profiles_question(&mut profiles, &inputs);
    assert_eq!(profiles[0].options, vec![OptionValue::Text("@auto".into())]);
    assert_eq!(profiles[0].suggested, Some(OptionValue::Text("dev".into())));
    assert!(profiles[0].prompt.contains("Choose @auto"));

    let repo = std::path::Path::new(".");
    let mut answers = Map::new();
    answers.insert("karate_app_profiles".into(), json!("@auto"));
    assert_eq!(
        answer_updates(repo, &profiles, &answers).expect("automatic profile is offered"),
        vec![("MAKEVN_KARATE_APP_PROFILES", "@auto".into())]
    );

    inputs.karate_profiles_status = "ambiguous";
    profiles.clear();
    super::profiles_question(&mut profiles, &inputs);
    assert!(profiles[0].options.is_empty());
    assert_eq!(profiles[0].suggested, None);
    assert!(!profiles[0].prompt.contains("Choose @auto"));
    assert!(answer_updates(repo, &profiles, &answers).is_err());

    answers.insert("karate_app_profiles".into(), json!("dev,qa"));
    assert_eq!(
        answer_updates(repo, &profiles, &answers).expect("explicit profiles are accepted"),
        vec![("MAKEVN_KARATE_APP_PROFILES", "dev,qa".into())]
    );
}

#[test]
fn answers_require_pending_questions_or_preferences() {
    let repo = temp_repo("answers");
    let inputs = QuestionInputs {
        boot_compose_candidates: "docker-compose.yml",
        e2e_compose_candidates: "",
        suggested_health_url: "http://localhost:8080/actuator/health",
        karate_profile_candidates: "",
        local_containers_pending: false,
        health_pending: false,
        profiles_pending: false,
        java_homes: "",
        java_recommended: "",
        java_details: "",
        mvnd_pending: false,
        mvnd_pin: "",
        karate_profiles_status: "ambiguous",
        karate_profiles_value: "",
    };
    let questions = collect_questions(&inputs);
    let mut answers = Map::new();
    answers.insert(
        String::from("boot_compose"),
        Value::String(String::from("none")),
    );
    let updates = answer_updates(&repo, &questions, &answers).expect("updates");
    assert_eq!(updates, vec![("MAKEVN_COMPOSE_FILE", String::from("none"))]);
    answers.clear();
    answers.insert(String::from("use_mvnd"), Value::Bool(false));
    let error = answer_updates(&repo, &questions, &answers).expect_err("unknown");
    assert!(error.message().contains("unknown or no longer pending"));
    answers.clear();
    answers.insert(
        String::from("compose_project_scope"),
        Value::String(String::from("worktree")),
    );
    let updates = answer_updates(&repo, &questions, &answers).expect("preference");
    assert_eq!(
        updates,
        vec![("MAKEVN_COMPOSE_PROJECT_SCOPE", String::from("worktree"))]
    );
}

#[test]
fn preference_answers_validate_content() {
    let repo = temp_repo("preference-validation");
    fs::create_dir_all(&repo).expect("dir");
    let mut answers = Map::new();
    answers.insert(
        String::from("compose_env_file"),
        Value::String(String::from("missing.env")),
    );
    let error = answer_updates(&repo, &[], &answers).expect_err("missing env file");
    assert!(error.message().contains("must be an existing file"));
    answers.clear();
    answers.insert(
        String::from("kafka_bootstrap_servers"),
        Value::String(String::from("kafka:9092,other:bad")),
    );
    assert!(answer_updates(&repo, &[], &answers).is_err());
    assert!(parse_kafka_endpoints("host:9092,[::1]:9093").is_ok());
    assert!(valid_health_url("https://host/health"));
    assert!(!valid_health_url("https://ho st/health"));
    assert!(valid_profiles("dev,qa"));
    assert!(!valid_profiles("dev q a"));
}

#[test]
fn apply_refuses_unsupported_repos_and_init_recommendations() {
    let repo = temp_repo("apply-guards");
    write_config(&repo, "");
    let questions = sample_questions();
    let snapshot = super::SetupSnapshot::collect(&repo, questions);
    let token = snapshot.token();
    let mut answers = Map::new();
    answers.insert(
        String::from("boot_compose"),
        Value::String(String::from("none")),
    );
    let error = super::apply_answers(&snapshot, "unsupported", "", &token, &answers)
        .expect_err("unsupported");
    assert!(error.message().contains("No Maven project detected"));
    let error = super::apply_answers(&snapshot, "supported", "makevn init", &token, &answers)
        .expect_err("init pending");
    assert!(error.message().contains("initialization recommendation"));
}

#[test]
fn stale_request_token_blocks_answers_without_writes() {
    let repo = temp_repo("stale-token");
    write_config(&repo, "MAKEVN_COMPOSE_FILE='one.yml'\n");
    let snapshot = super::SetupSnapshot::collect(&repo, sample_questions());
    let mut answers = Map::new();
    answers.insert(
        String::from("boot_compose"),
        Value::String(String::from("none")),
    );
    let error =
        super::apply_answers(&snapshot, "supported", "", "deadbeef", &answers).expect_err("stale");
    assert!(error.is_stale());
    assert!(error.message().contains("ask the updated questions"));
    assert_eq!(
        fs::read_to_string(repo.join(".makevn/config")).expect("intact"),
        "MAKEVN_COMPOSE_FILE='one.yml'\n"
    );
}

#[test]
fn config_created_after_snapshot_requires_a_fresh_token() {
    let repo = temp_repo("missing-config-snapshot");
    let snapshot = super::SetupSnapshot::collect(&repo, sample_questions());
    let token = snapshot.token();
    write_config(&repo, "MAKEVN_USE_MVND=FALSE\n");
    let answers = serde_json::from_value(json!({"use_mvnd": true})).expect("answers");
    let error = super::apply_answers(&snapshot, "supported", "", &token, &answers)
        .expect_err("stale snapshot");
    assert!(error.is_stale());
    assert_eq!(
        fs::read_to_string(&snapshot.config_path).expect("unchanged config"),
        "MAKEVN_USE_MVND=FALSE\n"
    );
}

#[test]
fn apply_saves_answers_and_refreshes_the_token() {
    let repo = temp_repo("apply");
    write_config(&repo, "MAKEVN_COMPOSE_FILE='one.yml'\n# keep me\n");
    let snapshot = super::SetupSnapshot::collect(&repo, sample_questions());
    let mut answers = Map::new();
    answers.insert(
        String::from("boot_compose"),
        Value::String(String::from("none")),
    );
    let token = snapshot.token();
    super::apply_answers(&snapshot, "supported", "", &token, &answers).expect("apply");
    let text = fs::read_to_string(repo.join(".makevn/config")).expect("reread");
    assert_eq!(text, "# keep me\nMAKEVN_COMPOSE_FILE=none\n");
    let refreshed = super::SetupSnapshot::collect(&repo, sample_questions());
    assert_ne!(token, refreshed.token());
}

#[test]
fn compose_ports_require_a_validating_proposal() {
    let repo = temp_repo("ports");
    write_config(&repo, "");
    let snapshot = super::SetupSnapshot::collect(&repo, sample_questions());
    let token = snapshot.token();
    let mut alone = Map::new();
    alone.insert(String::from("compose_ports"), json!({"BOOT_PORT": 8080}));
    let mut mixed = Map::new();
    mixed.insert(String::from("compose_ports"), json!({"BOOT_PORT": 8080}));
    mixed.insert(
        String::from("boot_compose"),
        Value::String(String::from("none")),
    );
    let error =
        super::apply_answers(&snapshot, "supported", "", &token, &mixed).expect_err("mixed");
    assert!(error.message().contains("separately"));
    let error = super::apply_answers(
        &snapshot,
        "supported",
        "",
        &token,
        &Map::from_iter([(
            String::from("compose_ports"),
            json!({"1BAD": 8080, "PORT": 70000}),
        )]),
    )
    .expect_err("invalid names");
    assert!(error.message().contains("Invalid Compose port proposal"));
    let error = super::apply_answers(
        &snapshot,
        "supported",
        "",
        &token,
        &Map::from_iter([(String::from("compose_ports"), json!({"BOOT_PORT": 0}))]),
    )
    .expect_err("port range");
    assert!(error.message().contains("1 to 65535"));
    let error = super::apply_answers(&snapshot, "supported", "", &token, &alone)
        .expect_err("valid proposal awaits the integration layer");
    assert!(error.message().contains("not wired into this build layer"));
}

#[test]
fn boolean_answers_persist_true_false_or_empty() {
    let repo = temp_repo("boolean-persistence");
    fs::create_dir_all(&repo).expect("dir");
    let mut answers = Map::new();
    answers.insert(String::from("local_containers"), Value::Bool(false));
    let questions = vec![Question {
        id: String::from("local_containers"),
        prompt: String::from("use local containers?"),
        kind: crate::doctor_setup::QuestionKind::Boolean,
        options: vec![OptionValue::Boolean(true), OptionValue::Boolean(false)],
        suggested: None,
    }];
    let updates = answer_updates(&repo, &questions, &answers).expect("false answer");
    assert_eq!(updates, vec![("MAKEVN_LOCAL_CONTAINERS", String::new())]);
    answers.clear();
    answers.insert(String::from("use_mvnd"), Value::Bool(false));
    let mvnd = vec![Question {
        id: String::from("use_mvnd"),
        prompt: String::from("use mvnd?"),
        kind: crate::doctor_setup::QuestionKind::Boolean,
        options: vec![OptionValue::Boolean(true), OptionValue::Boolean(false)],
        suggested: None,
    }];
    let updates = answer_updates(&repo, &mvnd, &answers).expect("mvnd false");
    assert_eq!(updates, vec![("MAKEVN_USE_MVND", String::from("FALSE"))]);
}

#[test]
fn choice_answers_accept_compose_paths_and_reject_otherwise() {
    let repo = temp_repo("choice-paths");
    fs::create_dir_all(&repo).expect("dir");
    let compose = repo.join("docker-compose.yml");
    fs::write(&compose, "services: {}\n").expect("compose file");
    // Non-offered value outside the compose questions is rejected.
    let questions = vec![Question {
        id: String::from("karate_app_profiles"),
        prompt: String::from("profiles?"),
        kind: QuestionKind::Choice,
        options: vec![OptionValue::Text(String::from("@auto"))],
        suggested: None,
    }];
    let mut answers = Map::new();
    answers.insert(
        String::from("karate_app_profiles"),
        Value::String(String::from("dev")),
    );
    let error = answer_updates(&repo, &questions, &answers).expect_err("unoffered choice");
    assert!(error
        .message()
        .contains("must select a currently available option"));
    // Compose questions accept an absolute existing file without it being
    // offered, and reject a nonexistent absolute path with the path error.
    let compose_questions = vec![Question {
        id: String::from("boot_compose"),
        prompt: String::from("compose?"),
        kind: QuestionKind::Choice,
        options: vec![],
        suggested: None,
    }];
    let path_value = Value::String(compose.to_string_lossy().into_owned());
    let mut answers = Map::new();
    answers.insert(String::from("boot_compose"), path_value);
    let updates = answer_updates(&repo, &compose_questions, &answers).expect("existing path");
    assert_eq!(updates[0].1, compose.to_string_lossy());
    let mut answers = Map::new();
    answers.insert(
        String::from("boot_compose"),
        Value::String(String::from("/nonexistent/compose.yml")),
    );
    let error = answer_updates(&repo, &compose_questions, &answers).expect_err("missing file");
    assert!(error
        .message()
        .contains("requires an absolute path to an existing Compose file"));
    // Non-string answers keep the single-line string error.
    let mut answers = Map::new();
    answers.insert(String::from("boot_compose"), Value::Bool(true));
    assert!(answer_updates(&repo, &compose_questions, &answers).is_err());
}

#[test]
fn explicit_settings_cover_scope_kafka_and_multiline_guards() {
    let repo = temp_repo("explicit-settings");
    fs::create_dir_all(&repo).expect("dir");
    let mut answers = Map::new();
    answers.insert(
        String::from("compose_project_scope"),
        Value::String(String::from("worktree")),
    );
    let updates = answer_updates(&repo, &[], &answers).expect("worktree scope");
    assert_eq!(
        updates,
        vec![("MAKEVN_COMPOSE_PROJECT_SCOPE", String::from("worktree"))]
    );
    answers.clear();
    answers.insert(
        String::from("compose_project_scope"),
        Value::String(String::from("neither")),
    );
    let error = answer_updates(&repo, &[], &answers).expect_err("bad scope");
    assert!(error.message().contains("must be compose or worktree"));
    // Kafka endpoints: valid list, empty opt-out, invalid list, and the
    // single-line guard (an embedded newline never reaches the parser).
    answers.clear();
    answers.insert(
        String::from("kafka_bootstrap_servers"),
        Value::String(String::from("kafka:9092,[::1]:9093")),
    );
    let updates = answer_updates(&repo, &[], &answers).expect("kafka list");
    assert_eq!(
        updates,
        vec![(
            "MAKEVN_KAFKA_BOOTSTRAP_SERVERS",
            String::from("kafka:9092,[::1]:9093")
        )]
    );
    answers.clear();
    answers.insert(
        String::from("kafka_bootstrap_servers"),
        Value::String(String::new()),
    );
    let updates = answer_updates(&repo, &[], &answers).expect("empty opt-out");
    assert_eq!(updates[0].1, "");
    answers.clear();
    answers.insert(
        String::from("kafka_bootstrap_servers"),
        Value::String(String::from("host:notaport")),
    );
    assert!(answer_updates(&repo, &[], &answers).is_err());
    answers.clear();
    answers.insert(
        String::from("kafka_bootstrap_servers"),
        Value::String(String::from("host:9092\nhost2:9093")),
    );
    let error = answer_updates(&repo, &[], &answers).expect_err("multiline");
    assert!(error.message().contains("single-line"));
}

#[test]
fn compose_ports_validation_covers_every_rejection_branch() {
    let repo = temp_repo("ports-branches");
    write_config(&repo, "");
    let snapshot = super::SetupSnapshot::collect(&repo, Vec::new());
    let token = snapshot.token();
    let supported = "supported";
    // A non-object proposal is rejected before any name check.
    let error = super::apply_answers(
        &snapshot,
        supported,
        "",
        &token,
        &Map::from_iter([(String::from("compose_ports"), json!(8080))]),
    )
    .expect_err("non-object");
    assert!(error.message().contains("nonempty object mapping"));
    // An empty object is also rejected.
    let error = super::apply_answers(
        &snapshot,
        supported,
        "",
        &token,
        &Map::from_iter([(String::from("compose_ports"), json!({}))]),
    )
    .expect_err("empty object");
    assert!(error.message().contains("nonempty object mapping"));
    // A non-number value fails the type branch.
    let error = super::apply_answers(
        &snapshot,
        supported,
        "",
        &token,
        &Map::from_iter([(String::from("compose_ports"), json!({"BOOT": "8080"}))]),
    )
    .expect_err("non-number");
    assert!(error.message().contains("Invalid Compose port proposal"));
    // A float that is not exactly representable as u64 fails the as_u64 branch.
    let error = super::apply_answers(
        &snapshot,
        supported,
        "",
        &token,
        &Map::from_iter([(String::from("compose_ports"), json!({"BOOT": 80.5}))]),
    )
    .expect_err("fractional");
    assert!(error.message().contains("Invalid Compose port proposal"));
    // Port 65536 is out of range; 0 too.
    let error = super::apply_answers(
        &snapshot,
        supported,
        "",
        &token,
        &Map::from_iter([(String::from("compose_ports"), json!({"BOOT": 65536}))]),
    )
    .expect_err("too high");
    assert!(error.message().contains("1 to 65535"));
    // A name exported in the environment is rejected with the export error.
    std::env::set_var("MAKEVN_TEST_EXPORTED_PORT", "1");
    let error = super::apply_answers(
        &snapshot,
        supported,
        "",
        &token,
        &Map::from_iter([(
            String::from("compose_ports"),
            json!({"MAKEVN_TEST_EXPORTED_PORT": 8080}),
        )]),
    )
    .expect_err("exported");
    assert!(error
        .message()
        .contains("exported in the current environment"));
    std::env::remove_var("MAKEVN_TEST_EXPORTED_PORT");
}

#[test]
fn compose_port_block_rewrite_keeps_the_rest() {
    let ports =
        serde_json::from_value(json!({"BOOT_PORT": 9090, "KARATE_PORT": 8081})).expect("proposal");
    let original = "SERVICE_TOKEN=abc\n";
    let updated = compose_ports_file_text(original, &ports).expect("create block");
    assert_eq!(
        updated,
        "# BEGIN MAKEVN COMPOSE PORTS\nBOOT_PORT=9090\nKARATE_PORT=8081\n# END MAKEVN COMPOSE PORTS\nSERVICE_TOKEN=abc\n"
    );
    let ports = serde_json::from_value(json!({"BOOT_PORT": 7070})).expect("proposal");
    let second = compose_ports_file_text(&updated, &ports).expect("replace block");
    assert_eq!(second, updated.replace("BOOT_PORT=9090", "BOOT_PORT=7070"));

    for malformed in [
        "# BEGIN MAKEVN COMPOSE PORTS\n",
        "# BEGIN MAKEVN COMPOSE PORTS\nBOOT_PORT=\n# END MAKEVN COMPOSE PORTS\n",
        "# END MAKEVN COMPOSE PORTS\n# BEGIN MAKEVN COMPOSE PORTS\n",
    ] {
        assert!(compose_ports_file_text(malformed, &ports).is_err());
    }
}

#[test]
fn compose_port_rewrite_matches_python_dotenv_assignments() {
    let python_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../libexec/makevn/docker");
    let output = std::process::Command::new("python3")
        .current_dir(python_dir)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .args([
            "-c",
            r#"from port_config import file_with_ports
import json
fixture = b'export BOOT_PORT : \"7070\" # published\r\nBOOT_PORT=6060\nNOTE=\"untouched\nBOOT_PORT=5050\n\"\nURL=http://localhost:${BOOT_PORT}\n'
original = file_with_ports(fixture, {"BOOT_PORT": 8080, "KARATE_PORT": 8081})
updated = file_with_ports(original, {"BOOT_PORT": 9090})
print(json.dumps([original.decode(), updated.decode()]))
"#,
        ])
        .output()
        .expect("Python dotenv writer");
    assert!(output.status.success(), "{:?}", output.stderr);
    let [original, expected]: [String; 2] =
        serde_json::from_slice(&output.stdout).expect("Python dotenv output");
    let ports = serde_json::from_value(json!({"BOOT_PORT": 9090})).expect("proposal");
    assert_eq!(
        compose_ports_file_text(&original, &ports).expect("rewrite"),
        expected
    );
}

#[test]
fn python_json_control_escapes_match_legacy_token_bytes() {
    use sha2::{Digest, Sha256};

    let mut actual = Sha256::new();
    super::write_python_string(&mut actual, "\"\\\n\r\t\u{8}\u{c} café");
    assert_eq!(
        actual.finalize(),
        Sha256::digest(br#""\"\\\n\r\t\b\f caf\u00e9""#)
    );
}

#[test]
fn line_feed_splits_are_rejected_for_continuations() {
    let text = "A=1 \\\nB=2\n";
    assert!(crate::doctor_config::parse_state_text(text, "config").is_err());
}
