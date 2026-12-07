use super::karate_scope_lines;

#[test]
fn karate_jobs_collect_env_and_steps() {
    let text = "jobs:\n  karate:\n    env:\n      SPRING_PROFILES_ACTIVE: local\n\
                   steps:\n      - run: ./mvnw verify\n  build:\n    run: ./mvnw test\n";
    let scopes = karate_scope_lines(text);
    assert!(scopes
        .iter()
        .any(|(_, line)| line.contains("SPRING_PROFILES_ACTIVE")));
}

#[test]
fn non_karate_jobs_do_not_contribute_evidence() {
    let text = "jobs:\n  build:\n    env:\n      SPRING_PROFILES_ACTIVE: local\n\
                steps:\n      - run: makevn verify-ut\n";
    assert!(karate_scope_lines(text).is_empty());
}

#[test]
fn unrecognized_layouts_carry_no_profile_evidence() {
    let text = "jobs:\n  karate: &anchor\n    steps: [run]\n";
    let scopes = karate_scope_lines(text);
    assert!(!scopes
        .iter()
        .any(|(_, line)| line.contains("SPRING_PROFILES_ACTIVE")));
}

#[test]
fn karate_command_steps_collect_the_job_lines() {
    let text = "jobs:\n  release:\n    name: Release build\n    steps:\n      \
                - run: makevn karate-test\n";
    let scopes = karate_scope_lines(text);
    assert!(scopes.iter().any(|(_, line)| line.contains("karate-test")));
}
#[test]
fn workflow_level_env_is_inherited_by_karate_jobs() {
    let text = "name: CI\nenv:\n  MAKEVN_GLOBAL: yes\njobs:\n  karate:\n    steps:\n      - run: makevn karate-test\n";
    let scopes = karate_scope_lines(text);
    assert!(
        scopes
            .iter()
            .any(|(_, line)| line.contains("MAKEVN_GLOBAL")),
        "{scopes:?}"
    );
}
