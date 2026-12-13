use crate::doctor_config::update_settings;
use crate::doctor_setup::{
    answer_updates, collect_questions, parse_kafka_endpoints, setup_token, valid_health_url,
    valid_profiles, OptionValue, Question, QuestionInputs, QuestionKind,
};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::PathBuf;

const PORT_BLOCK_FOOTER: &str = "# END MAKEVN COMPOSE PORTS";
fn compose_ports_file_text(
    original: &str,
    ports: &serde_json::Map<String, Value>,
) -> Result<String, super::SetupError> {
    super::compose_ports_file_text(original, ports)
}

/// The cross-suite lock serializing environment-sensitive tests: these
/// compose flows read process variables like MAKEVN_COMPOSE_ENV_FILE while
/// other tests mutate them.
fn env_sensitive_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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
    alone.insert(String::from("compose_ports"), json!({"BOOT_PORT": 36511}));
    let mut mixed = Map::new();
    mixed.insert(String::from("compose_ports"), json!({"BOOT_PORT": 36511}));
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
    let _guard = env_sensitive_guard();
    // A valid proposal in a repository without any Compose stack binds
    // nothing and is rejected with the legacy message; the env file never
    // appears. The stack-driven write is covered by the MCP smoke. The
    // injected runner resolves both stacks without publishing the port.
    let fake = crate::compose_docker::chain_fixtures::fake_chain(
        &serde_json::json!({"services": {}}),
        &[],
    );
    let _fake = crate::compose_docker::chain_fixtures::Scoped::install(fake);
    let error = super::apply_answers(&snapshot, "supported", "", &token, &alone)
        .expect_err("no available stack binds the proposal");
    assert!(
        error
            .message()
            .contains("not published by the selected Compose stacks"),
        "{error:?}"
    );
    assert!(!repo.join(".env").exists());
}

