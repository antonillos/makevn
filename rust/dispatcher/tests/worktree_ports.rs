use std::path::Path;
use std::process::Command;

#[test]
fn isolated_ports_survive_conflicts_and_concurrent_startup() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let result = Command::new("python3")
        .args(["-B", "test/smoke/worktree_ports_test.py"])
        .current_dir(root)
        .env("MAKEVN_RUST_RUNTIME", env!("CARGO_BIN_EXE_makevn"))
        .output()
        .expect("run isolated Compose port fixtures");
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
