//! Tests for the derived impact-state walkers.
use super::*;

#[test]
fn generated_state_keeps_reactor_coverage_without_a_resources_directory() {
    let dir = crate::BackendPhaseFiles::new().expect("temporary repository");
    let base = dir.0.canonicalize().expect("canonical repository");
    fs::create_dir(base.join(".makevn")).expect("state directory");
    fs::create_dir(base.join("module")).expect("module directory");
    fs::write(
        base.join("pom.xml"),
        "<project><packaging>pom</packaging><modules><module>module</module></modules></project>",
    )
    .expect("root pom");
    fs::write(base.join("module/pom.xml"), "<project/>").expect("module pom");

    generate_state(&base, &base).expect("impact state");
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(base.join(".makevn/impact.json")).expect("state file"))
            .expect("state JSON");
    assert_eq!(state["strategy"], "all-reactor-suites");
    assert_eq!(state["modules"], serde_json::json!(["module"]));
    assert!(state.get("reason").is_none());
}

#[test]
fn literal_module_poms_return_only_in_scope_literal_paths() {
    let dir = std::env::temp_dir().join(format!("makevn-impact-mod-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("adapter")).expect("module dir");
    std::fs::create_dir_all(dir.join("outside")).expect("outside");
    std::fs::write(
        dir.join("pom.xml"),
        "<project><packaging>pom</packaging><modules><module>adapter</module><module>../outside</module><module>${missing}</module><module></module></modules></project>",
    )
    .expect("root pom");
    std::fs::write(dir.join("adapter/pom.xml"), "<project/>").expect("module pom");
    let text = fs::read_to_string(dir.join("pom.xml")).expect("text");
    let document = roxmltree::Document::parse(&text).expect("parse");
    let modules = literal_module_poms(&document, &dir.join("pom.xml"), &dir);
    assert_eq!(modules.len(), 1, "only the in-scope literal module");
}

#[test]
fn collect_enforcer_rules_reads_nested_version_requirements() {
    let document = roxmltree::Document::parse(concat!(
        "<project><build><plugins><plugin><configuration>",
        "<rules><requireMavenVersion><version>[3.6,)</version></requireMavenVersion>",
        "</rules></configuration></plugin></plugins></build></project>",
    ))
    .expect("parse");
    let mut values = Vec::new();
    collect_enforcer_rules(&document, "requireMavenVersion", &mut values);
    assert_eq!(values, vec![String::from("[3.6,)")]);
}
