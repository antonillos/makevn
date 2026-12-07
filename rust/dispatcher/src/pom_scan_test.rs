use super::has_http_server;
use std::fs;
use std::path::PathBuf;

fn temp_repo(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("makevn-pom-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).expect("repo");
    path
}

fn write_pom(repo: &std::path::Path, module: &str, body: &str) {
    let directory = if module.is_empty() {
        repo.to_path_buf()
    } else {
        repo.join(module)
    };
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("pom.xml"), body).unwrap();
}

#[test]
fn detects_server_dependencies_in_the_root_pom() {
    let repo = temp_repo("web");
    write_pom(
        &repo,
        "",
        "<project><dependencies><dependency><groupId>org.springframework.boot</groupId>\
         <artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></project>",
    );
    assert!(has_http_server(&repo, false));
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn module_walking_finds_nested_server_dependencies() {
    let repo = temp_repo("modules");
    write_pom(
        &repo,
        "",
        "<project><modules><module>boot</module></modules></project>",
    );
    write_pom(
        &repo,
        "boot",
        "<project><dependencies><dependency>\
         <groupId>io.quarkus</groupId><artifactId>quarkus-rest</artifactId>\
         </dependency></dependencies></project>",
    );
    assert!(has_http_server(&repo, false));
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn actuator_only_checks_target_the_actuator_artifact() {
    let repo = temp_repo("actuator");
    write_pom(
        &repo,
        "",
        "<project><dependencies><dependency>\
         <groupId>org.springframework.boot</groupId>\
         <artifactId>spring-boot-starter-actuator</artifactId>\
         </dependency></dependencies></project>",
    );
    assert!(has_http_server(&repo, true));
    assert!(!has_http_server(&temp_repo("actuator-only-empty"), true));
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn test_scope_dependencies_do_not_signal_the_app() {
    let repo = temp_repo("test-scope");
    write_pom(
        &repo,
        "",
        "<project><dependencies><dependency>\
         <groupId>org.springframework.boot</groupId>\
         <artifactId>spring-boot-starter-web</artifactId>\
         <scope>test</scope></dependency></dependencies></project>",
    );
    assert!(!has_http_server(&repo, false));
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn inactive_profiles_do_not_add_dependencies() {
    let repo = temp_repo("inactive-profile");
    write_pom(
        &repo,
        "",
        "<project><profiles><profile><id>web</id>\
         <dependencies><dependency>\
         <groupId>org.springframework.boot</groupId>\
         <artifactId>spring-boot-starter-web</artifactId>\
         </dependency></dependencies></profile></profiles></project>",
    );
    assert!(!has_http_server(&repo, false));
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn detects_only_direct_dependencies_of_applicable_sections() {
    let repo = temp_repo("dependency-sections");
    let web = "<dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies>";
    for body in [
        format!("<dependencyManagement>{web}</dependencyManagement>"),
        format!("<build><plugins><plugin>{web}</plugin></plugins></build>"),
        format!("<profiles><profile><activation><activeByDefault>true</activeByDefault></activation><dependencyManagement>{web}</dependencyManagement></profile></profiles>"),
        format!("<dependencyManagement>{}</dependencyManagement>{web}", web.replace("</dependency>", "<scope>test</scope></dependency>")),
    ] {
        write_pom(&repo, "", &format!("<project>{body}</project>"));
        assert!(!has_http_server(&repo, false), "{body}");
    }

    write_pom(&repo, "", &format!(
        "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><profiles><profile><activation><activeByDefault> true </activeByDefault></activation>{web}</profile></profiles></project>"
    ));
    assert!(has_http_server(&repo, false));
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn missing_poms_are_reported_as_serverless() {
    let repo = temp_repo("empty");
    assert!(!has_http_server(&repo, false));
    fs::remove_dir_all(repo).unwrap();
}