#[test]
fn compose_ports_rejects_config_alias_and_invalid_utf8() {
    let repo = temp_repo("ports-preserve-bytes");
    write_config(&repo, "");
    let mut snapshot = super::SetupSnapshot::collect(&repo, Vec::new());
    snapshot.compose_env_file = String::from(".makevn/../.makevn/config");
    let proposal = json!({"MAKEVN_TEST_PORT_UNEXPORTED": 32123});
    assert!(super::apply_compose_ports(&snapshot, &proposal).is_err());
    snapshot.compose_env_file.clear();
    let bytes = b"OTHER=\xff\n";
    fs::write(repo.join(".env"), bytes).unwrap();
    assert!(super::apply_compose_ports(&snapshot, &proposal).is_err());
    assert_eq!(fs::read(repo.join(".env")).unwrap(), bytes);
    fs::remove_dir_all(&repo).ok();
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

#[test]
fn compose_env_file_answer_rejects_the_config_selection_itself() {
    let repo = temp_repo("env-answer-guards");
    write_config(&repo, "");
    let _guard = env_sensitive_guard();

    // An existing regular file is accepted.
    fs::write(repo.join("custom.env"), "OTHER=1\n").unwrap();
    let saved = super::compose_env_file_update(&repo, "compose_env_file", &json!("custom.env"))
        .expect("existing selection");
    assert_eq!(saved, ("MAKEVN_COMPOSE_ENV_FILE", "custom.env".to_string()),);

    // Selecting the config itself or an equivalent path is refused.
    std::os::unix::fs::symlink(repo.join(".makevn/config"), repo.join("config-link")).unwrap();
    for value in [".makevn/config", ".makevn/../.makevn/config", "config-link"] {
        let error = super::compose_env_file_update(&repo, "compose_env_file", &json!(value))
            .expect_err("config-pointed selection");
        assert!(
            error.message().contains("other than .makevn/config"),
            "{value}: {error:?}"
        );
    }

    fs::remove_dir_all(&repo).ok();
}

#[test]
fn compose_env_file_path_rejects_the_config_and_non_regular_files() {
    let repo = temp_repo("env-path-guards");
    write_config(&repo, "MAKEVN_COMPOSE_ENV_FILE=custom.env\n");
    let snapshot = super::SetupSnapshot::collect(&repo, sample_questions());
    assert_eq!(snapshot.compose_env_file, "custom.env");

    // A config-pointing selection is refused.
    fs::write(
        repo.join(".makevn/config"),
        "MAKEVN_COMPOSE_ENV_FILE=.makevn/config\n",
    )
    .unwrap();
    let pointing = super::SetupSnapshot::collect(&repo, sample_questions());
    let error = super::apply_compose_ports(&pointing, &json!({"BOOT_PORT": 36511}))
        .expect_err("config-pointed env file");
    assert!(
        error.message().contains("other than .makevn/config"),
        "{error:?}"
    );

    // A directory target never receives the block.
    fs::create_dir_all(repo.join(".makevn/env-dir")).unwrap();
    fs::write(
        repo.join(".makevn/config"),
        "MAKEVN_COMPOSE_ENV_FILE=.makevn/env-dir\n",
    )
    .unwrap();
    let directory = super::SetupSnapshot::collect(&repo, sample_questions());
    let error = super::apply_compose_ports(&directory, &json!({"BOOT_PORT": 36511}))
        .expect_err("directory env file");
    assert!(error.message().contains("regular file"), "{error:?}");
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn compose_env_publish_rejects_racing_changes_and_keeps_the_mode() {
    use std::os::unix::fs::PermissionsExt;

    let repo = temp_repo("env-publish");
    write_config(&repo, "");
    let _guard = env_sensitive_guard();
    // The stack publishes the proposed port, so the injected chain can
    // validate it in any environment; the MCP smoke covers a real engine.
    fs::write(
        repo.join("docker-compose.yml"),
        "services:\n  db:\n    image: postgres:16-alpine\n    ports:\n      - \"${BOOT_PORT:-36511}:5432\"\n",
    )
    .unwrap();
    let env = repo.join(".env");
    fs::write(&env, "OTHER=1\n").unwrap();
    fs::set_permissions(&env, std::fs::Permissions::from_mode(0o640)).unwrap();

    // The injected chain publishes every proposed port and keeps the
    // engine free of conflicting containers; the MCP smoke covers a real
    // engine end to end.
    let model = serde_json::json!({"services": {"db": {"ports": [
        {"mode": "ingress", "target": 5432, "published": "${BOOT_PORT}", "protocol": "tcp"}
    ]}}});
    let _fake = crate::compose_docker::chain_fixtures::Scoped::install(
        crate::compose_docker::chain_fixtures::fake_chain(&model, &[]),
    );

    let snapshot = super::SetupSnapshot::collect(&repo, sample_questions());
    let token = snapshot.token();
    let answers = Map::from_iter([(String::from("compose_ports"), json!({"BOOT_PORT": 36511}))]);
    super::apply_answers(&snapshot, "supported", "", &token, &answers).expect("apply");
    let text = fs::read_to_string(&env).unwrap();
    assert!(text.contains("BOOT_PORT=36511\n"), "{text}");
    assert!(text.contains("OTHER=1\n"), "{text}");
    let mode = fs::metadata(&env).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640, "the previous mode is preserved");

    // A second application updates the block in place, keeping the unmanaged bytes.
    let ported = Map::from_iter([(String::from("compose_ports"), json!({"BOOT_PORT": 9090}))]);
    let refreshed = super::SetupSnapshot::collect(&repo, sample_questions());
    let token = refreshed.token();
    super::apply_answers(&refreshed, "supported", "", &token, &ported).expect("reapply");
    let text = fs::read_to_string(&env).unwrap();
    assert!(text.contains("BOOT_PORT=9090\n"), "{text}");
    assert!(text.contains("OTHER=1\n"), "{text}");
    assert_eq!(text.matches("BOOT_PORT=").count(), 1, "{text}");
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn restore_env_bytes_removes_only_the_written_first_time_file() {
    let repo = temp_repo("restore-absent");
    write_config(&repo, "");
    let env = repo.join(".env");
    let candidate = super::VerifiedCandidate {
        path: env.clone(),
        content: String::from("A=1\n"),
        original: Vec::new(),
        originally_absent: true,
        verified: Ok(Vec::new()),
    };
    // A first-time file is removed only while it still holds the write.
    fs::write(&env, b"A=1\n").unwrap();
    super::restore_env_bytes(&candidate).expect("remove");
    assert!(!env.exists());
    // A concurrent replacement stays.
    fs::write(&env, b"OTHER=2\n").unwrap();
    super::restore_env_bytes(&candidate).expect("keep foreign");
    assert_eq!(fs::read(&env).unwrap(), b"OTHER=2\n");
    // An existing file restores the original bytes with the CAS guard.
    let existing = super::VerifiedCandidate {
        path: env.clone(),
        content: String::from("A=1\n"),
        original: b"BEFORE=0\n".to_vec(),
        originally_absent: false,
        verified: Ok(Vec::new()),
    };
    fs::write(&env, b"A=1\n").unwrap();
    super::restore_env_bytes(&existing).expect("restore");
    assert_eq!(fs::read(&env).unwrap(), b"BEFORE=0\n");
    // A file already moved past the write is left alone.
    fs::write(&env, b"LATER=3\n").unwrap();
    super::restore_env_bytes(&existing).expect("skip moved");
    assert_eq!(fs::read(&env).unwrap(), b"LATER=3\n");
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn port_report_returns_only_rejected_proposals() {
    let invalid = super::SetupError::Invalid(String::from("reason"));
    assert!(invalid.port_report().is_none());
    let stale = super::SetupError::Stale(String::from("s"));
    assert!(stale.port_report().is_none());
    let rejected = super::rejected_proposal_error(&[]);
    let report = rejected.port_report().expect("report");
    assert_eq!(report["status"], json!("rejected"));
    assert_eq!(report["conflicts"], json!([]));
}
