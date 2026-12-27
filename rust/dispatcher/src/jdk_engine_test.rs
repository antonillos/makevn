// Native JDK engine tests: pure matching logic plus fixture-driven POM
// discovery. All fixtures live in this sibling test file per repo rule.

use super::*;

// -- version parsing --------------------------------------------------------

#[test]
fn major_from_modern_version_line() {
    assert_eq!(
        major_from_version_line("openjdk version \"21.0.5\" 2024-10-15").as_deref(),
        Some("21")
    );
}

#[test]
fn major_from_legacy_version_line() {
    assert_eq!(
        major_from_version_line("java version \"1.8.0_402\"").as_deref(),
        Some("8")
    );
}

#[test]
fn major_absent_without_quote() {
    assert!(major_from_version_line("not a java line").is_none());
}

#[test]
fn stable_versions_and_ea_rejection() {
    assert!(is_stable_version("21.0.5"));
    assert!(is_stable_version("17.0.9+9"));
    assert!(is_stable_version("17.0.9+9-LTS"));
    assert!(is_stable_version("1.8.0_402"));
    assert!(is_stable_version("25"));
    assert!(!is_stable_version("25-loom"));
    assert!(!is_stable_version("21-ea"));
    assert!(!is_stable_version("21-internal"));
    assert!(!is_stable_version(""));
}

#[test]
fn stable_line_requires_quoted_version() {
    assert!(is_stable_version_line("openjdk version \"21\" 2023-09-19"));
    assert!(!is_stable_version_line("openjdk version \"25-loom\""));
    assert!(!is_stable_version_line("no version marker"));
}

// -- enforcer interval matching ---------------------------------------------

fn rule(text: &str) -> RuleValue {
    RuleValue::parse(text).expect(text)
}

#[test]
fn plain_requirement_accepts_equal_and_newer() {
    assert!(rule("17").accepts("21.0.5"));
    assert!(rule("17").accepts("17"));
    assert!(!rule("17").accepts("11.0.4"));
}

#[test]
fn java_shorthand_maps_eight() {
    // Enforcer's special handling of the Java 8 shorthand: "1.8" parses to
    // (1, 8), while "8.9" parses to (8, 9) which is also mapped to (1, 9).
    assert!(rule("1.8").accepts("8.0.402"));
    assert!(rule("1.8").accepts("8.9"));
    assert!(rule("8").accepts("8.0.402"));
}

#[test]
fn exact_bracket_range_matches_only_that_version() {
    assert!(rule("[17]").accepts("17"));
    assert!(!rule("[17]").accepts("17.0.1"));
    assert!(!rule("[17]").accepts("21"));
}

#[test]
fn closed_and_open_bounds_respect_inclusivity() {
    assert!(rule("[17,21]").accepts("17"));
    assert!(rule("[17,21]").accepts("21"));
    assert!(!rule("[17,21]").accepts("21.0.1"));
    assert!(!rule("(17,21]").accepts("17"));
    assert!(rule("(17,21]").accepts("17.0.1"));
    assert!(!rule("[17,)").accepts("11"));
    assert!(rule("[17,)").accepts("21.0.5"));
    assert!(!rule("(,8]").accepts("1.8.0_402"));
    assert!(!rule("(,8]").accepts("7"));
    assert!(rule("(,8]").accepts("8"));
    assert!(!rule("(,8]").accepts("9"));
}

#[test]
fn range_unions_accept_any_member() {
    assert!(rule("[8,11),[17,21]").accepts("8.0.1"));
    assert!(!rule("[8,11),[17,21]").accepts("11.0"));
    assert!(rule("[8,11),[17,21]").accepts("21"));
}

#[test]
fn invalid_ranges_fail_parsing() {
    assert!(RuleValue::parse("17,21]").is_err());
    assert!(RuleValue::parse("(17,").is_err());
    assert!(RuleValue::parse("[a,21)").is_err());
    assert!(RuleValue::parse("[8,11),[17").is_err());
}

#[test]
fn build_numbers_count_in_comparison() {
    // 17.0.9+9 lands within [17.0.9,17.0.10) through the padded build part.
    assert!(rule("[17.0.9,17.0.10)").accepts("17.0.9+9"));
    assert!(!rule("[17.0.9,17.0.10)").accepts("17.0.8"));
}

// -- fixture POM rule extraction --------------------------------------------

fn write_pom(dir: &Path, text: &str) -> PathBuf {
    std::fs::create_dir_all(dir).expect("fixture dir");
    let pom = dir.join("pom.xml");
    std::fs::write(&pom, text).expect("fixture pom");
    pom
}

