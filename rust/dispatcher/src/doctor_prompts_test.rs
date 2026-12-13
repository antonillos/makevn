//! Tests for the interactive prompt flow: legacy wording, retry loops,
//! gating, and rejected answers leaving settings unchanged.
use crate::doctor_cli::answer_pending;
use crate::doctor_core::DoctorDiagnosis;
use crate::doctor_prompts::{
    PendingDecisions, PromptFlow, PromptIo, pending_decisions, prompting_allowed, read_answer,
};
use std::fs;
use std::path::PathBuf;

/// A scripted session: queued stdin lines and collected stderr output.
struct ScriptedIo {
    answers: std::collections::VecDeque<String>,
    output: String,
}

impl ScriptedIo {
    fn new(answers: &[&str]) -> Self {
        Self {
            answers: answers.iter().map(|answer| String::from(*answer)).collect(),
            output: String::new(),
        }
    }
}

impl PromptIo for ScriptedIo {
    fn read_line(&mut self) -> Option<String> {
        self.answers.pop_front()
    }

    fn write(&mut self, text: &str) {
        self.output.push_str(text);
    }

    fn transcript(&self) -> String {
        self.output.clone()
    }
}

fn temp_repo(name: &str) -> PathBuf {
    let stamp = format!("makevn-prompts-{}-{}", name, std::process::id());
    let path = std::env::temp_dir().join(stamp);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(path.join(".makevn")).expect("temp repo");
    fs::write(
        path.join(".makevn/config"),
        "# keep\nOTHER=\"keep\"\nMAKEVN_CODE_JAVA_HOME=\"\"\n",
    )
    .expect("config");
    path
}

fn written_config(repo: &PathBuf) -> String {
    fs::read_to_string(repo.join(".makevn/config")).expect("config after answers")
}

#[test]
fn gating_rejects_compact_and_non_terminal_streams() {
    assert!(!prompting_allowed(true, false, true));
    assert!(!prompting_allowed(false, true, false));
    assert!(prompting_allowed(false, true, true));
}

#[test]
fn read_answer_trims_line_endings_and_reports_eof() {
    let mut lines = std::io::Cursor::new("  yes\r\n/no Conejo\n");
    assert_eq!(read_answer(&mut lines).as_deref(), Some("  yes"));
    assert_eq!(read_answer(&mut lines).as_deref(), Some("/no Conejo"));
    assert_eq!(read_answer(&mut lines), None);
}

#[test]
fn pending_every_decision_answers_in_snapshot_order() {
    let repo = temp_repo("pending-full");
    let pending = PendingDecisions {
        boot_candidates: vec![PathBuf::from("boot-a.yml"), PathBuf::from("boot-b.yml")],
        e2e_candidates: vec![PathBuf::from("e2e-a.yml"), PathBuf::from("e2e-b.yml")],
        local_containers: true,
        health: true,
        health_detected: true,
        suggested_health_url: String::from("http://localhost:8080/health"),
        karate_profiles: true,
        karate_candidates: String::from("standalone"),
        karate_profiles_value: String::from("standalone"),
        karate_profiles_source: String::from("config (MAKEVN_KARATE_APP_PROFILES)"),
        java_homes: vec![String::from("/jdks/25.0.2"), String::from("/jdks/25.0.3")],
        java_details: vec![
            String::from("/jdks/25.0.2: openjdk version 25.0.2"),
            String::from("/jdks/25.0.3: openjdk version 25.0.3"),
        ],
        java_recommended: String::from("/jdks/25.0.2"),
    };
    let mut session = flow(&repo, &["1", "2", "1", "", "standalone", "1"]);
    assert!(session.run_pending(&pending).expect("all answered"));
    let transcript = flow_output(&session);
    assert!(
        transcript.contains("Multiple docker-compose.yml files found."),
        "{transcript}"
    );
    assert!(
        transcript.contains("Multiple e2e docker-compose.yml files found."),
        "{transcript}"
    );
    assert!(
        transcript.contains("Use LOCAL_CONTAINERS=TRUE"),
        "{transcript}"
    );
    assert!(
        transcript.contains("Detected app health URL"),
        "{transcript}"
    );
    assert!(
        transcript.contains("Karate Spring profiles: standalone"),
        "{transcript}"
    );
    assert!(
        transcript.contains("Source: config (MAKEVN_KARATE_APP_PROFILES)"),
        "{transcript}"
    );
    assert!(transcript.contains("Which compatible JDK"), "{transcript}");
    let config = written_config(&repo);
    assert!(
        config.contains("MAKEVN_COMPOSE_FILE=boot-a.yml"),
        "{}",
        config
    );
    assert!(
        config.contains("MAKEVN_E2E_COMPOSE_FILE=e2e-b.yml"),
        "{}",
        config
    );
    assert!(
        config.contains("MAKEVN_LOCAL_CONTAINERS=TRUE"),
        "{}",
        config
    );
    assert!(
        config.contains("MAKEVN_APP_HEALTH_URL=http://localhost:8080/health"),
        "{}",
        config
    );
    assert!(
        config.contains("MAKEVN_KARATE_APP_PROFILES=standalone"),
        "{}",
        config
    );
    assert!(
        config.contains("MAKEVN_CODE_JAVA_HOME=/jdks/25.0.2"),
        "{}",
        config
    );
}

