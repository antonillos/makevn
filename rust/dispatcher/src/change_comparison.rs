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
        "direct" => direct_base(repo, base),
        "staged" if base.is_empty() => Ok(head.into()),
        "staged" => commit(repo, base),
        "worktree" => worktree_base(repo, base, head),
        "merge_result" => merge_parent(repo, base, head),
        _ => Err(format!("Unknown exact comparison mode: {mode}")),
    }
}

fn direct_base(repo: &Path, base: &str) -> Result<String, String> {
    if base.is_empty() {
        return Err("Direct comparison requires --base REF".into());
    }
    commit(repo, base)
}

fn worktree_base(repo: &Path, base: &str, head: &str) -> Result<String, String> {
    if base.is_empty() || commit(repo, base)? == head {
        return Ok(head.into());
    }
    Err("Worktree comparison uses HEAD as its base".into())
}

fn merge_parent(repo: &Path, base: &str, head: &str) -> Result<String, String> {
    let merge_head = commit(repo, "MERGE_HEAD").ok();
    if base.is_empty() {
        return merge_head.ok_or_else(invalid_merge_parent);
    }
    let base = commit(repo, base)?;
    let valid = match merge_head {
        Some(merge_head) => base == merge_head || base == head,
        None => is_committed_merge_parent(repo, &base, head)?,
    };
    valid.then_some(base).ok_or_else(invalid_merge_parent)
}

fn is_committed_merge_parent(repo: &Path, base: &str, head: &str) -> Result<bool, String> {
    let parents = git_text(repo, &["show", "-s", "--format=%P", head])?;
    let mut parents = parents.split_whitespace();
    Ok(parents.clone().count() > 1 && parents.any(|parent| parent == base))
}

fn invalid_merge_parent() -> String {
    "Merge-result comparison requires MERGE_HEAD or --base identifying a verified merge parent"
        .into()
}

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    let [first, second, third, fourth, fifth] = args else {
        return Err("Comparison requires REPO MODE BASE HEAD PURPOSE".into());
    };
    match first.to_str() {
        Some("lines") => print_changed_lines(Path::new(second), third, fourth, fifth),
        Some("crap") => write_crap_ranges(
            Path::new(second),
            &third.to_string_lossy(),
            &fourth.to_string_lossy(),
            Path::new(fifth),
        ),
        _ => print_comparison(Path::new(first), second, third, fourth, fifth == "preview"),
    }
}

fn print_changed_lines(
    repo: &Path,
    mode: &OsStr,
    base: &OsStr,
    path: &OsStr,
) -> Result<(), String> {
    let ranges = changed_ranges(
        repo,
        &mode.to_string_lossy(),
        &base.to_string_lossy(),
        &path.to_string_lossy(),
        false,
    )?;
    for number in ranges.into_iter().flatten() {
        println!("{number}");
    }
    Ok(())
}

fn print_comparison(
    repo: &Path,
    mode: &OsStr,
    base: &OsStr,
    head: &OsStr,
    preview: bool,
) -> Result<(), String> {
    let mode = mode.to_str().ok_or("Comparison mode must be UTF-8")?;
    let base = base.to_str().ok_or("Comparison base must be UTF-8")?;
    let head = head.to_str().ok_or("Comparison head must be UTF-8")?;
    let (base, paths) = compare(repo, mode, base, head, preview)?;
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
    let head = verified_head(repo, requested_head)?;
    let base = comparison_base(repo, mode, base, &head)?;
    let paths = comparison_paths(repo, &base, mode == "staged", preview)?;
    Ok((base, paths))
}

fn verified_head(repo: &Path, requested_head: &str) -> Result<String, String> {
    let head = commit(repo, "HEAD")?;
    if !requested_head.is_empty() && commit(repo, requested_head)? != head {
        return Err("The comparison head must match the checkout HEAD".into());
    }
    if !git_text(repo, &["ls-files", "--unmerged", "-z"])?.is_empty() {
        return Err("Resolve and stage all merge conflicts before comparing changes".into());
    }
    Ok(head)
}

fn comparison_paths(
    repo: &Path,
    base: &str,
    staged: bool,
    preview: bool,
) -> Result<Vec<String>, String> {
    let mut args = vec!["diff", "--no-ext-diff", "--no-renames", "--name-only", "-z"];
    if staged {
        require_staged_worktree(repo, preview)?;
        args.push("--cached");
    }
    args.extend([base, "--"]);
    let paths = git_text(repo, &args)?;
    collect_paths(&paths)
}

fn require_staged_worktree(repo: &Path, preview: bool) -> Result<(), String> {
    if !preview
        && !git_text(repo, &["diff", "--no-ext-diff", "--name-only", "-z", "--"])?.is_empty()
    {
        return Err("Staged verification requires the tracked worktree to match the index".into());
    }
    Ok(())
}

fn collect_paths(paths: &str) -> Result<Vec<String>, String> {
    let mut unique = BTreeSet::new();
    for path in paths.split_terminator('\0') {
        if path.chars().any(char::is_control) {
            return Err("Cannot compare paths containing control characters".into());
        }
        unique.insert(path.to_owned());
    }
    Ok(unique.into_iter().collect())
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

fn hunk_coordinates(line: &str) -> Option<(usize, usize)> {
    let range = hunk_target(line)?;
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

fn hunk_target(line: &str) -> Option<&str> {
    let (_, coordinates) = line.strip_prefix("@@ -")?.split_once(" +")?;
    coordinates.split_once(" @@").map(|(range, _)| range)
}

fn hunk_range(line: &str, include_deletions: bool) -> Option<RangeInclusive<usize>> {
    let (start, count) = hunk_coordinates(line)?;
    if count == 0 && !include_deletions {
        return None;
    }
    let start = start.max(1);
    Some(start..=start.checked_add(count.max(1) - 1)?)
}

fn is_java_source(repo: &Path, path: &str) -> bool {
    path.ends_with(".java")
        && (path.starts_with("src/main/java/") || path.contains("/src/main/java/"))
        && repo.join(path).is_file()
}

fn crap_file_ranges(
    repo: &Path,
    mode: &str,
    base: &str,
    paths: Vec<String>,
) -> Result<BTreeMap<String, Vec<[usize; 2]>>, String> {
    let mut files = BTreeMap::new();
    for path in paths.into_iter().filter(|path| is_java_source(repo, path)) {
        let ranges = changed_ranges(repo, mode, base, &path, true)?;
        if !ranges.is_empty() {
            files.insert(
                path,
                ranges
                    .into_iter()
                    .map(|range| [*range.start(), *range.end()])
                    .collect(),
            );
        }
    }
    Ok(files)
}

fn write_crap_ranges(repo: &Path, mode: &str, base: &str, output: &Path) -> Result<(), String> {
    let (_, paths) = compare(repo, mode, base, "", false)?;
    let files = crap_file_ranges(repo, mode, base, paths)?;
    fs::write(
        output,
        serde_json::json!({"base": base, "merge_base": base, "files": files}).to_string(),
    )
    .map_err(|error| format!("Cannot write changed-line evidence: {error}"))
}

#[cfg(test)]
#[path = "change_comparison_test.rs"]
mod tests;