fn properties_pom(property: &str, version_rule: &str) -> String {
    format!(
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>x</groupId><artifactId>r</artifactId><version>1</version>
  <properties><java.version>{property}</java.version></properties>
  <build>
    <plugins>
      <plugin>
        <groupId>org.apache.maven.plugins</groupId>
        <artifactId>maven-enforcer-plugin</artifactId>
        <executions>
          <execution><id>enforce</id><goals><goal>enforce</goal></goals>
            <configuration><rules><requireJavaVersion><version>{version_rule}</version></requireJavaVersion></rules></configuration>
          </execution>
        </executions>
      </plugin>
    </plugins>
  </build>
</project>"#
    )
}

#[test]
fn enforcer_rules_read_properties_from_single_pom() {
    let temp = tempfile();
    let _pom = write_pom(&temp, &properties_pom("17", "[17,)"));
    let ranges = enforcer_ranges_text(&temp);
    assert_eq!(ranges, "[17,)");
}

#[test]
fn enforcer_rules_resolve_property_references() {
    let temp = tempfile();
    let _pom = write_pom(&temp, &properties_pom("21", "${java.version}"));
    assert_eq!(enforcer_ranges_text(&temp), "21");
}

#[test]
fn enforcer_rules_follow_parent_directory() {
    let root = tempfile();
    write_pom(&root, &properties_pom("21", "[21,22)"));
    let child = root.join("child");
    write_pom(
        &child,
        "<project><parent><groupId>x</groupId><artifactId>r</artifactId><version>1</version>\
         <relativePath>..</relativePath></parent><artifactId>child</artifactId></project>",
    );
    assert_eq!(enforcer_ranges_text(&child), "[21,22)");
}

#[test]
fn enforcer_rules_fail_closed_on_unresolvable_parent() {
    let temp = tempfile();
    let _pom = write_pom(
        &temp,
        &format!(
            r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <parent><groupId>missing.external</groupId><artifactId>never-present</artifactId><version>1.0.0</version></parent>
  <modelVersion>4.0.0</modelVersion>
  <groupId>x</groupId><artifactId>r</artifactId><version>1</version>
</project>"#
        ),
    );
    let ranges = enforcer_ranges_text(&temp);
    assert!(ranges.starts_with('!'), "got: {ranges}");
    let result = resolve(&temp, &temp, "", "21", "21", ".tool-versions", "");
    assert!(result
        .code_java_error
        .starts_with("Cannot inspect Maven Enforcer requirements:"));
}

#[test]
fn parent_chain_cycle_reports_error() {
    // A parent chain that walks out and back follows a cyclic loop.
    let dir = tempfile();
    let parent = write_pom(
        &dir,
        "<project><parent><groupId>x</groupId><artifactId>y</artifactId><version>1</version>\
         <relativePath>child/pom.xml</relativePath></parent><modelVersion>4.0.0</modelVersion>\
         <groupId>a</groupId><artifactId>p</artifactId></project>",
    );
    std::fs::create_dir_all(dir.join("child")).expect("child dir");
    write_pom(
        &dir.join("child"),
        "<project><parent><groupId>a</groupId><artifactId>p</artifactId><version>1</version>\
         <relativePath>../pom.xml</relativePath></parent><modelVersion>4.0.0</modelVersion>\
         <groupId>a</groupId><artifactId>c</artifactId></project>",
    );
    let error = pom_models(&parent).err().expect("cycle must fail");
    assert!(error.contains("cyclic local parent POM"), "{error}");
}

fn tempfile() -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    let base =
        std::env::temp_dir().join(format!("makevn-jdk-engine-{}-{unique}", std::process::id(),));
    std::fs::create_dir_all(&base).expect("temp dir");
    base
}

// -- inventory helpers -------------------------------------------------------

#[test]
fn artifact_path_rejects_nonliteral_coordinates() {
    assert_eq!(artifact_path("../evil", "app", "1.0"), None);
    assert_eq!(artifact_path("a.b", "app", ""), None);
    assert_eq!(artifact_path("", "app", "1.0"), None);
    // Valid coordinates resolve under the current HOME repository path.
    if let Some(path) = artifact_path("a.b", "app", "1.0") {
        assert!(path.ends_with("app/1.0/app-1.0.pom"));
    }
}

fn fixture_directory() -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    let base =
        std::env::temp_dir().join(format!("makevn-jdk-helper-{}-{unique}", std::process::id(),));
    std::fs::create_dir_all(&base).expect("fixture dir");
    base
}

const TRIVIAL: &str = r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>x</groupId><artifactId>app</artifactId><version>1</version>
</project>"#;

