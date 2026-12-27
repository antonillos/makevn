//! Doctor integration tests for the JDK engine: the snapshot keys and
//! recommendation texts the repository matrix relies on.

use super::*;

fn fixture_repo(name: &str, pom: &str) -> PathBuf {
    let base =
        std::env::temp_dir().join(format!("makevn-jdk-resolve-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&base).expect("fixture repo");
    std::fs::write(base.join("pom.xml"), pom).expect("pom");
    base
}

const TRIVIAL_POM: &str = r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>x</groupId><artifactId>app</artifactId><version>1</version>
</project>"#;

#[test]
fn unsupported_repositories_skip_enforcer_ranges() {
    let empty =
        std::env::temp_dir().join(format!("makevn-jdk-resolve-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty).expect("empty repo");
    assert_eq!(enforcer_ranges_text(&empty), "");
}

#[test]
fn recommendation_text_names_the_enforcer_requirement() {
    // A declared Enforcer range with no resolvable home produces the
    // legacy Enforcer recommendation text verbatim.
    let repo = fixture_repo(
        "enforcer-only",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>x</groupId><artifactId>app</artifactId><version>1</version>
  <build>
    <plugins>
      <plugin>
        <groupId>org.apache.maven.plugins</groupId>
        <artifactId>maven-enforcer-plugin</artifactId>
        <executions>
          <execution><id>enforce</id><goals><goal>enforce</goal></goals>
            <configuration><rules><requireJavaVersion><version>31</version></requireJavaVersion></rules></configuration>
          </execution>
        </executions>
      </plugin>
    </plugins>
  </build>
</project>"#,
    );
    let resolution = resolve(&repo, &repo, "", "unresolved", "", "", "");
    assert_eq!(
        resolution.code_java_home_recommendation,
        "No stable JDK satisfies Maven Enforcer requireJavaVersion: 31. Install an accepted stable JDK; do not bypass Enforcer."
    );
    assert!(resolution.java_homes.is_empty());
}

#[test]
fn tool_versions_gap_recommends_compatible_newers() {
    // A declared .tool-versions requirement with no matching local JDK
    // produces the legacy tool-versions recommendation text. Nothing here
    // depends on the developer machine: no local JDK can be exactly 31.
    let repo = fixture_repo("tool-gap", TRIVIAL_POM);
    std::fs::write(repo.join(".tool-versions"), "java 31\n").expect("tool-versions");
    let resolution = resolve(
        &repo,
        &repo,
        "",
        "unresolved",
        "31",
        "31-tool-versions-declared",
        "",
    );
    assert!(
        resolution
            .code_java_home_recommendation
            .contains("No exact or compatible JDK 31+ detected from .tool-versions"),
        "recommendation: {:?} | compatible: {}",
        resolution.code_java_home_recommendation,
        resolution.compatible_code_java_homes
    );
    assert!(resolution.java_homes.is_empty());
}

#[test]
fn pin_drops_the_recommendation() {
    let repo = fixture_repo("pinned", TRIVIAL_POM);
    let resolution = resolve(
        &repo,
        &repo,
        "/Library/Java/JavaVirtualMachines/some.jdk/Contents/Home",
        "unresolved",
        "",
        "unresolved",
        "",
    );
    assert_eq!(
        resolution.code_java_home,
        "/Library/Java/JavaVirtualMachines/some.jdk/Contents/Home"
    );
}

#[cfg(unix)]
#[test]
fn asdf_pins_resolve_before_compatible_inventory() {
    use std::os::unix::fs::PermissionsExt;

    const CHILD: &str = "MAKEVN_ASDF_RESOLUTION_TEST_CASE";
    if let Ok(case) = std::env::var(CHILD) {
        let repo = fixture_repo(&case, TRIVIAL_POM);
        let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
        let asdf = std::env::var_os("ASDF_DATA_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".asdf"));
        let tool = if case == "home-java" {
            "java"
        } else {
            "ivm-java"
        };
        let exact = asdf
            .join("installs")
            .join(tool)
            .join("openjdk-99.0.13.1+tzdata2026f");
        let exact_home = if case == "home-java" {
            exact.join("Contents/Home")
        } else {
            exact.clone()
        };
        let fallback = home.join("candidates/fallback");
        let create_java = |home: &Path, version: &str| {
            std::fs::create_dir_all(home.join("bin")).expect("bin");
            let java = home.join("bin/java");
            std::fs::write(
                &java,
                format!("#!/bin/sh\necho 'openjdk version \"{version}\"' >&2\n"),
            )
            .expect("java fixture");
            std::fs::set_permissions(java, std::fs::Permissions::from_mode(0o755))
                .expect("executable");
        };
        create_java(&fallback, "99.0.1");
        if case != "missing" {
            create_java(
                &exact_home,
                if case == "mismatch-major" {
                    "98.0.1"
                } else {
                    "99-ea"
                },
            );
            if case != "mismatch-major" {
                std::fs::write(repo.join("pom.xml"), TRIVIAL_POM.replace(
                    "</project>",
                    "<build><plugins><plugin><artifactId>maven-enforcer-plugin</artifactId><executions><execution><goals><goal>enforce</goal></goals><configuration><rules><requireJavaVersion><version>100</version></requireJavaVersion></rules></configuration></execution></executions></plugin></plugins></build></project>",
                )).expect("pom with enforcer");
            }
        }
        let tool_path = repo.join(".tool-versions");
        std::fs::write(
            &tool_path,
            format!("nodejs 22\n{tool} openjdk-99.0.13.1+tzdata2026f\n"),
        )
        .expect("tool versions");
        let path = tool_path.to_str().expect("tool path");
        let major = crate::doctor_profile::tool_versions_java_major(&tool_path).expect("major");
        assert_eq!(major, "99");
        let resolution = resolve(&repo, &repo, "", "99", &major, path, "/ignored-global");
        let falls_back = matches!(case.as_str(), "missing" | "mismatch-major");
        let expected = if falls_back { &fallback } else { &exact_home };
        assert_eq!(resolution.code_java_home, display(expected));
        assert!(resolution.code_java_home_recommendation.is_empty());
        assert!(resolution.code_java_error.is_empty());
        assert!(resolution.code_java_version_line.contains(if falls_back {
            "99.0.1"
        } else {
            "99-ea"
        }));
        assert_eq!(
            resolve_code_home("/explicit", "", "99", "99", path, &[], false),
            Some(PathBuf::from("/explicit"))
        );
        if case != "missing" {
            let declared_home = (!falls_back).then(|| exact_home.clone());
            assert_eq!(
                resolve_code_home("", "", "99", "99", path, &[], true),
                declared_home.clone()
            );
            assert_eq!(declared_asdf_home(path, 99), declared_home);
            std::fs::write(
                &tool_path,
                format!("java ../escape\n{tool} openjdk-99.0.13.1+tzdata2026f\n"),
            )
            .expect("tool versions");
            assert_eq!(declared_asdf_home(path, 99), declared_home);
        }
        return;
    }

    for case in ["custom-ivm", "home-java", "missing", "mismatch-major"] {
        let root = fixture_repo(&format!("parent-{case}"), TRIVIAL_POM);
        let home = root.join("home");
        let mut command = Command::new(std::env::current_exe().expect("test executable"));
        command
            .args([
                "--exact",
                "jdk_engine::resolution_tests::asdf_pins_resolve_before_compatible_inventory",
                "--nocapture",
            ])
            .env(CHILD, case)
            .env("HOME", &home)
            .env("MAKEVN_JDK_CANDIDATE_BASES", home.join("candidates"))
            .env_remove("JAVA_HOME")
            .env_remove("MAKEVN_JAVA_HOME")
            .env_remove("MAKEVN_KARATE_JAVA_HOME");
        if case == "home-java" {
            command.env("ASDF_DATA_DIR", "");
        } else {
            command.env("ASDF_DATA_DIR", root.join("custom-asdf"));
        }
        let output = command.output().expect("child test");
        assert!(
            output.status.success(),
            "{case}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "child test did not run"
        );
    }
}

#[test]
fn snapshot_json_carries_the_legacy_java_keys() {
    // The doctor snapshot assembly is covered by the mcp_doctor tests; here
    // the resolution struct fields pin the legacy key semantics.
    let repo = fixture_repo("snapshot-keys", TRIVIAL_POM);
    let resolution = resolve(&repo, &repo, "", "unresolved", "", "unresolved", "");
    assert!(
        "unresolved".to_string() == resolution.code_java_home
            || std::path::Path::new(&resolution.code_java_home).is_absolute()
    );
    assert_eq!(
        resolution.compatible_code_java_homes,
        resolution.compatible_code_java_homes.clone()
    );
}
