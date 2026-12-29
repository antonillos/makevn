use super::SelectedTest;
use crate::agent_test_fixture::Fixture;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

fn selected(base: &Path) -> SelectedTest<'_> {
    SelectedTest {
        base,
        module: OsStr::new(""),
        boot_module: OsStr::new("boot"),
        name: OsStr::new("SampleTest"),
        selector: OsStr::new("app.SampleTest#check,app.SampleTest$*#check"),
        integration: false,
        fast: false,
        executable: OsStr::new("/example/wrapper path/mvnw"),
        containers: OsStr::new("true"),
        cli_flags: OsStr::new("-B	-nsu -T 2"),
        prop_flags: OsStr::new("-Dcustom=value -Dmaven.build.cache.enabled=false"),
        extra: &[],
    }
}

#[test]
fn selected_unit_preserves_argv_boundaries_and_flag_order() {
    let extra = [
        OsString::from("-Dvalue=a b"),
        OsString::new(),
        OsString::from_vec(vec![0xff]),
    ];
    let mut plan = selected(Path::new("/example/project directory"));
    plan.extra = &extra;
    let argv = plan.argv().unwrap();
    assert_eq!(
        &argv[..argv.len() - extra.len()],
        [
            "/example/wrapper path/mvnw",
            "-B",
            "-nsu",
            "-T",
            "2",
            "-f",
            "/example/project directory/pom.xml",
            "test",
            "-Dcustom=value",
            "-Dmaven.build.cache.enabled=false",
            "-Dtest=app.SampleTest#check,app.SampleTest$*#check",
            "-Dfailsafe.failIfNoSpecifiedTests=false",
            "-Dsurefire.failIfNoSpecifiedTests=false",
            "-Dsurefire.testFailureIgnore=false",
        ]
    );
    assert_eq!(&argv[argv.len() - extra.len()..], &extra);
}

#[test]
fn selected_integration_plans_reactor_and_checks_fast_outputs() {
    let fixture = Fixture::new();
    let mut plan = selected(&fixture.0);
    plan.integration = true;
    plan.module = OsStr::new("data access");
    plan.selector = OsStr::new("app.SampleIT,app.OtherIT");
    let argv = plan.argv().unwrap();
    assert_eq!(
        &argv[..3],
        ["env", "LOCAL_CONTAINERS=true", "/example/wrapper path/mvnw"]
    );
    assert_eq!(
        &argv[9..14],
        [
            "-pl",
            "data access",
            "-am",
            "test-compile",
            "failsafe:integration-test"
        ]
    );
    assert!(argv.contains(&"-Dit.test=app.SampleIT,app.OtherIT".into()));
    assert!(!argv.contains(&"-Dsurefire.testFailureIgnore=false".into()));

    plan.fast = true;
    assert!(plan
        .argv()
        .unwrap_err()
        .contains("boot module not compiled (boot)"));
    fs::create_dir_all(fixture.0.join("boot/target/classes")).unwrap();
    assert!(plan
        .argv()
        .unwrap_err()
        .contains("test classes not compiled for data access"));
    fs::create_dir_all(fixture.0.join("data access/target/test-classes")).unwrap();
    let argv = plan.argv().unwrap();
    assert_eq!(argv[12], "failsafe:integration-test");
    assert!(!argv.contains(&"test-compile".into()));
}

#[test]
fn selected_fast_unit_requires_only_test_classes() {
    let fixture = Fixture::new();
    let mut plan = selected(&fixture.0);
    plan.fast = true;
    assert!(plan
        .argv()
        .unwrap_err()
        .contains("test classes not compiled for root project"));
    fs::create_dir_all(fixture.0.join("target/test-classes")).unwrap();
    assert_eq!(plan.argv().unwrap()[7], "surefire:test");
}

#[test]
fn selected_flags_append_required_options_after_first_profile_line() {
    let mut plan = selected(Path::new("/example"));
    plan.cli_flags = OsStr::new("-B\n-e");
    plan.prop_flags = OsStr::new("-Done=true\n-Dtwo=true");
    assert_eq!(
        plan.argv().unwrap(),
        [
            "/example/wrapper path/mvnw",
            "-B",
            "-nsu",
            "-f",
            "/example/pom.xml",
            "test",
            "-Done=true",
            "-Dtest=app.SampleTest#check,app.SampleTest$*#check",
            "-Dfailsafe.failIfNoSpecifiedTests=false",
            "-Dsurefire.failIfNoSpecifiedTests=false",
            "-Dmaven.build.cache.enabled=false",
            "-Dsurefire.testFailureIgnore=false",
        ]
    );
}

#[test]
fn selected_planner_rejects_missing_protocol_fields() {
    assert_eq!(
        super::plan(&[]).unwrap_err(),
        "invalid selected-test planner arguments"
    );
}
