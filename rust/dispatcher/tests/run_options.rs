use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let project = Self(
            std::env::temp_dir().join(format!("makevn-run-options-{}-{name}", std::process::id())),
        );
        fs::create_dir(&project.0).unwrap();
        fs::write(project.0.join("pom.xml"), "<project/>").unwrap();
        fs::create_dir(project.0.join(".makevn")).unwrap();
        fs::write(
            project.0.join(".makevn/config"),
            format!("MAKEVN_CODE_JAVA_HOME=\"{}\"\n", project.0.display()),
        )
        .unwrap();
        let wrapper = project.0.join("mvnw");
        fs::write(
            &wrapper,
            r#"#!/usr/bin/env bash
case "${1:-}" in
  --version|-version) echo 'Apache Maven 3.9.9'; exit 0 ;;
esac
{
  printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS:-}"
  printf '%s\n' "$@"
} >> captured
case " $* " in
  *' -Dhold-fixture '*) sleep 30 ;;
  *' -Dfail-fixture '*)
    echo '[ERROR] Artifact is unavailable in offline mode'
    exit 1 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        project
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_makevn"));
        command
            .env(
                "MAKEVN_INSTALL_ROOT",
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .canonicalize()
                    .unwrap(),
            )
            .env("LOCAL_CONTAINERS", "true")
            .arg("--repo")
            .arg(&self.0)
            .arg("--compact")
            .args(args);
        command
    }

    fn capture(&self) -> String {
        fs::read_to_string(self.0.join("captured")).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn describe(output: &Output) -> String {
    format!(
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn cli_maven_run_options_reach_wrapper_and_do_not_leak_to_next_step() {
    let fixture = Fixture::new("chain");
    let output = fixture
        .command(&[
            "compile",
            "--offline",
            "--local-repository=worktree",
            "--local-containers=false",
            "package",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", describe(&output));
    let capture = fixture.capture();
    let (compile, package) = capture.split_once("LOCAL_CONTAINERS=true\n").unwrap();
    assert!(compile.contains("LOCAL_CONTAINERS=false\n"), "{capture}");
    assert!(compile.contains("--offline\n"), "{capture}");
    assert!(
        compile.contains(&format!(
            "-Dmaven.repo.local={}/.makevn/maven-repository\n",
            fixture.0.canonicalize().unwrap().display()
        )),
        "{capture}"
    );
    assert!(!package.contains("--offline"), "{capture}");
    assert!(!package.contains("maven.repo.local"), "{capture}");
}

#[test]
fn cli_isolated_repository_is_removed_on_failure_with_offline_hint() {
    let fixture = Fixture::new("failure");
    let output = fixture
        .command(&[
            "compile",
            "--offline",
            "--local-repository=isolated",
            "--",
            "-Dfail-fixture",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("MAVEN_OFFLINE_DEPENDENCY"),
        "{}",
        describe(&output)
    );
    let capture = fixture.capture();
    let path = capture
        .lines()
        .find_map(|line| line.strip_prefix("-Dmaven.repo.local="))
        .unwrap();
    assert!(Path::new(path).starts_with(
        fixture
            .0
            .canonicalize()
            .unwrap()
            .join(".makevn/maven-isolated")
    ));
    assert!(!Path::new(path).exists());
}

#[test]
fn cli_isolated_repository_is_removed_after_interrupt() {
    let fixture = Fixture::new("signal");
    let mut child = fixture
        .command(&[
            "compile",
            "--local-repository=isolated",
            "--",
            "-Dhold-fixture",
        ])
        .spawn()
        .unwrap();
    let started = Instant::now();
    while !fs::read_to_string(fixture.0.join("captured"))
        .unwrap_or_default()
        .contains("-Dhold-fixture")
    {
        if started.elapsed() > Duration::from_secs(8) || child.try_wait().unwrap().is_some() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("fake Maven did not start");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let capture = fixture.capture();
    let path = capture
        .lines()
        .find_map(|line| line.strip_prefix("-Dmaven.repo.local="))
        .unwrap();
    assert!(Path::new(path).is_dir());
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    let interrupted = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if interrupted.elapsed() > Duration::from_secs(8) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("isolated MakeVN run did not stop after SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    assert_eq!(status.code(), Some(130));
    assert!(!Path::new(path).exists());
}
