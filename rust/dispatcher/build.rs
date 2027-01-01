use std::env;
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=MAKEVN_BUILD_VERSION");
    if let Ok(version) = env::var("MAKEVN_BUILD_VERSION") {
        println!("cargo:rustc-env=MAKEVN_BUILD_VERSION={version}");
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let revision = build_revision(&source).unwrap_or_default();
    println!("cargo:rustc-env=MAKEVN_BUILD_REVISION={revision}");
}

fn build_revision(source: &Path) -> Option<String> {
    let root = source.canonicalize().ok()?;
    let dot_git = root.join(".git");
    if dot_git.is_file() {
        println!("cargo:rerun-if-changed={}", dot_git.display());
    }
    let git_root = git(&root, &["rev-parse", "--show-toplevel"])?;
    if Path::new(&git_root).canonicalize().ok()? != root {
        return None;
    }
    watch_git_path(&root, "HEAD");
    watch_git_path(&root, "packed-refs");
    if let Some(reference) = git(&root, &["symbolic-ref", "--quiet", "HEAD"]) {
        watch_git_path(&root, &reference);
    }
    let revision = git(&root, &["rev-parse", "--verify", "HEAD"])?;
    (matches!(revision.len(), 40 | 64) && revision.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(revision)
}

fn watch_git_path(root: &Path, name: &str) {
    if let Some(path) = git(root, &["rev-parse", "--git-path", name]) {
        let path = root.join(path);
        if path.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn git(root: &Path, arguments: &[&str]) -> Option<String> {
    let result = Command::new("git")
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .args(arguments)
        .output()
        .ok()?;
    result.status.success().then_some(())?;
    Some(String::from_utf8(result.stdout).ok()?.trim().to_owned())
}
