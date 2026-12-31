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
