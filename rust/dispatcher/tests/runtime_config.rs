use std::fs;
use std::process::Command;

#[test]
fn local_container_runtime_modes_report_repository_configuration() {
    let repo = std::env::temp_dir().join(format!("makevn-runtime-config-{}", std::process::id()));
    fs::create_dir_all(repo.join(".makevn")).unwrap();
    let config = repo.join(".makevn/config");
    let run = |mode: &str| {
        Command::new(env!("CARGO_BIN_EXE_makevn"))
            .args(["--makevn-runtime-config", mode])
            .arg(&repo)
            .env_remove("MAKEVN_RUN_LOCAL_CONTAINERS")
            .env_remove("LOCAL_CONTAINERS")
            .output()
            .unwrap()
    };

    let absent = run("local-containers");
    fs::write(&config, "MAKEVN_LOCAL_CONTAINERS=true\n").unwrap();
    let enabled = run("local-containers");
    fs::write(&config, "MAKEVN_LOCAL_CONTAINERS=false\n").unwrap();
    let disabled = run("local-containers-env");
    fs::write(config, "MAKEVN_LOCAL_CONTAINERS=invalid\n").unwrap();
    let invalid = run("local-containers-env");
    fs::remove_dir_all(repo).unwrap();

    assert!(absent.status.success());
    assert!(absent.stdout.is_empty());
    assert!(enabled.status.success());
    assert_eq!(enabled.stdout, b"true\n");
    assert!(disabled.status.success());
    assert_eq!(disabled.stdout, b"LOCAL_CONTAINERS=false\n");
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("Invalid LOCAL_CONTAINERS setting"));
}
