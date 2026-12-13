use super::{read_json, required, write_json, Entry, Options, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Coverage = BTreeMap<PathBuf, Vec<Option<i64>>>;

#[derive(Deserialize)]
struct Metric {
    file: PathBuf,
    func: String,
    lineno: Option<usize>,
    ccn: f64,
}

fn merge_coverage(payload: BTreeMap<String, Value>) -> Coverage {
    let mut merged = Coverage::new();
    for result in payload.values() {
        let Some(files) = result["coverage"].as_object() else {
            continue;
        };
        for (path, value) in files {
            let Some(lines) = value.as_array().or_else(|| value["lines"].as_array()) else {
                continue;
            };
            let path = PathBuf::from(path);
            let current = merged
                .entry(path.canonicalize().unwrap_or(path))
                .or_default();
            current.resize(current.len().max(lines.len()), None);
            for (slot, hits) in current.iter_mut().zip(lines) {
                if let Some(hits) = hits.as_i64() {
                    *slot = Some(slot.unwrap_or(0) + hits);
                }
            }
        }
    }
    merged
}

fn function_end(lines: &[&str], start: usize, bash: &str) -> Result<usize> {
    for end in (start..=lines.len()).filter(|end| lines[end - 1].contains('}')) {
        let mut child = Command::new(bash)
            .arg("-n")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let input = lines[start - 1..end].join("\n") + "\n";
        let write = child
            .stdin
            .take()
            .ok_or("missing Bash stdin")?
            .write_all(input.as_bytes());
        if child.wait()?.success() {
            write?;
            return Ok(end);
        }
    }
    Err(format!("cannot determine function end at line {start}").into())
}

fn read_metrics(path: &str, root: &Path) -> Result<BTreeMap<PathBuf, Vec<Metric>>> {
    let mut sources = BTreeMap::<_, Vec<_>>::new();
    for row in csv::Reader::from_path(path)?.deserialize::<Metric>() {
        let metric = row?;
        if matches!(metric.func.as_str(), "<begin>" | "<end>") {
            continue;
        }
        let source = resolve_source(root, &metric.file)?;
        sources.entry(source).or_default().push(metric);
    }
    if sources.is_empty() {
        return Err("ShellMetrics produced no functions".into());
    }
    Ok(sources)
}

fn resolve_source(root: &Path, file: &Path) -> Result<PathBuf> {
    let source = root.join(file).canonicalize()?;
    if !source.starts_with(root) {
        return Err(format!("source escapes repository: {}", source.display()).into());
    }
    Ok(source)
}

fn entry(
    metric: Metric,
    file: &Path,
    range: (usize, usize),
    hits: impl Iterator<Item = i64>,
) -> Entry {
    let (count, covered) = hits.fold((0, 0), |(count, covered), hit| {
        (count + 1, covered + usize::from(hit > 0))
    });
    let coverage = match (count, metric.func.as_str()) {
        (0, "<main>") => Some(100.0),
        (0, _) => None,
        _ => Some(covered as f64 * 100.0 / count as f64),
    };
    let crap =
        coverage.map(|coverage| metric.ccn.powi(2) * (1.0 - coverage / 100.0).powi(3) + metric.ccn);
    Entry {
        file: file.display().to_string(),
        line: range.0,
        end_line: Some(range.1),
        function: metric.func,
        cyclomatic: metric.ccn,
        coverage,
        crap,
        status: Some(
            if crap.is_some() {
                "measured"
            } else {
                "missing-coverage"
            }
            .into(),
        ),
    }
}

fn source_entries(
    source: &Path,
    file: &Path,
    mut metrics: Vec<Metric>,
    coverage: &[Option<i64>],
    bash: &str,
) -> Result<Vec<Entry>> {
    let source = std::fs::read_to_string(source)?;
    let lines: Vec<_> = source.lines().collect();
    let line = |metric: &Metric| metric.lineno.unwrap_or(1).max(1);
    metrics.sort_by_key(|metric| (line(metric), metric.func == "<main>"));
    let ranges: BTreeMap<_, _> = metrics
        .iter()
        .filter(|metric| metric.func != "<main>")
        .map(|metric| function_end(&lines, line(metric), bash).map(|end| (line(metric), end)))
        .collect::<Result<_>>()?;
    let function_lines: BTreeSet<_> = ranges
        .iter()
        .flat_map(|(&start, &end)| start..=end)
        .collect();
    Ok(metrics
        .into_iter()
        .map(|metric| {
            let main = metric.func == "<main>";
            let range = if main {
                (1, lines.len())
            } else {
                (line(&metric), ranges[&line(&metric)])
            };
            let hits = coverage
                .iter()
                .enumerate()
                .skip(range.0 - 1)
                .take(range.1.saturating_sub(range.0 - 1))
                .filter(|(index, _)| !main || !function_lines.contains(&(index + 1)))
                .filter_map(|(_, hit)| *hit);
            entry(metric, file, range, hits)
        })
        .collect())
}

fn ensure_sources_covered(
    sources: &BTreeMap<PathBuf, Vec<Metric>>,
    coverage: &Coverage,
    root: &Path,
) -> Result<()> {
    let missing: Vec<_> = sources
        .keys()
        .filter(|path| !coverage.contains_key(*path))
        .take(10)
        .map(|path| {
            path.strip_prefix(root)
                .unwrap_or(path)
                .display()
                .to_string()
        })
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "Bash coverage is missing production files: {}",
            missing.join(", ")
        )
        .into());
    }
    Ok(())
}

fn collect_entries(
    sources: BTreeMap<PathBuf, Vec<Metric>>,
    coverage: &Coverage,
    root: &Path,
    bash: &str,
) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for (source, metrics) in sources {
        let file = source.strip_prefix(root)?;
        entries.extend(
            source_entries(&source, file, metrics, &coverage[&source], bash).map_err(|error| {
                format!(
                    "cannot parse Bash function ranges in {}: {error}",
                    file.display()
                )
            })?,
        );
    }
    if !entries.iter().any(|entry| entry.crap.is_some()) {
        return Err("shell CRAP report contains no measured functions".into());
    }
    Ok(entries)
}

fn shell_inputs(
    options: &Options,
    root: &Path,
) -> Result<(Coverage, BTreeMap<PathBuf, Vec<Metric>>)> {
    let coverage = merge_coverage(
        read_json(required(options, "--coverage")?)
            .map_err(|error| format!("invalid Bashcov result set: {error}"))?,
    );
    let sources = read_metrics(required(options, "--complexity")?, root)
        .map_err(|error| format!("invalid ShellMetrics CSV: {error}"))?;
    Ok((coverage, sources))
}

pub(super) fn run(options: &Options) -> Result<()> {
    let root = Path::new(required(options, "--root")?).canonicalize()?;
    let bash = options
        .get("--bash")
        .cloned()
        .or_else(|| std::env::var("MAKEVN_CRAP_BASH").ok())
        .unwrap_or_else(|| "bash".into());
    let (coverage, sources) = shell_inputs(options, &root)?;
    ensure_sources_covered(&sources, &coverage, &root)?;
    let entries = collect_entries(sources, &coverage, &root, &bash)?;
    write_json(
        Path::new(required(options, "--output")?),
        &json!({
            "entries": entries, "diagnostics": {"functions": entries.len(), "missing_coverage": 0}
        }),
    )
}
