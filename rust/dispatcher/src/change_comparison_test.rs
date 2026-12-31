use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Repository(PathBuf);

impl Repository {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let repo = Self(std::env::temp_dir().join(format!(
            "makevn-comparison-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&repo.0).unwrap();
        repo.git(&["init", "-q"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn write(&self, file: &str, content: &str) {
        fs::write(self.0.join(file), content).unwrap();
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn separates_staged_and_worktree_inputs_and_lines() {
    let repo = Repository::new();
    let file = "A [test].java";
    repo.write(file, "first\nsecond\nthird\n");
    repo.git(&["add", "--", file]);
    repo.git(&["commit", "-qm", "base"]);
    repo.write(file, "FIRST\nsecond\nthird\n");
    repo.git(&["add", "--", file]);
    repo.write(file, "FIRST\nsecond\nTHIRD\n");
    repo.write("Untracked.java", "arbitrary");
    let (base, paths) = compare(&repo.0, "staged", "", "", true).unwrap();
    assert_eq!(paths, [file]);
    assert!(compare(&repo.0, "staged", "", "", false).is_err());
    assert_eq!(
        changed_ranges(&repo.0, "staged", &base, file, false).unwrap(),
        [1..=1]
    );
    let (base, paths) = compare(&repo.0, "worktree", "", "", false).unwrap();
    assert_eq!(paths, [file]);
    assert_eq!(
        changed_ranges(&repo.0, "worktree", &base, file, false).unwrap(),
        [1..=1, 3..=3]
    );
    assert_eq!(
        compare(&repo.0, "direct", &base, "HEAD", false).unwrap(),
        (base, paths)
    );
}

#[test]
fn deletion_only_hunks_supply_a_crap_anchor_but_no_coverage_lines() {
    let line = "@@ -7,2 +6,0 @@";
    assert_eq!(hunk_range(line, false), None);
    assert_eq!(hunk_range(line, true), Some(6..=6));
}

#[test]
fn merge_result_resolves_an_actual_merge_parent() {
    let repo = Repository::new();
    repo.write("base.txt", "base");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "base"]);
    let root = commit(&repo.0, "HEAD").unwrap();
    repo.git(&["checkout", "-qb", "candidate"]);
    repo.write("candidate.txt", "candidate");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "candidate"]);
    repo.git(&["checkout", "-qb", "destination", &root]);
    repo.write("destination.txt", "destination");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "destination"]);
    repo.git(&["merge", "--no-commit", "candidate"]);
    let (base, paths) = compare(&repo.0, "merge_result", "", "", false).unwrap();
    assert_eq!(base, commit(&repo.0, "candidate").unwrap());
    assert_eq!(paths, ["destination.txt"]);
    assert!(compare(&repo.0, "merge_result", &root, "", false).is_err());
    repo.git(&["commit", "-qm", "merge"]);
    assert_eq!(
        compare(&repo.0, "merge_result", "candidate", "", false).unwrap(),
        (base, paths)
    );
}

#[test]
fn command_writes_changed_java_ranges_and_dispatches_lines() {
    let repo = Repository::new();
    let path = "module/src/main/java/Main.java";
    let test = "module/src/test/java/MainTest.java";
    fs::create_dir_all(repo.0.join(path).parent().unwrap()).unwrap();
    fs::create_dir_all(repo.0.join(test).parent().unwrap()).unwrap();
    repo.write(path, "first\nsecond\nthird\n");
    repo.write(test, "first\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "base"]);
    let head = commit(&repo.0, "HEAD").unwrap();
    repo.write(path, "FIRST\nthird\n");
    repo.write(test, "FIRST\n");
    let output = repo.0.join("changes.json");
    run(&[
        "crap".into(),
        repo.0.as_os_str().into(),
        "worktree".into(),
        head.clone().into(),
        output.as_os_str().into(),
    ])
    .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"base": head, "merge_base": head, "files": { (path): [[1, 1]] }}),
    );
    run(&[
        "lines".into(),
        repo.0.as_os_str().into(),
        "worktree".into(),
        head.into(),
        path.into(),
    ])
    .unwrap();
    run(&[
        repo.0.as_os_str().into(),
        "worktree".into(),
        "".into(),
        "".into(),
        "preview".into(),
    ])
    .unwrap();
    assert!(run(&[]).is_err());
}

#[test]
fn invalid_hunk_coordinates_are_ignored() {
    for line in ["noise", "@@ -1", "@@ -1 +2", "@@ -1 +x @@", "@@ -1 +1,x @@"] {
        assert_eq!(hunk_range(line, false), None);
    }
    assert_eq!(hunk_range("@@ -1 +0,0 @@", true), Some(1..=1));
    let overflow = format!("@@ -1 +{},2 @@", usize::MAX);
    assert_eq!(hunk_range(&overflow, true), None);
}

#[test]
fn comparison_validates_mode_path_and_head() {
    let repo = Repository::new();
    repo.git(&["commit", "--allow-empty", "-qm", "initial"]);
    let root = commit(&repo.0, "HEAD").unwrap();
    repo.git(&["commit", "--allow-empty", "-qm", "second"]);
    assert!(compare(&repo.0, "direct", &root, &root, false).is_err());
    assert!(compare(&repo.0, "direct", "", "", false).is_err());
    assert!(compare(&repo.0, "worktree", &root, "", false).is_err());
    assert!(compare(&repo.0, "wrong", "", "", false).is_err());
    assert!(compare(&repo.0, "merge_result", &root, "", false).is_err());
    assert_eq!(
        compare(&repo.0, "staged", &root, "", false).unwrap(),
        (root, Vec::new()),
    );
    assert!(collect_paths("bad\tpath\0").is_err());
}
