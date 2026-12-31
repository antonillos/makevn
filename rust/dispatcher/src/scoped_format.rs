use crate::change_comparison::git;
use std::collections::BTreeSet;
use std::ffi::{CStr, OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(parent: &Path) -> Result<Self, String> {
        let template = parent.join("makevn-format.XXXXXXXX");
        let mut bytes = template.as_os_str().as_bytes().to_vec();
        bytes.push(0);
        // mkdtemp replaces the suffix and creates a directory accessible only to this user.
        let pointer = unsafe { libc::mkdtemp(bytes.as_mut_ptr().cast()) };
        if pointer.is_null() {
            return Err(format!(
                "Cannot create private formatting directory: {}",
                std::io::Error::last_os_error()
            ));
        }
        let path = unsafe { CStr::from_ptr(pointer) };
        Ok(Self(PathBuf::from(OsStr::from_bytes(path.to_bytes()))))
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    let [repo, apply, scope, module, daemon, arguments @ ..] = args else {
        return Err(
            "Scoped format requires REPO APPLY SCOPE MODULE DAEMON [FILES] -- [MAVEN ARGS]".into(),
        );
    };
    let (files, tail) = split_arguments(arguments)?;
    let formatter_args = formatter_arguments(module, daemon, tail);
    let repo = fs::canonicalize(repo).map_err(|error| error.to_string())?;
    let formatter = std::env::current_exe().map_err(|error| error.to_string())?;
    let tree = capture(&repo, scope == "changed", files)?;
    format_tree(&repo, &formatter, formatter_args, tree, apply == "true")
}

fn split_arguments(arguments: &[OsString]) -> Result<(&[OsString], &[OsString]), String> {
    let separator = arguments
        .iter()
        .position(|arg| arg == "--")
        .ok_or("Missing scoped format argument separator")?;
    Ok(arguments.split_at(separator))
}

fn formatter_arguments(module: &OsStr, daemon: &OsStr, tail: &[OsString]) -> Vec<OsString> {
    let mut args = Vec::new();
    if !module.is_empty() {
        args.extend([OsString::from("--module"), module.to_owned()]);
    }
    if daemon == "true" {
        args.push("--mvnd".into());
    }
    if std::env::var_os("MAKEVN_RUN_OFFLINE").is_some_and(|value| value == "true") {
        args.push("--offline".into());
    }
    if let Some(value) = std::env::var_os("MAKEVN_RUN_LOCAL_CONTAINERS") {
        args.extend([OsString::from("--local-containers"), value]);
    }
    args.extend_from_slice(tail);
    args
}

fn format_tree(
    repo: &Path,
    formatter: &Path,
    args: Vec<OsString>,
    tree: Selection,
    apply: bool,
) -> Result<(), String> {
    if tree.selected.is_empty() {
        println!("No files selected for formatting.");
        return Ok(());
    }
    let sandbox = Sandbox::new(&std::env::temp_dir())?;
    copy_worktree(repo, &sandbox.0, &tree.files)?;
    run_formatter(repo, &sandbox.0, formatter, args)?;
    finish(repo, &sandbox.0, tree.selected, apply)
}

fn run_formatter(
    repo: &Path,
    sandbox: &Path,
    formatter: &Path,
    args: Vec<OsString>,
) -> Result<(), String> {
    let status = Command::new(formatter)
        .arg0("makevn")
        .arg("--repo")
        .arg(sandbox)
        .args(["--compact", "format", "--apply"])
        .args(args)
        .current_dir(sandbox)
        .env("MAKEVN_INTERNAL_SCOPED_FORMAT_REPO", repo)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("MAKEVN_BACKEND_METADATA_OUT")
        .env_remove("MAKEVN_BACKEND_PHASE_DIR")
        .env_remove("MAKEVN_BACKEND_DETAIL_OUT")
        .env_remove("MAKEVN_MCP_PHASE_OUT")
        .status()
        .map_err(|error| format!("Cannot run formatter: {error}"))?;
    if !status.success() {
        return Err(format!("Scoped formatter failed ({status})"));
    }
    Ok(())
}

struct Selection {
    files: BTreeSet<PathBuf>,
    selected: Vec<(PathBuf, Vec<u8>)>,
}

fn capture(repo: &Path, changed: bool, files: &[OsString]) -> Result<Selection, String> {
    let listed = git_paths(
        repo,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    let candidates = format_candidates(repo, changed, files)?;
    let mut selected = Vec::new();
    for path in candidates {
        if let Some(original) = capture_file(repo, &path, &listed, changed)? {
            selected.push((path, original));
        }
    }
    Ok(Selection {
        files: listed,
        selected,
    })
}

fn format_candidates(
    repo: &Path,
    changed: bool,
    files: &[OsString],
) -> Result<BTreeSet<PathBuf>, String> {
    if !changed {
        return Ok(files.iter().map(PathBuf::from).collect());
    }
    if !files.is_empty() {
        return Err("--scope changed cannot be combined with --files".into());
    }
    changed_paths(repo)
}

fn changed_paths(repo: &Path) -> Result<BTreeSet<PathBuf>, String> {
    let mut changed = git_paths(
        repo,
        &[
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            "HEAD",
            "--",
        ],
    )?;
    changed.extend(git_paths(
        repo,
        &["ls-files", "-z", "--others", "--exclude-standard"],
    )?);
    Ok(changed)
}

fn capture_file(
    repo: &Path,
    path: &Path,
    listed: &BTreeSet<PathBuf>,
    changed: bool,
) -> Result<Option<Vec<u8>>, String> {
    let Some(source) = selected_source(repo, path, listed, changed)? else {
        return Ok(None);
    };
    fs::read(&source)
        .map(Some)
        .map_err(|error| format!("Cannot read {}: {error}", source.display()))
}

fn selected_source(
    repo: &Path,
    path: &Path,
    listed: &BTreeSet<PathBuf>,
    changed: bool,
) -> Result<Option<PathBuf>, String> {
    if !allowed_path(path) || !listed.contains(path) {
        return unavailable_path(changed, path, "Unsafe or untracked ignored formatting path");
    }
    match regular_path(repo, path)? {
        Some(source) => Ok(Some(source)),
        None => unavailable_path(
            changed,
            path,
            "Formatting path is missing, linked, or not a regular file",
        ),
    }
}

fn unavailable_path(changed: bool, path: &Path, reason: &str) -> Result<Option<PathBuf>, String> {
    if changed {
        Ok(None)
    } else {
        Err(format!("{reason}: {}", path.display()))
    }
}

fn git_paths(repo: &Path, args: &[&str]) -> Result<BTreeSet<PathBuf>, String> {
    let args: Vec<_> = args.iter().map(OsStr::new).collect();
    Ok(git(repo, &args)?
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| PathBuf::from(OsString::from_vec(name.to_vec())))
        .collect())
}

fn allowed_path(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|part| {
        matches!(part, Component::Normal(name) if name != ".git" && name != ".makevn" && name != "target")
    })
}

