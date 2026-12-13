use super::{failure, read_json, required, write_json, Evidence, Options, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::Path;

#[derive(Clone, Deserialize)]
struct Baseline {
    threshold: f64,
    max_warnings: Counts,
}

#[derive(Clone, Deserialize)]
struct Counts {
    rust: usize,
    shell: usize,
    total: usize,
}

impl Counts {
    fn new(rust: usize, shell: usize) -> Self {
        Self {
            rust,
            shell,
            total: rust + shell,
        }
    }

    fn json(&self) -> Value {
        json!({"rust": self.rust, "shell": self.shell, "total": self.total})
    }
}

#[derive(Debug)]
struct Finding {
    language: &'static str,
    file: String,
    line: usize,
    end_line: usize,
    symbol: String,
    complexity: f64,
    coverage: Option<f64>,
    crap: f64,
    status: String,
}

impl Finding {
    fn coverage_label(&self) -> String {
        self.coverage
            .map_or_else(|| "unavailable".into(), |percent| format!("{percent:.2}%"))
    }

    fn row(&self) -> String {
        format!(
            "{}:{} {} CRAP={:.2} CC={:.2} coverage={}",
            self.file,
            self.line,
            self.symbol,
            self.crap,
            self.complexity,
            self.coverage_label()
        )
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
    }

    fn json(&self, threshold: f64) -> Value {
        let recommendation = if self.crap > threshold {
            "reduce complexity or add focused tests"
        } else {
            "none"
        };
        json!({
            "language": self.language, "file": self.file, "line": self.line, "end_line": self.end_line,
            "range": {"start_line": self.line, "end_line": self.end_line}, "symbol": self.symbol,
            "complexity": self.complexity, "coverage_percent": self.coverage, "crap": self.crap,
            "status": self.status, "recommendation": recommendation
        })
    }

    fn sarif(&self) -> Value {
        json!({
            "ruleId": "CRAP", "level": "warning",
            "message": {"text": format!("{} CRAP={:.2}, CC={:.2}, coverage={}.", self.symbol, self.crap, self.complexity, self.coverage_label())},
            "locations": [{"physicalLocation": {
                "artifactLocation": {"uri": self.file}, "region": {"startLine": self.line}
            }}]
        })
    }
}

fn read_baseline(options: &Options) -> Result<Baseline> {
    let baseline: Baseline = read_json(required(options, "--baseline")?)
        .map_err(|error| format!("invalid baseline: {error}"))?;
    let base = base_baseline(options.get("--base-baseline"), &baseline)?;
    let effective = options
        .get("--threshold")
        .map_or(Ok(8.0), |value| value.parse::<f64>())?;
    validate_threshold(&baseline, &base, effective)?;
    validate_limits(&baseline.max_warnings, &base.max_warnings)?;
    Ok(baseline)
}

fn base_baseline(path: Option<&String>, baseline: &Baseline) -> Result<Baseline> {
    match path {
        Some(path) => {
            read_json(path).map_err(|error| format!("invalid base-branch baseline: {error}").into())
        }
        None => Ok(baseline.clone()),
    }
}

fn validate_threshold(baseline: &Baseline, base: &Baseline, effective: f64) -> Result<()> {
    if baseline.threshold < 0.0 || base.threshold < 0.0 {
        return Err("invalid baseline threshold".into());
    }
    if baseline.threshold > base.threshold {
        return Err(format!(
            "CRAP threshold cannot increase ({} -> {})",
            base.threshold, baseline.threshold
        )
        .into());
    }
    if effective != baseline.threshold {
        return Err(format!(
            "effective threshold {effective} must match baseline threshold {}",
            baseline.threshold
        )
        .into());
    }
    Ok(())
}

fn validate_limits(limits: &Counts, base: &Counts) -> Result<()> {
    for (language, limit, old) in [
        ("rust", limits.rust, base.rust),
        ("shell", limits.shell, base.shell),
    ] {
        if limit > old {
            return Err(format!("{language} baseline cannot increase ({old} -> {limit})").into());
        }
    }
    if limits.rust.checked_add(limits.shell) != Some(limits.total) {
        return Err("baseline total must equal the Rust and shell limits".into());
    }
    Ok(())
}

fn read_evidence(path: &str, language: &'static str, root: &Path) -> Result<Vec<Finding>> {
    let evidence: Evidence =
        read_json(path).map_err(|error| format!("invalid {language} report: {error}"))?;
    if evidence.entries.is_empty() {
        return Err(format!("{language} report contains no entries").into());
    }
    evidence
        .entries
        .into_iter()
        .map(|entry| {
            let original = Path::new(&entry.file);
            let canonical = original
                .canonicalize()
                .unwrap_or_else(|_| original.to_path_buf());
            let file = if original.is_absolute() {
                canonical
                    .strip_prefix(root)
                    .unwrap_or(original)
                    .display()
                    .to_string()
            } else {
                entry.file
            };
            let missing = || {
                format!(
                    "CRAP evidence has functions without coverage: {file}:{} {}",
                    entry.line, entry.function
                )
            };
            let crap = entry.crap.ok_or_else(missing)?;
            Ok(Finding {
                language,
                file,
                line: entry.line,
                end_line: entry
                    .end_line
                    .filter(|line| *line > 0)
                    .unwrap_or(entry.line),
                symbol: entry.function,
                complexity: entry.cyclomatic,
                coverage: entry.coverage,
                crap,
                status: entry.status.unwrap_or_else(|| "measured".into()),
            })
        })
        .collect()
}

fn failure_rows(language: &str, findings: &[&Finding], budget: usize) -> String {
    let candidates: Vec<_> = findings
        .iter()
        .filter(|entry| entry.language == language)
        .collect();
    let mut rows = format!(
        "{language} highest CRAP findings ({} total):\n",
        candidates.len()
    );
    // Reserve room for the omission count, including a full-width usize.
    let row_budget = budget.saturating_sub(48);
    let mut omitted = 0;
    for entry in candidates {
        let row = entry.row();
        if rows.len() + row.len() + 3 <= row_budget {
            writeln!(rows, "  {row}").unwrap();
        } else {
            omitted += 1;
        }
    }
    if omitted != 0 {
        writeln!(rows, "  {omitted} findings omitted.").unwrap();
    }
    rows
}

fn write_reports(
    out: &Path,
    entries: &[Finding],
    findings: &[&Finding],
    functions: &Counts,
    warnings: &Counts,
    baseline: &Baseline,
    failed: bool,
) -> Result<()> {
    let limits = &baseline.max_warnings;
    let threshold = baseline.threshold;
    let status = if failed { "failed" } else { "passed" };
    let title = status.to_ascii_uppercase();
    std::fs::create_dir_all(out)?;
    write_json(
        &out.join("report.json"),
        &json!({
            "schema": "https://github.com/antonillos/makevn/crap-report-v1.json", "formula": "CC^2 * (1 - coverage)^3 + CC",
            "threshold": threshold, "entries": entries.iter().map(|entry| entry.json(threshold)).collect::<Vec<_>>(),
            "diagnostics": {"rust_functions": functions.rust, "shell_functions": functions.shell, "missing_coverage": 0},
            "gate": {"mode": "baseline-ratchet", "status": status, "warnings": warnings.json(), "max_warnings": limits.json()}
        }),
    )?;

    write_markdown(
        out, &title, threshold, functions, warnings, limits, findings,
    )?;
    write_sarif(out, findings)?;
    write_badge(out, warnings.total)?;
    write_summary(out, &title, warnings, limits)
}

fn write_markdown(
    out: &Path,
    title: &str,
    threshold: f64,
    functions: &Counts,
    warnings: &Counts,
    limits: &Counts,
    findings: &[&Finding],
) -> Result<()> {
    let mut markdown = format!("# CRAP Report\n\n**Status:** {title}\n**Threshold:** CRAP > {threshold}\n\n| Language | Functions | Warnings | Baseline |\n|---|---:|---:|---:|\n| Rust | {} | {} | {} |\n| Shell | {} | {} | {} |\n| **Total** | **{}** | **{}** | **{}** |\n\n| Location | Symbol | CRAP | CC | Coverage |\n|---|---|---:|---:|---:|\n",
        functions.rust, warnings.rust, limits.rust, functions.shell, warnings.shell, limits.shell, functions.total, warnings.total, limits.total);
    for entry in findings.iter().take(25) {
        writeln!(
            markdown,
            "| \u{60}{}:{}\u{60} | {} | {:.2} | {:.2} | {} |",
            entry.file,
            entry.line,
            entry.symbol,
            entry.crap,
            entry.complexity,
            entry.coverage_label()
        )?;
    }
    std::fs::write(out.join("report.md"), markdown)?;
    Ok(())
}

fn write_sarif(out: &Path, findings: &[&Finding]) -> Result<()> {
    write_json(
        &out.join("report.sarif"),
        &json!({
            "version": "2.1.0", "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
            "runs": [{"tool": {"driver": {"name": "makevn-crap"}}, "results": findings.iter().map(|entry| entry.sarif()).collect::<Vec<_>>()}]
        }),
    )
}

fn write_badge(out: &Path, total: usize) -> Result<()> {
    let color = match total {
        0 => "brightgreen",
        1..=50 => "yellow",
        51..=100 => "orange",
        _ => "red",
    };
    write_json(
        &out.join("badge.json"),
        &json!({
            "schemaVersion": 1, "label": "CRAP", "message": format!("{total} warnings"), "color": color, "cacheSeconds": 300
        }),
    )
}

fn write_summary(out: &Path, title: &str, warnings: &Counts, limits: &Counts) -> Result<()> {
    let summary = format!("CRAP report completed\nGate: {title}\nRust: {}/{} warnings\nShell: {}/{} warnings\nTotal: {} warnings\n",
        warnings.rust, limits.rust, warnings.shell, limits.shell, warnings.total);
    std::fs::write(out.join("summary.txt"), &summary)?;
    print!("{summary}");
    Ok(())
}

pub(super) fn run(options: &Options) -> Result<bool> {
    let baseline = read_baseline(options)?;
    let limits = &baseline.max_warnings;
    let (entries, functions) = collect_findings(options)?;
    let findings: Vec<_> = entries
        .iter()
        .filter(|entry| entry.crap > baseline.threshold)
        .collect();
    let rust_warnings = findings
        .iter()
        .filter(|entry| entry.language == "rust")
        .count();
    let warnings = Counts::new(rust_warnings, findings.len() - rust_warnings);
    let failures: Vec<_> = [
        ("rust", warnings.rust > limits.rust),
        ("shell", warnings.shell > limits.shell),
    ]
    .into_iter()
    .filter_map(|(language, failed)| failed.then_some(language))
    .collect();
    let failed = !failures.is_empty();
    write_reports(
        Path::new(required(options, "--output-dir")?),
        &entries,
        &findings,
        &functions,
        &warnings,
        &baseline,
        failed,
    )?;
    if failed {
        print_ratchet_failure(&baseline, &warnings, &findings, &failures);
    }
    Ok(failed)
}

fn collect_findings(options: &Options) -> Result<(Vec<Finding>, Counts)> {
    let root = std::env::current_dir()?.canonicalize()?;
    let mut entries = read_evidence(required(options, "--rust")?, "rust", &root)?;
    let shell = read_evidence(required(options, "--shell")?, "shell", &root)?;
    let functions = Counts::new(entries.len(), shell.len());
    entries.extend(shell);
    entries.sort_by(|a, b| {
        b.crap
            .total_cmp(&a.crap)
            .then_with(|| (a.language, &a.file, a.line).cmp(&(b.language, &b.file, b.line)))
    });
    Ok((entries, functions))
}

fn print_ratchet_failure(
    baseline: &Baseline,
    warnings: &Counts,
    findings: &[&Finding],
    failures: &[&str],
) {
    let limits = &baseline.max_warnings;
    let mut block = format!("Ratchet exceeded (CRAP > {}).\nrust: {}/{} warnings\nshell: {}/{} warnings\nTotal: {}/{} warnings\n",
        baseline.threshold, warnings.rust, limits.rust, warnings.shell, limits.shell, warnings.total, limits.total);
    // ghbrief retains up to 12,000 bytes including markers and the artifact hint.
    let budget = (11_500 - block.len()) / failures.len();
    for language in failures {
        block.push_str(&failure_rows(language, findings, budget));
    }
    failure(block.trim_end());
}