#[test]
fn pending_no_questions_reports_no_prompt() {
    let repo = temp_repo("pending-none");
    let pending = PendingDecisions {
        boot_candidates: Vec::new(),
        e2e_candidates: Vec::new(),
        local_containers: false,
        health: false,
        health_detected: false,
        suggested_health_url: String::new(),
        karate_profiles: false,
        karate_candidates: String::new(),
        karate_profiles_value: String::new(),
        karate_profiles_source: String::new(),
        java_homes: Vec::new(),
        java_details: Vec::new(),
        java_recommended: String::new(),
    };
    let mut session = flow(&repo, &[]);
    assert!(!session.run_pending(&pending).expect("no questions"));
}

#[test]
fn pending_eof_leaves_every_setting_untouched() {
    let repo = temp_repo("pending-eof");
    let before = written_config(&repo);
    let pending = PendingDecisions {
        boot_candidates: vec![PathBuf::from("boot-a.yml"), PathBuf::from("boot-b.yml")],
        e2e_candidates: vec![PathBuf::from("e2e-a.yml"), PathBuf::from("e2e-b.yml")],
        local_containers: true,
        health: true,
        health_detected: false,
        suggested_health_url: String::from("http://localhost:8080/health"),
        karate_profiles: true,
        karate_candidates: String::from("standalone"),
        karate_profiles_value: String::from("standalone"),
        karate_profiles_source: String::new(),
        java_homes: vec![String::from("/jdks/25.0.2"), String::from("/jdks/25.0.3")],
        java_details: vec![
            String::from("/jdks/25.0.2: openjdk version 25.0.2"),
            String::from("/jdks/25.0.3: openjdk version 25.0.3"),
        ],
        java_recommended: String::from("/jdks/25.0.2"),
    };
    let mut session = flow(&repo, &[]);
    assert!(!session.run_pending(&pending).expect("eof skips all"));
    assert_eq!(written_config(&repo), before);
}

#[test]
fn compose_menu_p_path_accepts_only_absolute_existing_files() {
    let repo = temp_repo("compose-p");
    let real = format!("{}/.makevn/config", repo.display());
    let candidates = vec![PathBuf::from("a/b.yml"), PathBuf::from("b/boot.yml")];
    // Relative path is rejected and the menu reprompts.
    let mut rejected = flow(&repo, &["p", ".makevn/config", "1"]);
    rejected
        .compose_menu("Select:", &candidates, "MAKEVN_COMPOSE_FILE")
        .expect("eventual numbered selection");
    assert!(
        flow_output(&rejected).contains("Absolute Compose file path: "),
        "{}",
        flow_output(&rejected)
    );
    assert!(
        written_config(&repo).contains("MAKEVN_COMPOSE_FILE=a/b.yml"),
        "{}",
        written_config(&repo)
    );
    // An absolute existing file persists verbatim.
    let mut accepted = flow(&repo, &["p", &real]);
    accepted
        .compose_menu("Select:", &candidates, "MAKEVN_E2E_COMPOSE_FILE")
        .expect("absolute path accepted");
    let config = written_config(&repo);
    assert!(
        config.contains(&format!("MAKEVN_E2E_COMPOSE_FILE={real}")),
        "{}",
        config
    );
}

#[test]
fn compose_menu_selects_a_candidate_then_none() {
    let repo = temp_repo("compose-first");
    let candidates = vec![PathBuf::from("a/b.yml"), PathBuf::from("b/boot.yml")];
    let mut first = flow(&repo, &["2"]);
    first
        .compose_menu("Select boot:", &candidates, "MAKEVN_COMPOSE_FILE")
        .expect("first menu");
    assert!(first.prompted());
    assert!(
        written_config(&repo).contains("MAKEVN_COMPOSE_FILE=b/boot.yml"),
        "{}",
        written_config(&repo)
    );
    let mut none_flow = flow(&repo, &["0"]);
    none_flow
        .compose_menu("Select boot:", &candidates, "MAKEVN_COMPOSE_FILE")
        .expect("none branch");
    assert!(none_flow.prompted());
    assert!(
        written_config(&repo).contains("MAKEVN_COMPOSE_FILE=none"),
        "{}",
        written_config(&repo)
    );
    assert!(flow_output(&none_flow).contains("  [1] a/b.yml"));
    assert!(flow_output(&none_flow).contains("  [0] None"));
}