fn regular_path(root: &Path, relative: &Path) -> Result<Option<PathBuf>, String> {
    let mut path = root.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        if !has_path_kind(&path, parts.peek().is_some())? {
            return Ok(None);
        }
    }
    Ok((path != root).then_some(path))
}

fn has_path_kind(path: &Path, directory: bool) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if directory => Ok(meta.is_dir()),
        Ok(meta) => Ok(meta.is_file()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("Cannot inspect {}: {error}", path.display())),
    }
}

fn copy_worktree(repo: &Path, destination: &Path, files: &BTreeSet<PathBuf>) -> Result<(), String> {
    let config = PathBuf::from(".makevn/config");
    for relative in files
        .iter()
        .filter(|path| allowed_path(path))
        .chain([&config])
    {
        if let Some(source) = regular_path(repo, relative)? {
            let target = destination.join(relative);
            fs::create_dir_all(
                target
                    .parent()
                    .expect("destination contains the project directory"),
            )
            .and_then(|_| fs::copy(&source, &target))
            .map_err(|error| format!("Cannot copy {} for formatting: {error}", source.display()))?;
        }
    }
    Ok(())
}

struct Edit {
    relative: PathBuf,
    original: Vec<u8>,
    formatted: Vec<u8>,
}

fn finish(
    repo: &Path,
    copy: &Path,
    selected: Vec<(PathBuf, Vec<u8>)>,
    apply: bool,
) -> Result<(), String> {
    let edits = collect_edits(copy, selected)?;
    if edits.is_empty() {
        println!("Selected files are already formatted.");
        return Ok(());
    }
    if !apply {
        return report_edits(&edits);
    }
    apply_edits(repo, edits)
}

