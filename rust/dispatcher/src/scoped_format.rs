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
    let separator = arguments
        .iter()
        .position(|arg| arg == "--")
        .ok_or("Missing scoped format argument separator")?;
    let (files, tail) = arguments.split_at(separator);
    let mut formatter_args = Vec::new();
    if !module.is_empty() {
        formatter_args.extend([OsString::from("--module"), module.clone()]);
    }
    if daemon == "true" {
        formatter_args.push("--mvnd".into());
    }
    if std::env::var_os("MAKEVN_RUN_OFFLINE").is_some_and(|value| value == "true") {
        formatter_args.push("--offline".into());
    }
    if let Some(value) = std::env::var_os("MAKEVN_RUN_LOCAL_CONTAINERS") {
        formatter_args.extend([OsString::from("--local-containers"), value]);
    }
    formatter_args.extend_from_slice(tail);
    let repo = fs::canonicalize(repo).map_err(|error| error.to_string())?;
    let formatter = std::env::current_exe().map_err(|error| error.to_string())?;
    let tree = capture(&repo, scope == "changed", files)?;
    if tree.selected.is_empty() {
        println!("No files selected for formatting.");
        return Ok(());
    }
    let sandbox = Sandbox::new(&std::env::temp_dir())?;
    copy_worktree(&repo, &sandbox.0, &tree.files)?;
    let status = Command::new(formatter)
        .arg0("makevn")
        .arg("--repo")
        .arg(&sandbox.0)
        .args(["--compact", "format", "--apply"])
        .args(formatter_args)
        .current_dir(&sandbox.0)
        .env("MAKEVN_INTERNAL_SCOPED_FORMAT_REPO", &repo)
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
    finish(&repo, &sandbox.0, tree.selected, apply == "true")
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
    if changed && !files.is_empty() {
        return Err("--scope changed cannot be combined with --files".into());
    }
    let candidates: BTreeSet<_> = if changed {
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
        changed
    } else {
        files.iter().map(PathBuf::from).collect()
    };
    let mut selected = Vec::new();
    for path in candidates {
        if !allowed_path(&path) || !listed.contains(&path) {
            if changed {
                continue;
            }
            return Err(format!(
                "Unsafe or untracked ignored formatting path: {}",
                path.display()
            ));
        }
        let Some(source) = regular_path(repo, &path)? else {
            if changed {
                continue;
            }
            return Err(format!(
                "Formatting path is missing, linked, or not a regular file: {}",
                path.display()
            ));
        };
        let original = fs::read(&source)
            .map_err(|error| format!("Cannot read {}: {error}", source.display()))?;
        selected.push((path, original));
    }
    Ok(Selection {
        files: listed,
        selected,
    })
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
        match fs::symlink_metadata(&path) {
            Ok(meta) if parts.peek().is_some() && meta.is_dir() => {}
            Ok(meta) if parts.peek().is_none() && meta.is_file() => return Ok(Some(path)),
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("Cannot inspect {}: {error}", path.display())),
        }
    }
    Ok(None)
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

fn finish(
    repo: &Path,
    copy: &Path,
    selected: Vec<(PathBuf, Vec<u8>)>,
    apply: bool,
) -> Result<(), String> {
    let mut edits = Vec::new();
    for (relative, original) in selected {
        let source = regular_path(copy, &relative)?
            .ok_or_else(|| format!("Formatter removed {}", relative.display()))?;
        let formatted = fs::read(source).map_err(|error| error.to_string())?;
        if formatted != original {
            edits.push((relative, original, formatted));
        }
    }
    if edits.is_empty() {
        println!("Selected files are already formatted.");
        return Ok(());
    }
    if !apply {
        for (relative, _, _) in edits {
            eprintln!("Formatting required: {}", relative.display());
        }
        return Err("Selected files need formatting".into());
    }

    // Prepare everything before replacing any checkout file. Each replacement is atomic.
    let mut replacements = Vec::new();
    for (relative, original, formatted) in edits {
        let target = regular_path(repo, &relative)?
            .ok_or_else(|| format!("Selected file disappeared: {}", relative.display()))?;
        if fs::read(&target).map_err(|error| error.to_string())? != original {
            return Err(format!(
                "Selected file changed while formatting: {}",
                relative.display()
            ));
        }
        let staging = Sandbox::new(target.parent().expect("selected file is in the checkout"))?;
        let replacement = staging.0.join("replacement");
        fs::write(&replacement, formatted)
            .and_then(|_| {
                fs::set_permissions(
                    &replacement,
                    fs::Permissions::from_mode(fs::metadata(&target)?.permissions().mode()),
                )
            })
            .map_err(|error| format!("Cannot stage {}: {error}", relative.display()))?;
        replacements.push((staging, replacement, relative, original));
    }
    for (_staging, replacement, relative, original) in replacements {
        let target = regular_path(repo, &relative)?
            .ok_or_else(|| format!("Selected file disappeared: {}", relative.display()))?;
        if fs::read(&target).map_err(|error| error.to_string())? != original {
            return Err(format!(
                "Selected file changed while formatting: {}",
                relative.display()
            ));
        }
        fs::rename(replacement, &target)
            .map_err(|error| format!("Cannot replace {}: {error}", relative.display()))?;
        println!("Formatted {}", relative.display());
    }
    Ok(())
}