#[test]
fn compose_menu_repeats_invalid_selections_then_accepts() {
    let repo = temp_repo("compose-retry");
    let candidates = vec![PathBuf::from("a/b.yml"), PathBuf::from("b/boot.yml")];
    let mut session = flow(&repo, &["9", "banana", "1"]);
    session
        .compose_menu("Select boot:", &candidates, "MAKEVN_COMPOSE_FILE")
        .expect("eventual");
    assert_eq!(
        flow_output(&session)
            .matches("Invalid selection. Try again.")
            .count(),
        2
    );
    assert!(
        written_config(&repo).contains("MAKEVN_COMPOSE_FILE=a/b.yml"),
        "{}",
        written_config(&repo)
    );
}

#[test]
fn compose_menu_skips_single_candidate_and_eof() {
    let repo = temp_repo("compose-skip");
    let mut session = flow(&repo, &[]);
    session
        .compose_menu(
            "Select:",
            &[PathBuf::from("only.yml")],
            "MAKEVN_COMPOSE_FILE",
        )
        .expect("single candidate skip");
    assert!(!session.prompted());
    session
        .compose_menu(
            "Select:",
            &[PathBuf::from("one.yml"), PathBuf::from("two.yml")],
            "MAKEVN_COMPOSE_FILE",
        )
        .expect("eof skip");
}

#[test]
fn local_containers_menu_persists_yes_and_repeats_invalid() {
    let repo = temp_repo("local-yes");
    let mut session = flow(&repo, &["3", "1"]);
    session.local_containers_menu().expect("eventual yes");
    assert!(
        written_config(&repo).contains("MAKEVN_LOCAL_CONTAINERS=TRUE"),
        "{}",
        written_config(&repo)
    );
    assert_eq!(
        flow_output(&session)
            .matches("Invalid selection. Try again.")
            .count(),
        1
    );
}

#[test]
fn local_containers_menu_persists_no_as_empty() {
    let repo = temp_repo("local-no");
    let mut session = flow(&repo, &["2"]);
    session.local_containers_menu().expect("no branch");
    assert!(
        written_config(&repo).contains("MAKEVN_LOCAL_CONTAINERS="),
        "{}",
        written_config(&repo)
    );
}

#[test]
fn health_prompt_confirms_edits_and_skips() {
    let repo = temp_repo("health-confirm");
    let mut confirm = flow(&repo, &[""]);
    confirm
        .health_prompt(true, "http://localhost:8080/health")
        .expect("empty confirms");
    assert!(confirm.prompted());
    assert!(
        written_config(&repo).contains("MAKEVN_APP_HEALTH_URL=http://localhost:8080/health"),
        "{}",
        written_config(&repo)
    );

    let edited_repo = temp_repo("health-edit");
    let mut edited = flow(&edited_repo, &["http://localhost:9000/health"]);
    edited
        .health_prompt(true, "http://localhost:8080/health")
        .expect("edited");
    assert!(edited.prompted());
    assert!(
        written_config(&edited_repo).contains("MAKEVN_APP_HEALTH_URL=http://localhost:9000/health"),
        "{}",
        written_config(&edited_repo)
    );

    let skip_repo = temp_repo("health-skip");
    let mut skip = flow(&skip_repo, &["skip"]);
    skip.health_prompt(false, "http://x").expect("skip");
    assert!(!skip.prompted());
    assert!(written_config(&skip_repo).contains("OTHER=\"keep\""));
}

#[test]
fn health_prompt_repeats_invalid_input_without_writing() {
    let repo = temp_repo("health-invalid");
    let before = written_config(&repo);
    let mut session = flow(
        &repo,
        &["file:///health", "http://a/b c", "http://ok/health"],
    );
    session
        .health_prompt(true, "http://localhost:8080/health")
        .expect("eventual valid");
    assert_eq!(
        flow_output(&session).matches("Invalid health URL").count(),
        2
    );
    assert!(
        written_config(&repo).contains("MAKEVN_APP_HEALTH_URL=http://ok/health"),
        "{}",
        written_config(&repo)
    );
    assert_ne!(written_config(&repo), before);
}