fn report_edits(edits: &[Edit]) -> Result<(), String> {
    for edit in edits {
        eprintln!("Formatting required: {}", edit.relative.display());
    }
    Err("Selected files need formatting".into())
}

fn collect_edits(copy: &Path, selected: Vec<(PathBuf, Vec<u8>)>) -> Result<Vec<Edit>, String> {
    let mut edits = Vec::new();
    for (relative, original) in selected {
        let formatted = formatted_file(copy, &relative)?;
        if formatted != original {
            edits.push(Edit {
                relative,
                original,
                formatted,
            });
        }
    }
    Ok(edits)
}

fn formatted_file(copy: &Path, relative: &Path) -> Result<Vec<u8>, String> {
    let source = regular_path(copy, relative)?
        .ok_or_else(|| format!("Formatter removed {}", relative.display()))?;
    fs::read(source).map_err(|error| error.to_string())
}

struct Replacement {
    staging: Sandbox,
    relative: PathBuf,
    original: Vec<u8>,
}

fn apply_edits(repo: &Path, edits: Vec<Edit>) -> Result<(), String> {
    // Prepare everything before replacing any checkout file. Each replacement is atomic.
    let replacements = edits
        .into_iter()
        .map(|edit| stage_edit(repo, edit))
        .collect::<Result<Vec<_>, _>>()?;
    for replacement in replacements {
        replace_file(repo, replacement)?;
    }
    Ok(())
}

fn stage_edit(repo: &Path, edit: Edit) -> Result<Replacement, String> {
    let target = unchanged_target(repo, &edit.relative, &edit.original)?;
    let staging = Sandbox::new(target.parent().expect("selected file is in the checkout"))?;
    let replacement = staging.0.join("replacement");
    write_replacement(&replacement, &target, edit.formatted)
        .map_err(|error| format!("Cannot stage {}: {error}", edit.relative.display()))?;
    Ok(Replacement {
        staging,
        relative: edit.relative,
        original: edit.original,
    })
}

fn write_replacement(path: &Path, target: &Path, contents: Vec<u8>) -> std::io::Result<()> {
    fs::write(path, contents)?;
    let permissions = fs::metadata(target)?.permissions();
    fs::set_permissions(path, fs::Permissions::from_mode(permissions.mode()))
}

fn replace_file(repo: &Path, replacement: Replacement) -> Result<(), String> {
    let target = unchanged_target(repo, &replacement.relative, &replacement.original)?;
    fs::rename(replacement.staging.0.join("replacement"), &target)
        .map_err(|error| format!("Cannot replace {}: {error}", replacement.relative.display()))?;
    println!("Formatted {}", replacement.relative.display());
    Ok(())
}

fn unchanged_target(repo: &Path, relative: &Path, original: &[u8]) -> Result<PathBuf, String> {
    let target = regular_path(repo, relative)?
        .ok_or_else(|| format!("Selected file disappeared: {}", relative.display()))?;
    if fs::read(&target).map_err(|error| error.to_string())? != original {
        return Err(format!(
            "Selected file changed while formatting: {}",
            relative.display()
        ));
    }
    Ok(target)
}

#[cfg(test)]
#[path = "scoped_format_test.rs"]
mod tests;
