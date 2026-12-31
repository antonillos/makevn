use super::*;
use crate::agent_test_fixture::Fixture;

#[test]
fn upgrades_existing_five_skill_registration_with_product_testing() {
    let fixture = Fixture::new();
    let source = fixture.bundle();
    let target = fixture.0.join("skills");
    let mut original = inventory(&source, true).unwrap();
    original.retain(|name, _| !name.starts_with("makevn-product-test/"));
    agent_transaction::apply(build_changes(&target, Inventory::new(), original, "1").unwrap())
        .unwrap();
    assert!(!target.join("makevn-product-test/SKILL.md").exists());
    assert!(status(&source, &target, "1").starts_with("outdated"));
    agent_transaction::apply(prepare(&source, &target, "2").unwrap()).unwrap();
    assert!(target.join("makevn-product-test/SKILL.md").is_file());
    assert!(status(&source, &target, "2").starts_with("current"));
}

#[test]
fn manages_six_skills_and_reports_missing_current_outdated_modified() {
    let fixture = Fixture::new();
    let source = fixture.bundle();
    let target = fixture.0.join("skills");
    assert_eq!(status(&source, &target, "1"), "absent");
    agent_transaction::apply(prepare(&source, &target, "1").unwrap()).unwrap();
    assert!(status(&source, &target, "1").starts_with("current"));
    assert!(status(&source, &target, "2").starts_with("outdated"));
    let file = source.join("makevn/SKILL.md");
    fs::write(
        &file,
        format!("{}new content", fs::read_to_string(&file).unwrap()),
    )
    .unwrap();
    assert!(status(&source, &target, "1").starts_with("outdated"));
    agent_transaction::apply(prepare(&source, &target, "2").unwrap()).unwrap();
    assert!(status(&source, &target, "2").starts_with("current"));
    fs::write(target.join("makevn/SKILL.md"), "local edit").unwrap();
    assert!(status(&source, &target, "2").contains("conflict"));
    agent_transaction::apply(prepare(&source, &target, "2").unwrap()).unwrap();
    assert_eq!(
        fs::read(target.join("makevn/SKILL.md")).unwrap(),
        fs::read(&file).unwrap()
    );
    let backups: Vec<_> = fs::read_dir(fixture.0.join("makevn-skills-backup/makevn"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(&backups[0]).unwrap(), b"local edit");
    assert!(status(&source, &target, "2").starts_with("current"));
}

#[test]
fn refuses_unmanaged_empty_or_populated_directories_and_added_files() {
    let fixture = Fixture::new();
    let source = fixture.bundle();
    let target = fixture.0.join("skills");
    fs::create_dir_all(target.join("makevn")).unwrap();
    assert!(prepare(&source, &target, "1")
        .unwrap_err()
        .contains("Unmanaged skill directory"));
    fs::write(target.join("makevn/custom.md"), "user").unwrap();
    assert!(prepare(&source, &target, "1").is_err());
    fs::remove_dir_all(&target).unwrap();
    agent_transaction::apply(prepare(&source, &target, "1").unwrap()).unwrap();
    fs::write(target.join("makevn/custom.md"), "user").unwrap();
    assert!(prepare(&source, &target, "2").is_err());
}

#[test]
fn warns_about_separate_legacy_skills_and_ignores_aliases() {
    let fixture = Fixture::new();
    let source = fixture.bundle();
    let target = fixture.0.join(".agents/skills");
    let legacy = fixture.0.join(".codex/skills");
    let old = legacy.join("makevn");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir(legacy.join("makevn-test")).unwrap();
    fs::write(old.join("SKILL.md"), "legacy customization").unwrap();

    let warnings: Vec<_> = legacy_skill_warnings(&target, &legacy).collect();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains(old.to_str().unwrap()));
    assert!(warnings[0].contains(target.join("makevn").to_str().unwrap()));
    assert!(warnings[0].contains("preserving any local changes"));

    agent_transaction::apply(prepare(&source, &target, "1").unwrap()).unwrap();
    agent_transaction::apply(prepare(&source, &target, "2").unwrap()).unwrap();
    assert_eq!(legacy_skill_warnings(&target, &legacy).count(), 1);
    assert_eq!(
        fs::read(old.join("SKILL.md")).unwrap(),
        b"legacy customization"
    );

    fs::remove_dir_all(&old).unwrap();
    std::os::unix::fs::symlink(target.join("makevn"), old).unwrap();
    assert_eq!(legacy_skill_warnings(&target, &legacy).count(), 0);
}

#[test]
fn rejects_symlinks_invalid_metadata_and_manifests() {
    let fixture = Fixture::new();
    let source = fixture.bundle();
    let target = fixture.0.join("skills");
    std::os::unix::fs::symlink("SKILL.md", source.join("makevn/link")).unwrap();
    assert!(prepare(&source, &target, "1").is_err());
    fs::remove_file(source.join("makevn/link")).unwrap();
    fs::write(source.join("makevn/SKILL.md"), "invalid").unwrap();
    assert!(prepare(&source, &target, "1")
        .unwrap_err()
        .contains("metadata"));
    fs::write(
        source.join("makevn/SKILL.md"),
        "---\nname: makevn\ndescription: good\n---\n",
    )
    .unwrap();
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join(MANIFEST), "{}").unwrap();
    assert!(prepare(&source, &target, "1").is_err());
    fs::write(
        target.join(MANIFEST),
        r#"{"schema":2,"version":"1","files":{}}"#,
    )
    .unwrap();
    assert!(prepare(&source, &target, "1")
        .unwrap_err()
        .contains("schema"));
}

#[test]
fn updates_remove_only_obsolete_owned_resources() {
    let fixture = Fixture::new();
    let source = fixture.bundle();
    let target = fixture.0.join("skills");
    let resource = source.join("makevn/old.md");
    fs::write(&resource, "old").unwrap();
    agent_transaction::apply(prepare(&source, &target, "1").unwrap()).unwrap();
    fs::remove_file(&resource).unwrap();
    agent_transaction::apply(prepare(&source, &target, "1").unwrap()).unwrap();
    assert!(!target.join("makevn/old.md").exists());
    fs::remove_file(target.join("makevn/SKILL.md")).unwrap();
    assert!(prepare(&source, &target, "1").is_err());
}