#[test]
fn profiles_prompt_prefills_confirms_and_rejects_dynamic() {
    let repo = temp_repo("profiles-confirm");
    let mut confirm = flow(&repo, &[""]);
    confirm
        .profiles_prompt("standalone, ci", "standalone", "CI: workflow")
        .expect("prefilled confirm");
    assert!(confirm.prompted());
    assert!(
        written_config(&repo).contains("MAKEVN_KARATE_APP_PROFILES=standalone"),
        "{}",
        written_config(&repo)
    );

    let reject_repo = temp_repo("profiles-reject");
    let before = written_config(&reject_repo);
    let mut reject = flow(&reject_repo, &["${DYNAMIC}", "standalone,ci"]);
    reject
        .profiles_prompt("standalone", "standalone", "CI")
        .expect("eventual valid");
    assert!(flow_output(&reject).contains("Invalid profiles"));
    assert!(
        written_config(&reject_repo).contains("MAKEVN_KARATE_APP_PROFILES=standalone,ci"),
        "{}",
        written_config(&reject_repo)
    );
    assert_ne!(written_config(&reject_repo), before);

    let skip_repo = temp_repo("profiles-skip");
    let mut skip = flow(&skip_repo, &["skip"]);
    skip.profiles_prompt("candidates", "detected", "CI")
        .expect("skip");
    assert!(!skip.prompted());
}

#[test]
fn profiles_prompt_typed_skip_leaves_configuration_unchanged() {
    let repo = temp_repo("profiles-typed-skip");
    let before = written_config(&repo);
    let mut session = flow(&repo, &["skip"]);
    session
        .profiles_prompt("candidates", "detected", "CI")
        .expect("typed skip");
    assert!(!session.prompted());
    assert_eq!(written_config(&repo), before);
}

#[test]
fn profiles_prompt_empty_confirm_of_skip_default_leaves_configuration_unchanged() {
    // Regression: with no detected value the editable default is "skip";
    // confirming it with Enter must persist nothing, like the legacy
    // !=skip guard after the editable default resolves.
    let repo = temp_repo("profiles-default-skip");
    let before = written_config(&repo);
    let mut session = flow(&repo, &[""]);
    session
        .profiles_prompt("standalone", "", "CI")
        .expect("empty confirms the skip default");
    assert!(!session.prompted(), "skip default never persists");
    assert_eq!(written_config(&repo), before);
}

#[test]
fn health_prompt_shows_not_verified_wording_for_suggested_urls() {
    let repo = temp_repo("health-not-detected");
    let mut session = flow(&repo, &[""]);
    session
        .health_prompt(false, "http://localhost:8080/health")
        .expect("suggested URL confirmed");
    let transcript = flow_output(&session);
    assert!(
        transcript.contains(
            "No application health URL detected. Suggested URL (not verified): http://localhost:8080/health"
        ),
        "{transcript}"
    );
    assert!(
        !transcript.contains("Detected app health URL"),
        "{transcript}"
    );
    assert!(
        written_config(&repo).contains("MAKEVN_APP_HEALTH_URL=http://localhost:8080/health"),
        "{}",
        written_config(&repo)
    );

    let detected_repo = temp_repo("health-detected-wording");
    let mut detected = flow(&detected_repo, &[""]);
    detected
        .health_prompt(true, "http://localhost:8080/health")
        .expect("detected URL confirmed");
    let detected_transcript = flow_output(&detected);
    assert!(
        detected_transcript.contains("Detected app health URL: http://localhost:8080/health"),
        "{detected_transcript}"
    );
    assert!(
        !detected_transcript.contains("not verified"),
        "{detected_transcript}"
    );
}

#[test]
fn java_menu_picks_indexed_homes_and_repeats_invalid() {
    let repo = temp_repo("java-menu");
    let homes = [String::from("/jdks/25.0.2"), String::from("/jdks/25.0.3")];
    let mut session = flow(&repo, &["5", "2"]);
    session
        .java_menu(
            &homes,
            &[
                String::from("/jdks/25.0.2: openjdk version 25.0.2"),
                String::from("/jdks/25.0.3: openjdk version 25.0.3"),
            ],
            "/jdks/25.0.2",
        )
        .expect("second home");
    let transcript = flow_output(&session);
    assert!(
        transcript.contains("Recommended (lowest compatible major): /jdks/25.0.2"),
        "{transcript}"
    );
    // Legacy wording: every candidate line carries the version suffix.
    assert!(
        transcript.contains("  [1] /jdks/25.0.2 (openjdk version 25.0.2)"),
        "{transcript}"
    );
    assert!(
        transcript.contains("  [2] /jdks/25.0.3 (openjdk version 25.0.3)"),
        "{transcript}"
    );
    assert!(transcript.contains("Invalid selection. Try again."));

    // Without detail entries the lines stay bare, never "( )".
    let plain_repo = temp_repo("java-menu-plain");
    let mut plain = flow(&plain_repo, &["1"]);
    plain
        .java_menu(&homes, &[], "/jdks/25.0.2")
        .expect("menu without details");
    assert!(flow_output(&plain).contains("  [1] /jdks/25.0.2\n"));
    assert!(!flow_output(&plain).contains(" ()"));
    assert!(
        written_config(&repo).contains("MAKEVN_CODE_JAVA_HOME=/jdks/25.0.3"),
        "{}",
        written_config(&repo)
    );
}