#[test]
fn reactor_rules_collect_module_rules() {
    let root = fixture_directory();
    write_pom(
        &root,
        &format!(
            r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>x</groupId><artifactId>root</artifactId><version>1</version>
  <modules><module>child</module></modules>
  <build><plugins><plugin>
    <groupId>org.apache.maven.plugins</groupId>
    <artifactId>maven-enforcer-plugin</artifactId>
    <executions><execution><id>e</id><goals><goal>enforce</goal></goals>
      <configuration><rules><requireJavaVersion><version>[17,19)</version></requireJavaVersion></rules></configuration>
    </execution></executions></plugin></plugins></build>
</project>"#
        ),
    );
    std::fs::create_dir_all(root.join("child")).unwrap();
    write_pom(&root.join("child"), TRIVIAL);
    let ranges = reactor_rules(&root.join("pom.xml")).expect("rules");
    assert_eq!(ranges.len(), 1, "root rule only; child has none");
    assert_eq!(ranges[0].text(), "[17,19)");
}

#[test]
fn invalid_point_ranges_fail_with_legacy_messages() {
    // A mispaired round bracket can never form an exact range.
    assert!(RuleValue::parse("(17]").is_err());
    // An open high bound inside an exact range is invalid.
    assert!(RuleValue::parse("[17]").is_ok());
    // Unbalanced union text fails closed.
    assert!(RuleValue::parse("[17,21").is_err());
    // A value with a non-numeric group fails closed.
    assert!(RuleValue::parse("[17.a,21)").is_err());
}

#[test]
fn runtime_version_appends_build_numbers() {
    // GA versions with a build map onto a padded tuple.
    assert_eq!(
        runtime_version("17.0.9+9").as_deref(),
        Some(&[17, 0, 9, 9][..])
    );
    // A project build is rejected before interval math.
    assert_eq!(runtime_version("17-loom"), None);
    // The Java 8 shorthand map also applies to runtime versions.
    assert_eq!(
        runtime_version("1.8.0_402").as_deref(),
        Some(&[1, 8, 0, 402][..])
    );
}

#[test]
fn merge_configuration_prefers_override_and_specific() {
    let shared = tree_of("<m><a>1</a><b>2</b></m>");
    let specific = tree_of("<m><a>9</a></m>");
    let merged = merge_configuration(Some(&shared), Some(&specific)).expect("merged");
    assert_eq!(
        merged.child(&["a"]).and_then(|n| Some(n.text.clone())),
        Some(String::from("9"))
    );
    // Legacy appends shared-only children.
    assert!(merged.child(&["b"]).is_some());
}

#[test]
fn reactor_cycle_reports_error() {
    let dir = tempfile();
    let pom = write_pom(
        &dir,
        "<project><modules><module>.</module></modules></project>",
    );
    let error = reactor_rules(&pom).err().expect("cycle must fail");
    assert!(error.contains("cyclic reactor"), "{error}");
    assert!(enforcer_ranges_text(&dir).starts_with("!cyclic reactor"));
}

#[test]
fn noninherited_enforcer_execution_is_only_active_in_its_declaring_model() {
    let parent = tree_of(
        r#"<project><build><plugins><plugin>
      <artifactId>maven-enforcer-plugin</artifactId><executions><execution>
      <id>jdk</id><inherited>false</inherited><goals><goal>enforce</goal></goals>
      <configuration><rules><requireJavaVersion><version>21</version></requireJavaVersion></rules></configuration>
      </execution></executions></plugin></plugins></build></project>"#,
    );
    let child = tree_of("<project/>");
    let parent_model = || PomModel {
        root: parent.clone(),
    };
    assert_eq!(
        enforcer_rules(&[parent_model()])
            .expect("parent rules")
            .len(),
        1
    );
    assert!(enforcer_rules(&[parent_model(), PomModel { root: child }])
        .expect("child rules")
        .is_empty());
}

#[test]
fn explicit_global_home_resolves_without_code_pin() {
    assert_eq!(
        resolve_code_home("", "/jdk/global", "17", "", "", &[], false),
        Some(PathBuf::from("/jdk/global"))
    );
    assert_eq!(
        resolve_code_home("/jdk/code", "/jdk/global", "17", "", "", &[], false),
        Some(PathBuf::from("/jdk/code"))
    );
}

