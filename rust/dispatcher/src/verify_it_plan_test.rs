use super::*;

fn make_plan(args: &[&str]) -> Vec<OsString> {
    plan(&args.iter().map(OsString::from).collect::<Vec<_>>()).unwrap()
}

#[test]
fn workflow_reuses_tokens_and_replaces_ci_project_and_goal() {
    let argv = make_plan(&[
        "/checkout with spaces",
        "/path to/mvnw",
        "true",
        "workflow",
        "./mvnw -f ci/pom.xml -B install --file ci/second.xml -DskipUTs -DskipIT=false -Dmaven.build.cache.enabled=true -Dkeep=x",
        "-Dmessage=two words",
        "",
    ]);

    assert_eq!(
        argv,
        [
            "env",
            "LOCAL_CONTAINERS=true",
            "/path to/mvnw",
            "-f",
            "/checkout with spaces/pom.xml",
            "-B",
            "verify",
            "-DskipUTs",
            "-Dkeep=x",
            "-Dmaven.build.cache.enabled=false",
            "-Dmessage=two words",
            "",
        ]
    );
}

#[test]
fn fallback_filters_properties_and_adds_coverage_and_it_defaults() {
    let argv = make_plan(&[
        "/checkout",
        "mvn",
        "",
        "fallback",
        "-B  -nsu",
        "-Dkeep=yes -DskipUTs -Dmaven.build.cache.enabled=true -Dsecret=${{secrets.TOKEN}}",
        "-Djacoco.skip=false -Dkeep=yes -Dsecret=${{secrets.COVERAGE}}",
        "-Dliteral=$(never-execute)",
        "-Dlines=one\ntwo",
    ]);

    assert_eq!(
        argv,
        [
            "mvn",
            "-B",
            "-nsu",
            "-f",
            "/checkout/pom.xml",
            "verify",
            "-Dkeep=yes",
            "-DskipUTs",
            "-Djacoco.skip=false",
            "-Dskip.unit.tests=true",
            "-DfailIfNoTests=false",
            "-Dmaven.test.failure.ignore=false",
            "-Dmaven.build.cache.enabled=false",
            "-Dliteral=$(never-execute)",
            "-Dlines=one\ntwo",
        ]
    );
}

#[test]
fn malformed_planner_requests_are_rejected() {
    assert!(plan(&[]).is_err());
    let args = ["base", "mvn", "", "fallback"].map(OsString::from);
    assert!(plan(&args).is_err());
}

fn run_shell(helper: &str) -> std::process::Output {
    let mut script = String::from(
        r#"source "$1"
makevn_die() { printf '%s\n' "$1" >&2; exit 1; }
MAKEVN_RUST_RUNTIME="$BASH"
"#,
    );
    script.push_str(helper);
    std::process::Command::new("bash")
        .args([
            "-c",
            &script,
            "verify-it-test",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../libexec/makevn/common/java_maven.sh"
            ),
        ])
        .output()
        .unwrap()
}

#[test]
fn shell_reads_exact_argument_boundaries_and_partial_failure_status() {
    let output = run_shell(
        r#"
run() {
  local -a maven_args=()
  makevn_read_maven_plan -c 'printf "%s\0" "mvn" "" "-Dmessage=two words"'
  printf "%s\0" "${maven_args[@]}"
  local rc=0
  makevn_read_maven_plan -c 'printf "%s\0" "partial"; exit 17' || rc=$?
  return "$rc"
}
run
"#,
    );
    assert_eq!(output.stdout, b"mvn\x00\x00-Dmessage=two words\x00");
    assert_eq!(output.status.code(), Some(17));
}

#[test]
fn shell_rejects_empty_and_malformed_planner_responses() {
    for (command, message) in [
        ("true", "returned no arguments"),
        ("printf partial", "returned an invalid status"),
    ] {
        let output = run_shell(&format!("makevn_read_maven_plan -c '{command}'"));
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
    }
}

#[test]
fn legacy_workflow_verify_propagates_maven_failure_when_errexit_is_suppressed() {
    let output = run_shell(
        r#"
unset MAKEVN_NATIVE_MAVEN_PLANS
makevn_load_profile() { :; }
makevn_effective_local_containers() { printf '%s' true; }
makevn_load_isolated_ports() { :; }
makevn_boot_compose_file_path() { :; }
makevn_detect_verify_it_workflow_invocation() { printf '%s' './mvnw -f ci/pom.xml install -DskipUTs'; }
makevn_detect_maven_base_path() { printf '%s' '/checkout with spaces'; }
makevn_maven_executable() { printf '%s' mvnw; }
makevn_run_logged_in_context() { printf '%s\0' "${@:7}"; return 17; }
rc=0
makevn_run_verify_it_goal /checkout verify-it '-Dmessage=two words' || rc=$?
exit "$rc"
"#,
    );
    assert_eq!(
        output.stdout,
        b"env\x00LOCAL_CONTAINERS=true\x00mvnw\x00-f\x00/checkout with spaces/pom.xml\x00verify\x00-DskipUTs\x00-Dmaven.build.cache.enabled=false\x00-Dmessage=two words\x00"
    );
    assert_eq!(output.status.code(), Some(17));
}
