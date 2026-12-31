use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Project(PathBuf);

impl Project {
    fn new(formatter: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let project = Self(std::env::temp_dir().join(format!(
            "makevn-scoped-format-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&project.0).unwrap();
        fs::create_dir_all(project.0.join("fake-jdk/bin")).unwrap();
        let java = project.0.join("fake-jdk/bin/java");
        fs::write(
            &java,
            "#!/usr/bin/env bash\necho 'openjdk version \"17.0.12\"' >&2\n",
        )
        .unwrap();
        fs::set_permissions(&java, fs::Permissions::from_mode(0o755)).unwrap();
        let (group, artifact) = match formatter {
            "spotless:apply" => ("com.diffplug.spotless", "spotless-maven-plugin"),
            _ => ("com.example", "amiga-javaformat-maven-plugin"),
        };
        fs::write(project.0.join("pom.xml"), format!(
            "<project><modelVersion>4.0.0</modelVersion><properties><maven.compiler.release>17</maven.compiler.release></properties><build><plugins><plugin><groupId>{group}</groupId><artifactId>{artifact}</artifactId><executions><execution><goals><goal>apply</goal></goals></execution></executions></plugin></plugins></build></project>"
        )).unwrap();
        let wrapper = project.0.join("mvnw");
        fs::write(
            &wrapper,
            r#"#!/usr/bin/env bash
set -eu
if [[ "${1:-}" == --version || "${1:-}" == -version ]]; then
    echo 'Apache Maven 3.9.9'
    exit 0
fi
[[ "$PWD" != "$ORIGINAL_REPO" && ! -e .git && ! -e .makevn/profile.env ]]
[[ "$LOCAL_CONTAINERS" == false ]]
[[ " $* " == *" $EXPECTED_GOAL "* && " $* " == *" --offline "* ]]
[[ " $* " == *" -Dmaven.repo.local=$ORIGINAL_REPO/.makevn/maven-repository "* ]]
printf 'formatted\n' > 'Selected File.java'
printf 'also formatted\n' > Other.java
"#,
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(project.0.join("Selected File.java"), "original\n").unwrap();
        fs::write(project.0.join("Other.java"), "original\n").unwrap();
        project.git(&["init", "-q"]);
        project.git(&["add", "."]);
        project.git(&["commit", "-qm", "base"]);
        symlink("Other.java", project.0.join("UnrelatedLink")).unwrap();
        project
    }

    fn git(&self, args: &[&str]) {
        let result = Command::new("git")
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
        assert!(result.status.success(), "{result:?}");
    }

    fn format(&self, goal: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_makevn"))
            .env(
                "MAKEVN_INSTALL_ROOT",
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .canonicalize()
                    .unwrap(),
            )
            .env("ORIGINAL_REPO", self.0.canonicalize().unwrap())
            .env("EXPECTED_GOAL", goal)
            // Direct CLI calls select mvnd when it is on PATH.
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("JAVA_HOME", self.0.join("fake-jdk").canonicalize().unwrap())
            .env("LOCAL_CONTAINERS", "true")
            .arg("--repo")
            .arg(&self.0)
            .args([
                "--compact",
                "format",
                "--offline",
                "--local-repository",
                "worktree",
                "--local-containers=false",
            ])
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn scoped_format_checks_and_applies_only_selected_files() {
    for goal in [
        "spotless:apply",
        "com.example:amiga-javaformat-maven-plugin:apply",
    ] {
        let project = Project::new(goal);
        let file = project.0.join("Selected File.java");
        fs::write(&file, "locally changed\n").unwrap();
        let other = project.0.join("Other.java");
        let check = project.format(goal, &["--scope", "changed"]);
        assert!(!check.status.success());
        assert!(
            String::from_utf8_lossy(&check.stderr)
                .contains("Formatting required: Selected File.java"),
            "stdout={}\nstderr={}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr),
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "locally changed\n");
        assert_eq!(fs::read_to_string(&other).unwrap(), "original\n");
        fs::write(&other, "unrelated edit\n").unwrap();
        let apply = project.format(goal, &["--apply", "--files", "Selected File.java"]);
        assert!(
            apply.status.success(),
            "stdout={}\nstderr={}",
            String::from_utf8_lossy(&apply.stdout),
            String::from_utf8_lossy(&apply.stderr),
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "formatted\n");
        assert_eq!(fs::read_to_string(&other).unwrap(), "unrelated edit\n");
    }
}