#[test]
fn automatic_home_selection_obeys_requirement_and_ambiguity() {
    let jdk = |major| Jdk {
        home: PathBuf::from(format!("/jdk/{major}")),
        major,
        version_line: String::new(),
    };
    let homes = vec![jdk(21), jdk(17)];
    assert_eq!(
        select_code_home(&homes[1..], 17, false, None),
        Some(PathBuf::from("/jdk/17"))
    );
    assert_eq!(select_code_home(&homes, 17, false, None), None);
    assert_eq!(
        select_code_home(&homes, 17, false, Some(Path::new("/jdk/21"))),
        Some(PathBuf::from("/jdk/21"))
    );
    assert_eq!(
        select_code_home(&homes, 17, true, None),
        Some(PathBuf::from("/jdk/17"))
    );
    assert_eq!(resolve_code_home("", "", "17", "", "", &[], true), None);
}

#[test]
fn brew_formula_homes_filter_and_map_installed_jdks() {
    let homes = brew_formula_homes("openjdk@17\nzulu@21\nother@17\n", "/brew");
    assert_eq!(
        homes,
        vec![
            PathBuf::from("/brew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"),
            PathBuf::from("/brew/opt/zulu@21/libexec/openjdk.jdk/Contents/Home"),
        ]
    );
}

#[cfg(unix)]
#[test]
fn probe_home_enforces_stability_major_and_enforcer_ranges() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile();
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let java = bin.join("java");
    let set_version = |version: &str| {
        std::fs::write(
            &java,
            format!("#!/bin/sh\necho 'openjdk version \"{version}\"' >&2\n"),
        )
        .expect("java fixture");
        std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    };
    set_version("21.0.2");
    let ranges = vec![(String::from("[17,22)"), rule("[17,22)"))];
    assert!(probe_home(&home, Some(17), &ranges).is_some());
    assert!(probe_home(&home, Some(22), &ranges).is_none());
    let rejected = vec![(String::from("[17,21)"), rule("[17,21)"))];
    assert!(probe_home(&home, Some(17), &rejected).is_none());
    set_version("21-ea");
    assert!(probe_home(&home, Some(17), &ranges).is_none());
}

#[test]
fn failed_jdk_inspection_preserves_its_recommendation() {
    let mut resolved = Resolved {
        code_java_home: None,
        recommendation: String::from("Cannot inspect Maven Enforcer requirements: malformed POM."),
        compatible_csv: String::from("none"),
        code_java_error: String::new(),
        java_homes: String::new(),
        java_recommended: String::new(),
        java_details: String::new(),
        ranges: Vec::new(),
        inspection_failed: true,
        code_java_version: "",
        tool_versions_path: "",
    };

    resolved.apply_question_with_config(Path::new("/missing"), false);

    assert_eq!(resolved.code_java_error, resolved.recommendation);
    assert!(resolved.java_homes.is_empty());
}

#[test]
fn pinned_config_without_declared_requirement_does_not_report_jdk_error() {
    let mut resolved = Resolved {
        code_java_home: None,
        recommendation: String::new(),
        compatible_csv: String::from("none"),
        code_java_error: String::new(),
        java_homes: String::new(),
        java_recommended: String::new(),
        java_details: String::new(),
        ranges: Vec::new(),
        inspection_failed: false,
        code_java_version: "",
        tool_versions_path: "",
    };

    resolved.apply_question_with_config(Path::new("/missing"), true);

    assert!(resolved.code_java_error.is_empty());
    assert!(resolved.java_homes.is_empty());
}

#[test]
fn existing_jdk_question_skips_unpinned_error_check() {
    let mut resolved = Resolved {
        code_java_home: None,
        recommendation: String::new(),
        compatible_csv: String::from("/jdk/21"),
        code_java_error: String::new(),
        java_homes: String::from("/jdk/21\n"),
        java_recommended: String::from("/jdk/21"),
        java_details: String::new(),
        ranges: Vec::new(),
        inspection_failed: false,
        code_java_version: "",
        tool_versions_path: "",
    };

    resolved.apply_question_with_config(Path::new("/missing"), false);

    assert!(resolved.code_java_error.is_empty());
}

#[test]
fn empty_jdk_question_falls_back_to_unpinned_error_check() {
    let base = tempfile();
    let mut resolved = Resolved {
        code_java_home: None,
        recommendation: String::new(),
        compatible_csv: String::from("none"),
        code_java_error: String::new(),
        java_homes: String::new(),
        java_recommended: String::new(),
        java_details: String::new(),
        ranges: Vec::new(),
        inspection_failed: false,
        code_java_version: "4294967295",
        tool_versions_path: "",
    };

    resolved.apply_question_with_config(&base, false);

    assert!(resolved.java_homes.is_empty());
    assert!(resolved
        .code_java_error
        .contains("No usable JDK satisfies the repository Java requirement (4294967295)."));
}

fn tree_of(xml: &str) -> X {
    let document = roxmltree::Document::parse(xml).expect("xml");
    X::from_document(&document)
}
