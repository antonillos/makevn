//! Tests for the repository profile detection ports.

use super::*;
use std::fs;

fn write_workflow(dir: &std::path::Path, name: &str, body: &str) -> String {
    let _ = fs::write(dir.join(name), body);
    format!(".github/workflows/{name}")
}

#[test]
fn extract_maven_invocation_prefers_the_earliest_wrapper_marker() {
    assert_eq!(
        extract_maven_invocation("        run: mvnw -B verify").as_deref(),
        Some("-B verify"),
    );
    assert_eq!(
        extract_maven_invocation("run: ./mvnw clean package").as_deref(),
        Some("clean package"),
    );
    assert_eq!(extract_maven_invocation("echo done"), None);
}

#[test]
fn parse_invocation_collects_flags_props_and_goals() {
    let tokens = [
        "-B",
        "-nsu",
        "-q",
        "clean",
        "-s",
        "custom.xml",
        "-DskipTests",
        "verify",
    ];
    let evidence = parse_invocation(&tokens);
    assert_eq!(evidence.cli_flags, vec!["-B", "-nsu"]);
    assert_eq!(evidence.prop_flags, vec!["-DskipTests"]);
    assert_eq!(evidence.goals, vec!["clean", "verify"]);

    let tokens: Vec<&str> = "-Dcheckstyle.skip=true test".split(' ').collect();
    let evidence = parse_invocation(&tokens);
    assert_eq!(evidence.prop_flags, vec!["-Dcheckstyle.skip=true"]);
    assert_eq!(evidence.goals, vec!["test"]);
}

#[test]
fn only_a_single_primary_goal_yields_a_command_profile() {
    let command = |invocation: &str| {
        let tokens: Vec<&str> = invocation.split(' ').collect();
        let evidence = parse_invocation(&tokens);
        primary_goal(&evidence.goals).map(|(_, name)| name)
    };
    assert_eq!(command("clean test"), Some("test"));
    assert_eq!(command("package test"), None);
    assert_eq!(command("clean install"), None);
}

