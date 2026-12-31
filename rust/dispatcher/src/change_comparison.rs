use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::ops::RangeInclusive;
use std::path::Path;
use std::process::Command;

pub(crate) fn git(repo: &Path, args: &[&OsStr]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|error| format!("Cannot run Git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Git comparison failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

fn git_text(repo: &Path, args: &[&str]) -> Result<String, String> {
    let args: Vec<_> = args.iter().map(OsStr::new).collect();
    String::from_utf8(git(repo, &args)?)
        .map_err(|_| "Comparison contains a path or ref that is not valid UTF-8".into())
}

fn commit(repo: &Path, reference: &str) -> Result<String, String> {
    Ok(git_text(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{reference}^{{commit}}"),
        ],
    )?
    .trim_end()
    .into())
}

fn comparison_base(repo: &Path, mode: &str, base: &str, head: &str) -> Result<String, String> {
    match mode {
        "direct" if base.is_empty() => Err("Direct comparison requires --base REF".into()),
        "direct" => commit(repo, base),
        "staged" if !base.is_empty() => commit(repo, base),
        "staged" => Ok(head.into()),
        "worktree" if base.is_empty() || commit(repo, base)? == head => Ok(head.into()),
        "worktree" => Err("Worktree comparison uses HEAD as its base".into()),
        "merge_result" => merge_parent(repo, base, head),
        _ => Err(format!("Unknown exact comparison mode: {mode}")),
    }
}

fn merge_parent(repo: &Path, base: &str, head: &str) -> Result<String, String> {
    if let Ok(merge_head) = commit(repo, "MERGE_HEAD") {
        if base.is_empty() {
            return Ok(merge_head);
        }
        let base = commit(repo, base)?;
        if base == merge_head || base == head {
            return Ok(base);
        }
    } else if !base.is_empty() {
        let base = commit(repo, base)?;
        let parents = git_text(repo, &["show", "-s", "--format=%P", head])?;
        if parents.split_whitespace().count() > 1
            && parents.split_whitespace().any(|parent| parent == base)
        {
            return Ok(base);
        }
    }
    Err(
        "Merge-result comparison requires MERGE_HEAD or --base identifying a verified merge parent"
            .into(),
    )
}

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    if let [operation, repo, mode, base, input] = args {
        let repo = Path::new(repo);
        if operation == "lines" {
            for number in changed_ranges(
                repo,
                &mode.to_string_lossy(),
                &base.to_string_lossy(),
                &input.to_string_lossy(),
                false,
            )?
            .into_iter()
            .flatten()
            {
                println!("{number}");
            }
            return Ok(());
        }
        if operation == "crap" {
            return write_crap_ranges(
                repo,
                &mode.to_string_lossy(),
                &base.to_string_lossy(),
                Path::new(input),
            );
        }
    }
    let [repo, mode, base, head, purpose] = args else {
        return Err("Comparison requires REPO MODE BASE HEAD PURPOSE".into());
    };
    let repo = Path::new(repo);
    let mode = mode.to_str().ok_or("Comparison mode must be UTF-8")?;
    let base = base.to_str().ok_or("Comparison base must be UTF-8")?;
    let head = head.to_str().ok_or("Comparison head must be UTF-8")?;
    let (base, paths) = compare(repo, mode, base, head, purpose == "preview")?;
    println!("{base}");
    for path in paths {
        println!("{path}");
    }
    Ok(())
}

fn compare(
    repo: &Path,
    mode: &str,
    base: &str,
    requested_head: &str,
    preview: bool,
) -> Result<(String, Vec<String>), String> {
    let head = commit(repo, "HEAD")?;
    if !requested_head.is_empty() && commit(repo, requested_head)? != head {
        return Err("The comparison head must match the checkout HEAD".into());
    }
    if !git_text(repo, &["ls-files", "--unmerged", "-z"])?.is_empty() {
        return Err("Resolve and stage all merge conflicts before comparing changes".into());
    }
    let base = comparison_base(repo, mode, base, &head)?;
    let mut args = vec!["diff", "--no-ext-diff", "--no-renames", "--name-only", "-z"];
    if mode == "staged" {
        args.push("--cached");
        if !preview
            && !git_text(repo, &["diff", "--no-ext-diff", "--name-only", "-z", "--"])?.is_empty()
        {
            return Err(
                "Staged verification requires the tracked worktree to match the index".into(),
            );
        }
    }
    args.extend([base.as_str(), "--"]);
    let mut paths = BTreeSet::new();
    for path in git_text(repo, &args)?.split_terminator('\0') {
        if path.chars().any(char::is_control) {
            return Err("Cannot compare paths containing control characters".into());
        }
        paths.insert(path.to_owned());
    }
    Ok((base, paths.into_iter().collect()))
}

fn changed_ranges(
    repo: &Path,
    mode: &str,
    base: &str,
    path: &str,
    include_deletions: bool,
) -> Result<Vec<RangeInclusive<usize>>, String> {
    let literal = format!(":(top,literal){path}");
    let mut args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--unified=0",
    ];
    if mode == "staged" {
        args.push("--cached");
    }
    args.extend([base, "--", literal.as_str()]);
    let args: Vec<_> = args.iter().map(OsStr::new).collect();
    let output = git(repo, &args)?;
    Ok(String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| hunk_range(line, include_deletions))
        .collect())
}

fn hunk_range(line: &str, include_deletions: bool) -> Option<RangeInclusive<usize>> {
    let (_, coordinates) = line.strip_prefix("@@ -")?.split_once(" +")?;
    let (range, _) = coordinates.split_once(" @@")?;
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    let start = start.parse::<usize>().ok()?.max(1);
    let count = count.parse::<usize>().ok()?;
    if count == 0 && !include_deletions {
        return None;
    }
    Some(start..=start.checked_add(count.max(1) - 1)?)
}

fn write_crap_ranges(repo: &Path, mode: &str, base: &str, output: &Path) -> Result<(), String> {
    let (_, paths) = compare(repo, mode, base, "", false)?;
    let mut files = BTreeMap::new();
    for path in paths {
        if !path.ends_with(".java")
            || !(path.starts_with("src/main/java/") || path.contains("/src/main/java/"))
            || !repo.join(&path).is_file()
        {
            continue;
        }
        let ranges = changed_ranges(repo, mode, base, &path, true)?;
        if !ranges.is_empty() {
            files.insert(
                path,
                ranges
                    .into_iter()
                    .map(|range| [*range.start(), *range.end()])
                    .collect::<Vec<_>>(),
            );
        }
    }
    fs::write(
        output,
        serde_json::json!({"base": base, "merge_base": base, "files": files}).to_string(),
    )
    .map_err(|error| format!("Cannot write changed-line evidence: {error}"))
}

#[cfg(test)]
#[path = "change_comparison_test.rs"]
mod tests;
