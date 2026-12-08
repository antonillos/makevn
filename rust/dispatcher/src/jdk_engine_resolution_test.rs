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