#[test]
fn eof_stops_every_menu_without_answers() {
    let repo = temp_repo("eof");
    let before = written_config(&repo);
    let mut session = flow(&repo, &[]);
    session
        .java_menu(&[String::from("/j")], &[], "/j")
        .expect("eof java");
    session
        .profiles_prompt("c", "detected", "CI")
        .expect("eof profiles");
    session.local_containers_menu().expect("eof local");
    session
        .compose_menu(
            "Select:",
            &[PathBuf::from("one"), PathBuf::from("two")],
            "MAKEVN_COMPOSE_FILE",
        )
        .expect("eof compose");
    assert!(!session.prompted());
    assert_eq!(written_config(&repo), before);
}

#[test]
fn accepted_answer_persists_and_leaves_other_settings_intact() {
    let repo = temp_repo("persist");
    let mut session = flow(&repo, &["http://localhost/health"]);
    session
        .health_prompt(true, "http://localhost:8080/health")
        .expect("accepted answer");
    let text = written_config(&repo);
    assert!(
        text.contains("MAKEVN_APP_HEALTH_URL=http://localhost/health"),
        "{text}"
    );
    assert!(text.contains("OTHER=\"keep\""), "{text}");
}

fn flow(repo: &std::path::Path, answers: &[&str]) -> PromptFlow {
    PromptFlow::new(Box::new(ScriptedIo::new(answers)), repo)
}

fn flow_output(flow: &PromptFlow) -> String {
    flow.io.transcript()
}

/// A repository whose two discovered boot Compose files make the boot
/// selection pending, the cheapest real pending question.
fn repo_with_ambiguous_boot_compose(name: &str) -> PathBuf {
    let repo = temp_repo(name);
    fs::create_dir(repo.join("a")).expect("compose directory");
    fs::write(
        repo.join("a/docker-compose.yml"),
        "services: {}
",
    )
    .expect("first compose");
    fs::write(
        repo.join("docker-compose.yml"),
        "services: {}
",
    )
    .expect("second compose");
    repo
}

fn collected_diagnosis(repo: &std::path::Path) -> DoctorDiagnosis {
    DoctorDiagnosis::collect_with_progress(repo, false, |_| Ok(()))
        .expect("diagnosis with pending questions")
}

#[test]
fn answer_pending_answers_and_refreshes_the_diagnosis() {
    let repo = repo_with_ambiguous_boot_compose("answer-pending");
    let mut diagnosis = collected_diagnosis(&repo);
    assert!(!pending_decisions(&mut diagnosis).boot_candidates.is_empty());
    let mut refreshes = Vec::new();
    answer_pending(
        &mut diagnosis,
        &repo,
        Box::new(ScriptedIo::new(&["1"])),
        &mut |title| {
            refreshes.push(String::from(title));
            Ok(())
        },
    )
    .expect("answered pending question");
    let config = written_config(&repo);
    assert!(config.contains("MAKEVN_COMPOSE_FILE="), "{}", config);
    assert!(!refreshes.is_empty(), "answered run re-collects");
    // The re-collected diagnosis no longer asks the answered question.
    assert!(pending_decisions(&mut diagnosis).boot_candidates.is_empty());
}

#[test]
fn answer_pending_eof_keeps_the_diagnosis_and_config_untouched() {
    let repo = repo_with_ambiguous_boot_compose("answer-eof");
    let before = written_config(&repo);
    let mut diagnosis = collected_diagnosis(&repo);
    let mut refreshes = Vec::new();
    answer_pending(
        &mut diagnosis,
        &repo,
        Box::new(ScriptedIo::new(&[])),
        &mut |title| {
            refreshes.push(String::from(title));
            Ok(())
        },
    )
    .expect("eof skips the questions");
    assert!(refreshes.is_empty(), "no answer means no re-collection");
    assert_eq!(written_config(&repo), before);
    assert!(!pending_decisions(&mut diagnosis).boot_candidates.is_empty());
}
