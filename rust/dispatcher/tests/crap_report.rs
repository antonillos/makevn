use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "makevn-crap-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn json(&self, name: &str, value: &Value) {
        fs::write(self.0.join(name), value.to_string()).unwrap();
    }

    fn read_json(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.0.join(name)).unwrap()).unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_makevn-crap"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }

    fn evidence(&self, rust: Value, shell: Value, count: usize) {
        for (language, crap) in [("rust", rust), ("shell", shell)] {
            let entries: Vec<_> = (1..=count)
                .map(|line| {
                    json!({
                        "file": format!("src.{language}"), "line": line, "function": "mêasured",
                        "cyclomatic": 2, "coverage": 50, "crap": crap
                    })
                })
                .collect();
            self.json(&format!("{language}.json"), &json!({"entries": entries}));
        }
    }

    fn baseline(&self, file: &str, rust: usize, shell: usize, threshold: f64) {
        self.json(file, &json!({
            "threshold": threshold, "max_warnings": {"rust": rust, "shell": shell, "total": rust + shell}
        }));
    }

    fn report(&self, extra: &[&str]) -> Output {
        let mut args = vec![
            "report",
            "--rust",
            "rust.json",
            "--shell",
            "shell.json",
            "--baseline",
            "baseline.json",
            "--output-dir",
            "out",
        ];
        args.extend_from_slice(extra);
        self.run(&args)
    }

    fn shell(&self) -> Output {
        self.run(&[
            "shell",
            "--root",
            ".",
            "--complexity",
            "metrics.csv",
            "--coverage",
            "coverage.json",
            "--output",
            "shell.json",
        ])
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn failure(output: &Output, code: i32) -> &str {
    assert_eq!(output.status.code(), Some(code));
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(stderr.starts_with(">>> CRAP failure\n"), "{stderr}");
    assert!(stderr.ends_with("\n<<<\n"), "{stderr}");
    assert!(stderr.len() <= 12_000);
    assert!(stderr.contains("crap-reports artifact"));
    stderr
}

#[test]
fn passes_at_the_language_limits_and_writes_all_artifacts() {
    let fixture = Fixture::new();
    fixture.evidence(json!(9), json!(7), 1);
    fixture.baseline("baseline.json", 1, 0, 8.0);
    let output = fixture.report(&[]);
    assert!(output.status.success(), "{:?}", output);
    assert!(output.stderr.is_empty());
    let report = fixture.read_json("out/report.json");
    assert_eq!(
        report["gate"]["warnings"],
        json!({"rust": 1, "shell": 0, "total": 1})
    );
    for file in ["report.md", "report.sarif", "summary.txt", "badge.json"] {
        assert!(fixture.0.join("out").join(file).is_file());
    }
    assert!(fixture
        .run(&["validate-rust", "--rust", "rust.json"])
        .status
        .success());
}

#[test]
fn single_language_failure_only_lists_its_findings() {
    let fixture = Fixture::new();
    fixture.evidence(json!(12), json!(9), 1);
    fixture.baseline("baseline.json", 1, 0, 8.0);
    let output = fixture.report(&[]);
    let block = failure(&output, 1);
    assert!(block.contains("src.shell:1 mêasured CRAP=9.00 CC=2.00 coverage=50.00%"));
    assert!(!block.contains("src.rust:"));
    assert_eq!(
        fixture.read_json("out/report.json")["gate"]["status"],
        "failed"
    );
}

#[test]
fn large_failure_retains_both_languages_and_the_full_report() {
    let fixture = Fixture::new();
    fixture.evidence(json!(12), json!(9), 300);
    fixture.baseline("baseline.json", 1, 0, 8.0);
    let output = fixture.report(&[]);
    let block = failure(&output, 1);
    for expected in ["Total: 600/1 warnings", "src.rust:26", "src.shell:26"] {
        assert!(block.contains(expected), "{expected}");
    }
    assert_eq!(block.matches("findings omitted.").count(), 2);
    assert_eq!(
        fixture.read_json("out/report.json")["entries"]
            .as_array()
            .unwrap()
            .len(),
        600
    );
    assert_eq!(
        fixture.read_json("out/report.sarif")["runs"][0]["results"]
            .as_array()
            .unwrap()
            .len(),
        600
    );
}

#[test]
fn accepts_a_crap_score_without_a_coverage_percentage() {
    let fixture = Fixture::new();
    fixture.evidence(json!(9), json!(7), 1);
    fixture.json(
        "rust.json",
        &json!({"entries": [{
            "file": "rust/dispatcher/build.rs", "line": 3, "function": "main",
            "cyclomatic": 2, "coverage": null, "crap": 6
        }]}),
    );
    fixture.baseline("baseline.json", 0, 0, 8.0);
    let output = fixture.report(&[]);
    assert!(output.status.success(), "{output:?}");
    let report = fixture.read_json("out/report.json");
    let build_script = &report["entries"][1];
    assert_eq!(build_script["file"], "rust/dispatcher/build.rs");
    assert_eq!(build_script["coverage_percent"], Value::Null);
    assert_eq!(build_script["crap"], 6.0);

    fixture.baseline("baseline.json", 0, 1, 5.0);
    let output = fixture.report(&["--threshold", "5"]);
    assert!(failure(&output, 1).contains("build.rs:3 main CRAP=6.00 CC=2.00 coverage=unavailable"));
    assert!(fs::read_to_string(fixture.0.join("out/report.md"))
        .unwrap()
        .contains("| unavailable |"));
    assert!(
        fixture.read_json("out/report.sarif")["runs"][0]["results"][1]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("coverage=unavailable")
    );
}

#[test]
fn invalid_evidence_and_baseline_produce_exit_two() {
    let fixture = Fixture::new();
    fixture.baseline("baseline.json", 1, 0, 8.0);
    fixture.evidence(Value::Null, json!(7), 1);
    assert!(failure(&fixture.report(&[]), 2).contains("without coverage"));
    fixture.evidence(json!(9), json!(7), 1);
    fixture.baseline("base.json", 0, 0, 8.0);
    assert!(
        failure(&fixture.report(&["--base-baseline", "base.json"]), 2)
            .contains("rust baseline cannot increase")
    );
    assert!(failure(&fixture.report(&["--threshold", "9"]), 2).contains("effective threshold 9"));
    fixture.baseline("base.json", 1, 0, 7.0);
    assert!(
        failure(&fixture.report(&["--base-baseline", "base.json"]), 2)
            .contains("CRAP threshold cannot increase")
    );
    fixture.json("rust.json", &json!({"entries": []}));
    assert!(failure(&fixture.report(&[]), 2).contains("rust report contains no entries"));
    assert!(
        failure(&fixture.run(&["validate-rust", "--rust", "rust.json"]), 2)
            .contains("no Rust entries")
    );
    assert!(!fixture.0.join("out/report.json").exists());
}

#[test]
fn shell_combines_coverage_and_uses_lexical_function_ranges() {
    let fixture = Fixture::new();
    let source = fixture.0.join("fixture,script.sh");
    fs::write(
        &source,
        "inline() { printf x; }\nlast() {\n  printf y; }\nprintf z\n",
    )
    .unwrap();
    fs::write(
        fixture.0.join("metrics.csv"),
        "file,func,lineno,lloc,ccn,lines,comment,blank\n\
         \"fixture,script.sh\",inline,1,1,2,0,0,0\n\
         \"fixture,script.sh\",last,2,1,2,0,0,0\n\
         \"fixture,script.sh\",<main>,0,1,2,0,0,0\n",
    )
    .unwrap();
    let source = source.canonicalize().unwrap();
    fixture.json(
        "coverage.json",
        &json!({
            "first": {"coverage": {(source.to_str().unwrap()): {"lines": [1, null, 0, 0]}}},
            "second": {"coverage": {(source.to_str().unwrap()): [null, null, null, 1]}}
        }),
    );
    let output = fixture.shell();
    assert!(output.status.success(), "{:?}", output);
    let report = fixture.read_json("shell.json");
    let entries = report["entries"].as_array().unwrap();
    assert_eq!(entries[0]["end_line"], 1);
    assert_eq!(entries[1]["coverage"], 100.0);
    assert_eq!(entries[2]["end_line"], 3);
    assert_eq!(entries[2]["coverage"], 0.0);

    fs::write(&source, "inline() { printf x; }\nlast() { printf y; }\n").unwrap();
    fixture.json(
        "coverage.json",
        &json!({"first": {"coverage": {(source.to_str().unwrap()): [1, 1]}}}),
    );
    let output = fixture.shell();
    assert!(output.status.success(), "{:?}", output);
    assert_eq!(
        fixture.read_json("shell.json")["entries"][1]["coverage"],
        100.0
    );

    fixture.json("coverage.json", &json!({}));
    assert!(failure(&fixture.shell(), 2).contains("missing production files"));
}

#[test]
fn shell_rejects_sources_outside_the_repository() {
    let fixture = Fixture::new();
    let outside = Fixture::new();
    let source = outside.0.join(Path::new("outside.sh"));
    fs::write(&source, "printf x\n").unwrap();
    fs::write(
        fixture.0.join("metrics.csv"),
        format!("file,func,lineno,ccn\n{},<main>,1,1\n", source.display()),
    )
    .unwrap();
    fixture.json("coverage.json", &json!({}));
    assert!(failure(&fixture.shell(), 2).contains("source escapes repository"));
}
