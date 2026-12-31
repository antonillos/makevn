use super::*;
use std::os::unix::fs::symlink;

#[test]
fn regular_paths_reject_links_and_mismatched_component_types() {
    let sandbox = Sandbox::new(&std::env::temp_dir()).unwrap();
    let root = &sandbox.0;
    fs::create_dir(root.join("dir")).unwrap();
    fs::write(root.join("dir/file"), "original").unwrap();
    symlink("dir", root.join("linked-dir")).unwrap();
    symlink("dir/file", root.join("linked-file")).unwrap();
    for invalid in ["", "dir", "missing", "linked-dir/file", "linked-file"] {
        assert_eq!(regular_path(root, Path::new(invalid)).unwrap(), None);
    }
    assert_eq!(
        regular_path(root, Path::new("dir/file")).unwrap(),
        Some(root.join("dir/file")),
    );
}

#[test]
fn selection_skips_missing_or_unsafe_paths_only_for_changed_scope() {
    let sandbox = Sandbox::new(&std::env::temp_dir()).unwrap();
    let files = BTreeSet::from(["missing".into()]);
    for path in ["missing", "unlisted", "target/file"] {
        let path = Path::new(path);
        assert!(capture_file(&sandbox.0, path, &files, true)
            .unwrap()
            .is_none());
        assert!(capture_file(&sandbox.0, path, &files, false).is_err());
    }
    assert!(format_candidates(&sandbox.0, true, &["file".into()]).is_err());
    assert!(run(&[]).is_err());
    assert!(split_arguments(&[]).is_err());
}

#[test]
fn formatting_conflict_leaves_all_checkout_files_in_place() {
    let checkout = Sandbox::new(&std::env::temp_dir()).unwrap();
    let copy = Sandbox::new(&std::env::temp_dir()).unwrap();
    fs::write(checkout.0.join("first"), "original").unwrap();
    fs::write(checkout.0.join("second"), "concurrent edit").unwrap();
    fs::write(copy.0.join("first"), "formatted").unwrap();
    fs::write(copy.0.join("second"), "formatted").unwrap();
    let files = vec![
        ("first".into(), b"original".to_vec()),
        ("second".into(), b"original".to_vec()),
    ];
    let error = finish(&checkout.0, &copy.0, files, true).unwrap_err();
    assert!(error.contains("Selected file changed while formatting: second"));
    assert_eq!(fs::read(checkout.0.join("first")).unwrap(), b"original");
    assert_eq!(
        fs::read(checkout.0.join("second")).unwrap(),
        b"concurrent edit"
    );

    fs::write(copy.0.join("first"), "original").unwrap();
    let files = vec![("first".into(), b"original".to_vec())];
    finish(&checkout.0, &copy.0, files, false).unwrap();
    let missing = vec![("missing".into(), b"original".to_vec())];
    assert!(finish(&checkout.0, &copy.0, missing, false)
        .unwrap_err()
        .contains("Formatter removed missing"));
}
