use super::*;

#[test]
fn explicit_empty_overrides_environment_and_repository() {
    let containers = EffectiveContainers::resolve([
        ("run", Some(String::new())),
        ("environment", Some("true".into())),
        ("repository", Some("false".into())),
        ("profile", None),
    ]);
    assert_eq!(containers.source, "run");
    assert_eq!(containers.value.as_deref(), Some(""));
    assert_eq!(
        containers.diagnostic()["candidates"]["profile"],
        Value::Null
    );
    assert!(containers.conflict);
}

#[test]
fn equivalent_spellings_do_not_conflict() {
    let containers = EffectiveContainers::resolve([
        ("run", None),
        ("environment", Some("NO".into())),
        ("repository", Some("0".into())),
        ("profile", Some("false".into())),
    ]);
    assert_eq!(containers.source, "environment");
    assert!(!containers.conflict);
}

#[test]
fn readiness_fingerprint_detects_changes_even_without_compose() {
    let repo = std::env::temp_dir().join(crate::mcp_execution::new_id().unwrap());
    fs::create_dir(&repo).unwrap();
    let before = doctor(&repo, "none", "");
    fs::write(repo.join(".env"), "PORT=4321").unwrap();
    let after = doctor(&repo, "none", "");
    fs::remove_dir_all(repo).unwrap();
    assert_eq!(before["readiness"]["status"], "disabled");
    assert_ne!(
        before["readiness"]["fingerprint"],
        after["readiness"]["fingerprint"]
    );
}