#[test]
fn build_profile_prefers_the_highest_scored_invocation() {
    let dir = std::env::temp_dir().join("makevn-profile-build-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(".github/workflows")).unwrap();
    let mut detections = WorkflowDetections::new();
    let relative = write_workflow(
        &dir,
        "release.yml",
        "      run: mvn -B -DskipTests package
",
    );
    let text = fs::read_to_string(dir.join("release.yml")).unwrap();
    detections.scan(&relative, &text);
    assert_eq!(
        detections.build.summary(),
        ".github/workflows/release.yml | cli: -B",
    );
    assert_eq!(detections.compile.summary(), "none");
    assert_eq!(detections.build.score, 55);
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn test_profile_records_clean_as_a_pre_goal() {
    let dir = std::env::temp_dir().join("makevn-profile-test-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(".github/workflows")).unwrap();
    let text = "  run: mvn clean test
";
    let mut detections = WorkflowDetections::new();
    detections.scan(".github/workflows/unit.yml", text);
    assert_eq!(
        detections.test.summary(),
        ".github/workflows/unit.yml | pre-goals: clean",
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn coverage_activation_detects_jacoco_profile_flags() {
    let mut detections = WorkflowDetections::new();
    let text = "      run: mvn -Dcoverage.report=true test
      run: mvn -Pjacoco verify
";
    detections.scan(".github/workflows/coverage-test.yml", text);
    assert_eq!(detections.coverage.summary, "detected | cli: -Pjacoco",);
    assert!(detections.coverage.score > 0);
}

#[test]
fn coverage_activation_consumes_profile_and_settings_values() {
    let (cli, props) = coverage_from_tokens(&[
        "--activate-profiles",
        "other,jacoco",
        "-s",
        "-Dcoverage.ignored=true",
        "verify",
    ]);
    assert_eq!(cli, vec!["-Pjacoco"]);
    assert!(props.is_empty());
}

#[test]
fn coverage_activation_ignores_invocations_without_build_goals() {
    let mut detections = WorkflowDetections::new();
    let tokens: Vec<&str> = "-Pjacoco dependency:tree".split(' ').collect();
    detections.observe_coverage(".github/workflows/build.yml", &tokens, 1);
    assert_eq!(detections.coverage.summary, "none");
}

#[test]
fn coverage_summary_renders_props_only_activations() {
    let mut detections = WorkflowDetections::new();
    let tokens: Vec<&str> = "-Djacoco.skip=false verify".split(' ').collect();
    detections.observe_coverage("ci.yml", &tokens, 1);
    assert_eq!(
        detections.coverage.summary,
        "detected | props: -Djacoco.skip=false"
    );
}

#[test]
fn maven_cache_source_reports_pom_markers() {
    let base = std::env::temp_dir().join("makevn-profile-cache-test");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join(".mvn")).unwrap();
    assert_eq!(maven_cache_source(&base), "unresolved");
    fs::write(
        base.join(".mvn/extensions.xml"),
        "<extension>maven-build-cache-extension</extension>",
    )
    .unwrap();
    assert_eq!(maven_cache_source(&base), "pom");
    fs::remove_dir_all(&base).ok();
}

#[test]
fn jacoco_pom_profile_matches_module_poms() {
    let base = std::env::temp_dir().join("makevn-profile-jacoco-test");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("module/src")).unwrap();
    fs::write(
        base.join("pom.xml"),
        "<project><modules><module>module</module></modules></project>",
    )
    .unwrap();
    assert!(!jacoco_pom_profile(&base));
    fs::write(
        base.join("module/pom.xml"),
        "<project><profiles><id>jacoco</id></profiles></project>",
    )
    .unwrap();
    assert!(jacoco_pom_profile(&base));
    fs::remove_dir_all(&base).ok();
}

#[test]
fn detect_code_tool_versions_reads_config_then_directories() {
    let repo = std::env::temp_dir().join("makevn-profile-tools-test");
    let _ = fs::remove_dir_all(&repo);
    fs::create_dir_all(repo.join("code")).unwrap();
    let configured = detect_code_tool_versions(&repo, &repo, "/custom/.tool-versions");
    assert_eq!(configured.unwrap().to_str(), Some("/custom/.tool-versions"));
    fs::write(
        repo.join("code/.tool-versions"),
        "java temurin-17
",
    )
    .unwrap();
    let detected = detect_code_tool_versions(&repo, &repo.join("code"), "");
    assert_eq!(detected.unwrap(), repo.join("code/.tool-versions"));
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn detect_karate_tool_versions_reads_the_e2e_directory() {
    let repo = std::env::temp_dir().join("makevn-profile-karate-tools-test");
    let _ = fs::remove_dir_all(&repo);
    fs::create_dir_all(repo.join("e2e/karate")).unwrap();
    assert_eq!(detect_karate_tool_versions(&repo, ""), None);
    fs::write(
        repo.join("e2e/karate/.tool-versions"),
        "java 21
",
    )
    .unwrap();
    assert_eq!(
        detect_karate_tool_versions(&repo, "").unwrap(),
        repo.join("e2e/karate/.tool-versions"),
    );
    fs::remove_dir_all(&repo).ok();
}

#[test]
fn tool_versions_java_major_extracts_from_java_lines() {
    let file = std::env::temp_dir().join("makevn-profile-major-test");
    fs::write(
        &file,
        "nodejs 20.0.0
java temurin-17.0.5
",
    )
    .unwrap();
    assert_eq!(tool_versions_java_major(&file).as_deref(), Some("17"));
    fs::write(
        &file,
        "ivm-java zulu-21
",
    )
    .unwrap();
    assert_eq!(tool_versions_java_major(&file).as_deref(), Some("21"));
    fs::write(
        &file,
        "java 21.3.0.1-amzn
",
    )
    .unwrap();
    assert_eq!(tool_versions_java_major(&file), None);
    fs::remove_file(&file).ok();
}

#[test]
fn maven_pin_prefers_tool_versions_then_the_wrapper() {
    let dir = std::env::temp_dir().join("makevn-profile-pin-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    assert_eq!(maven_pin(&dir, &dir, ""), "");
    fs::write(dir.join("mvnw"), "wrapper").unwrap();
    assert_eq!(maven_pin(&dir, &dir, ""), "Maven Wrapper (mvnw)");
    fs::write(dir.join(".tool-versions"), "java 21\nmaven 3.9.9\n").unwrap();
    assert_eq!(maven_pin(&dir, &dir, ""), "maven 3.9.9");
    let configured = dir.join("custom-versions");
    fs::write(&configured, "java 21\nivm-maven 3.9.8\n").unwrap();
    assert_eq!(
        maven_pin(&dir, &dir, configured.to_str().unwrap()),
        "ivm-maven 3.9.8"
    );
    fs::write(&configured, "java 21\n").unwrap();
    assert_eq!(
        maven_pin(&dir, &dir, configured.to_str().unwrap()),
        "maven 3.9.9"
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn mvnd_status_prefers_installed_daemon_even_with_wrapper() {
    let dir = std::env::temp_dir().join("makevn-profile-mvnd-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("pom.xml"), "<project/>").unwrap();
    // mvnd_missing environments (CI) report missing without pin text.
    let status = mvnd_status(&dir, &dir, &[], true);
    assert_eq!(status.preference, "automatic");
    if !status.available {
        return; // mvnd not installed: missing is correct on any path state.
    }
    // mvnd present without a pin runs it (status mvnd, no question).
    assert_eq!(status.status, "mvnd");
    fs::write(dir.join("mvnw"), "wrapper").unwrap();
    let status = mvnd_status(&dir, &dir, &[], true);
    assert_eq!(status.status, "mvnd");
    assert_eq!(status.pin, "Maven Wrapper (mvnw)");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn mvnd_missing_status_warns_only_for_supported_repositories() {
    let dir = std::env::temp_dir().join("makevn-profile-mvnd-warning-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("pom.xml"), "<project/>").unwrap();
    let status = mvnd_status(&dir, &dir, &[], true);
    if status.available {
        return; // mvnd installed locally: the missing-state warning cannot fire here.
    }
    assert_eq!(status.status, "missing");
    assert!(!status.available);
    assert!(status.warning.contains("mvnd is unavailable on PATH"));

    let unsupported = mvnd_status(&dir, &dir, &[], false);
    if unsupported.available {
        return;
    }
    assert_eq!(unsupported.warning, "");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn inferred_prop_flags_are_dropped_from_the_profile() {
    let mut detections = WorkflowDetections::new();
    detections.scan(
        ".github/workflows/release.yml",
        "  run: mvn -DskipTests -Dsonar.token=abc -DreleaseType=minor -Dcheckstyle.skip package",
    );
    let summary = detections.build.summary();
    assert!(summary.contains("-Dcheckstyle.skip"), "{summary}");
    assert!(!summary.contains("-DskipTests"), "{summary}");
    assert!(!summary.contains("token"), "{summary}");
    assert!(!summary.contains("releaseType"), "{summary}");
}

#[test]
fn workflow_profiles_omit_ci_only_property_values() {
    let mut detections = WorkflowDetections::new();
    detections.scan(
        ".github/workflows/verify.yml",
        concat!(
            "  run: mvn -B ",
            "-Damiga-javaformat.baseBranch=${{ github.base_ref }} ",
            r#"-Djacoco.skip="${{ inputs.skip || 'no }} value' }}" "#,
            "-Dcheckstyle.skip=true -pl ${{ inputs.modules }} verify",
        ),
    );
    assert_eq!(
        detections.verify.summary(),
        ".github/workflows/verify.yml | cli: -B | props: -Dcheckstyle.skip=true",
    );
    assert_eq!(detections.verify.score, 50);
    assert_eq!(detections.coverage.summary, "none");
}

#[test]
fn jacoco_analysis_discovers_reports_in_module_target_directories() {
    let repo = std::env::temp_dir().join(format!("makevn-jacoco-reports-{}", std::process::id()));
    let reports = repo.join("module/target/site/jacoco");
    fs::create_dir_all(&reports).unwrap();
    fs::write(reports.join("jacoco.csv"), "").unwrap();
    fs::write(reports.join("jacoco.xml"), "").unwrap();

    let analysis = jacoco_analysis(&repo);
    assert_eq!(analysis.layout, "multi-module:1 reports");
    assert_eq!(analysis.report_dir, reports.to_str().unwrap());
    assert_eq!(analysis.xml_reports, "1");
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn quality_plugins_are_detected_in_module_poms() {
    let repo = std::env::temp_dir().join(format!("makevn-quality-plugins-{}", std::process::id()));
    fs::create_dir_all(&repo).unwrap();
    let module = repo.join("module");
    fs::create_dir(&module).unwrap();
    fs::write(
        module.join("pom.xml"),
        "<project><build><plugins>
           <plugin><artifactId>compiler</artifactId></plugin>
           <plugin><artifactId>maven-checkstyle-plugin</artifactId></plugin>
           <plugin><groupId>example</groupId><artifactId>maven-checkstyle-plugin</artifactId></plugin>
           <plugin><artifactId>pitest-maven</artifactId><executions><execution><goals>
             <goal>mutationCoverage</goal>
           </goals></execution></executions></plugin>
         </plugins></build></project>",
    )
    .unwrap();

    assert!(checkstyle_available(&repo));
    let mutation = mutation_analysis(&repo);
    assert_eq!(mutation.available, "yes");
    assert_eq!(mutation.goal, "pitest:mutationCoverage");
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn workflow_thresholds_keep_total_and_changed_coverage_separate() {
    let repo = std::env::temp_dir().join(format!("makevn-thresholds-{}", std::process::id()));
    let workflows = repo.join(".github/workflows");
    fs::create_dir_all(&workflows).unwrap();
    write_workflow(
        &workflows,
        "verify.yml",
        "MIN_COVERAGE_THRESHOLD: 70.5\nMAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD: 90\nrun: makevn coverage --threshold 77.5\n",
    );

    let thresholds = workflow_thresholds(&repo);
    assert_eq!(thresholds.coverage, "77.5");
    assert_eq!(thresholds.changes, "90");
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn strip_ansi_removes_color_and_keeps_plain_text() {
    assert_eq!(&super::strip_ansi("a\u{1b}[1mb\u{1b}[0mc"), "abc");
    assert_eq!(&super::strip_ansi("plain"), "plain");
    assert_eq!(&super::strip_ansi("\u{1b}[31;1mx\u{1b}[0m"), "x");
}

#[test]
fn wrapper_url_version_reads_apache_maven_segment() {
    assert_eq!(
        super::wrapper_url_version("https://dl/apache-maven-3.9.9-bin.zip"),
        Some(String::from("3.9.9"))
    );
    assert_eq!(
        super::wrapper_url_version("https://dl/apache-maven-3.9.9-bin.tar.gz?a=b"),
        Some(String::from("3.9.9"))
    );
    assert_eq!(super::wrapper_url_version("https://dl/nothing"), None);
}

#[test]
fn wrapper_maven_version_reads_the_wrapper_declaration() {
    let dir = std::env::temp_dir().join(format!("makevn-wrapper-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".mvn/wrapper")).expect("wrapper dir");
    std::fs::write(
        dir.join(".mvn/wrapper/maven-wrapper.properties"),
        "distributionUrl=https://dl/apache-maven-3.9.9-bin.zip\n",
    )
    .expect("wrapper properties");
    let wrapper = dir.join("mvnw");
    std::fs::write(&wrapper, "#!/bin/sh\n").expect("wrapper script");
    assert_eq!(
        super::wrapper_maven_version(&wrapper).expect("version"),
        "3.9.9"
    );
    std::fs::write(dir.join(".mvn/wrapper/maven-wrapper.properties"), "other\n")
        .expect("bad properties");
    assert!(super::wrapper_maven_version(&wrapper).is_err());
}

#[test]
fn system_maven_from_path_skips_shims_and_requires_executables() {
    let dir = std::env::temp_dir().join(format!("makevn-mvn-home-{}", std::process::id()));
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let mvn = bin.join("mvn");
    #[cfg(unix)]
    std::fs::write(&mvn, "#!/bin/sh\n").expect("mvn");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mvn, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    let canonical = super::fs::canonicalize(&bin).expect("canonical bin");
    let path = format!("{}:{}", canonical.display(), "/nonexistent-mvn");
    let expected = canonical.join("mvn").to_string_lossy().into_owned();
    assert_eq!(
        super::system_maven_from_path(Path::new("/none"), &path),
        Some(expected)
    );
    assert_eq!(
        super::system_maven_from_path(Path::new(&canonical), &path),
        None
    );
}

#[test]
fn describe_maven_reports_the_installed_version_and_requirement() {
    let dir = std::env::temp_dir().join(format!("makevn-mvn-fake-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("fixture dir");
    std::fs::write(
        dir.join("pom.xml"),
        "<project><packaging>jar</packaging></project>",
    )
    .expect("pom");
    let mvn = dir.join("mvn");
    std::fs::write(&mvn, "#!/bin/sh\necho \"Apache Maven 3.9.9 (probe)\"\n").expect("fake mvn");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mvn, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    let summary = super::describe_maven(&dir.join("pom.xml"), &mvn.to_string_lossy(), &dir, None)
        .expect("summary");
    assert!(summary.contains("3.9.9 (installed)"), "{summary}");
    assert!(
        summary.contains("required: none detected locally"),
        "{summary}"
    );
}

#[test]
fn describe_maven_rejects_a_below_enforcer_floor() {
    let dir = std::env::temp_dir().join(format!("makevn-mvn-floor-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("fixture dir");
    std::fs::write(
        dir.join("pom.xml"),
        concat!(
            "<project><build><plugins><plugin>",
            "<groupId>org.apache.maven.plugins</groupId>",
            "<artifactId>maven-enforcer-plugin</artifactId><executions><execution>",
            "<goals><goal>enforce</goal></goals><configuration>",
            "<rules><requireMavenVersion><version>[99,)</version></requireMavenVersion>",
            "</rules></configuration></execution></executions></plugin></plugins></build></project>",
        ),
    )
    .expect("pom");
    let mvn = dir.join("mvn");
    std::fs::write(&mvn, "#!/bin/sh\necho \"Apache Maven 3.9.9 (probe)\"\n").expect("fake mvn");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mvn, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    let error = super::describe_maven(&dir.join("pom.xml"), &mvn.to_string_lossy(), &dir, None)
        .expect_err("enforcer rejection");
    assert!(
        error.contains("does not satisfy requireMavenVersion"),
        "{error}"
    );
}

#[test]
fn describe_maven_reports_an_unreadable_wrapper_declaration() {
    let dir = std::env::temp_dir().join(format!("makevn-mvn-wrapper-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".mvn/wrapper")).expect("wrapper dir");
    std::fs::write(dir.join("pom.xml"), "<project/>").expect("pom");
    std::fs::write(dir.join("mvnw"), "#!/bin/sh\n").expect("wrapper");
    std::fs::write(
        dir.join(".mvn/wrapper/maven-wrapper.properties"),
        "other=1\n",
    )
    .expect("bad props");
    let error = super::describe_maven(&dir.join("pom.xml"), "mvnw", &dir, None)
        .expect_err("wrapper failure");
    assert!(
        error.contains("Maven version unresolved or incompatible"),
        "{error}"
    );
}

#[test]
fn describe_maven_honors_the_wrapper_declaration_and_enforcer_rule() {
    let dir = std::env::temp_dir().join(format!("makevn-mvn-wrapok-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".mvn/wrapper")).expect("wrapper dir");
    std::fs::write(
        dir.join("pom.xml"),
        concat!(
            "<project><build><plugins><plugin>",
            "<groupId>org.apache.maven.plugins</groupId>",
            "<artifactId>maven-enforcer-plugin</artifactId><executions><execution>",
            "<goals><goal>enforce</goal></goals><configuration>",
            "<rules><requireMavenVersion><version>[3.6,)</version></requireMavenVersion>",
            "</rules></configuration></execution></executions></plugin></plugins></build></project>",
        ),
    )
    .expect("pom");
    std::fs::write(dir.join("mvnw"), "#!/bin/sh\n").expect("wrapper");
    std::fs::write(
        dir.join(".mvn/wrapper/maven-wrapper.properties"),
        "distributionUrl=https://dl/apache-maven-3.9.9-bin.zip\n",
    )
    .expect("props");
    let summary = super::describe_maven(&dir.join("pom.xml"), "mvnw", &dir, None).expect("summary");
    assert!(
        summary.contains("3.9.9 (wrapper declaration; runtime not probed)"),
        "{summary}"
    );
    assert!(
        summary.contains("required: [3.6,); compatible"),
        "{summary}"
    );
}
