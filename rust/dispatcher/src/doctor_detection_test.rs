use super::{
    dependency_is_actuator, dependency_is_http_server, find_compose_files, is_valid_profile_list,
    line_is_karate_command, line_is_karate_label, pom_has_app_packaging_signal, profile_hits,
    ComposeKind,
};
use std::fs;
use std::path::PathBuf;

fn temp_repo(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("makevn-detect-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).expect("repo");
    path
}

#[test]
fn compose_boot_walk_prunes_e2e_and_karate() {
    let repo = temp_repo("boot-walk");
    for path in [
        "a/docker-compose.yml",
        "e2e/docker-compose.yml",
        "karate/docker-compose.yml",
        "b/docker-compose.yaml",
    ] {
        fs::create_dir_all(repo.join(path).parent().unwrap()).unwrap();
        fs::write(repo.join(path), "services: {}\n").unwrap();
    }
    let found = find_compose_files(&repo, ComposeKind::Boot);
    let mut names: Vec<String> = found
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            String::from("docker-compose.yaml"),
            String::from("docker-compose.yml")
        ]
    );
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn compose_e2e_walk_only_scans_the_karate_roots() {
    let repo = temp_repo("e2e-walk");
    for path in ["e2e/a/docker-compose.yml", "boot/docker-compose.yml"] {
        fs::create_dir_all(repo.join(path).parent().unwrap()).unwrap();
        fs::write(repo.join(path), "services: {}\n").unwrap();
    }
    let found = find_compose_files(&repo, ComposeKind::E2e);
    assert_eq!(found.len(), 1);
    assert!(found[0].to_string_lossy().contains("e2e/a"));
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn compose_deduplicates_resolved_links() {
    let repo = temp_repo("link-dedupe");
    fs::create_dir_all(repo.join("real")).unwrap();
    fs::write(repo.join("real/docker-compose.yml"), "services: {}\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(repo.join("real"), repo.join("alias")).unwrap();
    let found = find_compose_files(&repo, ComposeKind::Boot);
    assert_eq!(found.len(), 1);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn server_plugins_and_dependencies_match_the_legacy_sets() {
    for artifact in [
        "spring-boot-starter-web",
        "spring-boot-starter-webflux",
        "quarkus-rest",
        "quarkus-resteasy-reactive",
        "micronaut-http-server-netty",
    ] {
        assert!(dependency_is_http_server(artifact), "{artifact}");
    }
    for artifact in [
        "spring-boot-starter",
        "spring-boot-starter-data-jpa",
        "quarkus-scheduler",
    ] {
        assert!(!dependency_is_http_server(artifact), "{artifact}");
    }
    assert!(dependency_is_actuator("spring-boot-starter-actuator"));
    assert!(!dependency_is_actuator("spring-boot-starter-web"));
}

#[test]
fn packaging_signals_recognize_launcher_poms() {
    for text in [
        "<artifactId>spring-boot-maven-plugin</artifactId>",
        "<mainClass>com.app.Main</mainClass>",
        "<mainClassName>com.app.Main</mainClassName>",
    ] {
        assert!(pom_has_app_packaging_signal(text), "{text}");
    }
    assert!(!pom_has_app_packaging_signal(
        "<artifactId>maven-compiler-plugin</artifactId>"
    ));
}

#[test]
fn profile_values_parse_and_validate() {
    let hits = profile_hits("      SPRING_PROFILES_ACTIVE: local,standalone");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].value, "local,standalone");
    assert!(hits[0].valid);

    for line in [
        "SPRING_PROFILES_ACTIVE: 'local'",
        "SPRING_PROFILES_ACTIVE: \"local\"",
        "SPRING_PROFILES_ACTIVE = local # workflow comment",
    ] {
        let quoted = profile_hits(line);
        assert_eq!(quoted.len(), 1, "{line}");
        assert_eq!(quoted[0].value, "local");
        assert!(quoted[0].valid);
    }
    let quoted = profile_hits("run: ./mvnw test '--spring.profiles.active=it'");
    assert!(quoted.iter().any(|hit| hit.value == "it"));

    let dynamic = profile_hits("env:\n  SPRING_PROFILES_ACTIVE: ${params.profiles}");
    assert!(dynamic
        .iter()
        .any(|hit| !hit.valid && hit.value.starts_with('$')));

    assert!(!profile_hits("SPRING_PROFILES_ACTIVE_X: local")
        .iter()
        .any(|hit| hit.value == "local"));
    assert!(is_valid_profile_list("a,b-c_d.e"));
    assert!(!is_valid_profile_list("a b"));
    assert!(!is_valid_profile_list(",a"));
}

#[test]
fn karate_labels_and_commands_follow_the_legacy_rules() {
    assert!(line_is_karate_label("karate"));
    assert!(line_is_karate_label("Karate E2E"));
    assert!(!line_is_karate_label("karatejs"));
    assert!(!line_is_karate_label("restart"));
    for command in [
        "./mvnw verify -f karate/pom.xml",
        "- run: makevn karate-test",
        "makevn karate-all --tag smoke",
    ] {
        assert!(line_is_karate_command(command), "{command}");
    }
    assert!(!line_is_karate_command("./mvnw verify"));
    assert!(!line_is_karate_command("makevn verify-ut"));
}
