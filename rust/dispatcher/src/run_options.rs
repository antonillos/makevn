use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LocalRepository {
    #[default]
    Default,
    Worktree,
    Isolated,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunOptions {
    local_containers: Option<bool>,
    offline: bool,
    local_repository: LocalRepository,
    managed_it: bool,
}

pub(crate) const COMMON_OPTIONS: &[&str] = &["local-containers", "offline", "local-repository"];
pub(crate) const MANAGED_IT: &str = "managed-it";
pub(crate) const REPOSITORIES: &[&str] = &["default", "worktree", "isolated"];
pub(crate) const COMPOSITE_REPOSITORY: &str = "MAKEVN_INTERNAL_COMPOSITE_REPOSITORY";
const SCOPED_FORMAT_REPO: &str = "MAKEVN_INTERNAL_SCOPED_FORMAT_REPO";

pub(crate) fn maven_command(command: &str) -> bool {
    matches!(
        command,
        "build"
            | "compile"
            | "test-compile"
            | "compile-tests"
            | "validate"
            | "package"
            | "clean"
            | "release-prepare-dry-run"
            | "test"
            | "verify-ut"
            | "verify-ut-coverage"
            | "verify-it"
            | "verify-it-coverage"
            | "verify"
            | "verify-changes"
            | "pr-verify"
            | "test-impact-init"
            | "coverage"
            | "coverage-changes"
            | "crap"
            | "crap-changes"
            | "format"
            | "checkstyle"
            | "karate-test"
            | "karate-all"
            | "run-app"
            | "run-app-bg"
            | "mutation"
    )
}

pub(crate) fn managed_it_command(command: &str) -> bool {
    matches!(
        command,
        "test" | "verify" | "verify-it" | "verify-it-coverage" | "verify-changes"
    )
}

impl RunOptions {
    pub(crate) fn extract(
        command: &str,
        args: Vec<OsString>,
    ) -> Result<(Self, Vec<OsString>), String> {
        let mut options = Self::default();
        let mut remaining = Vec::new();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--" {
                remaining.push(arg);
                remaining.extend(args);
                break;
            }
            let text = arg.to_str().unwrap_or_default();
            if !options.take(command, text, &mut args)? {
                let takes_value =
                    crate::command_local_option_takes_value(&OsString::from(command), &arg)
                        || crate::command_option_takes_value(&arg)
                        || crate::maven_option_takes_value(&arg);
                remaining.push(arg);
                if takes_value {
                    remaining.extend(args.next());
                }
            }
        }
        Ok((options, remaining))
    }

    fn take(
        &mut self,
        command: &str,
        arg: &str,
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, String> {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(key, value)| (key, Some(value)));
        let name = flag.strip_prefix("--").unwrap_or_default();
        let supported = match name {
            MANAGED_IT => managed_it_command(command),
            option if COMMON_OPTIONS.contains(&option) => maven_command(command),
            _ => return Ok(false),
        };
        if !supported {
            return Err(format!("{flag} is unsupported for {command}"));
        }
        match name {
            "offline" => self.offline = boolean(flag, inline.unwrap_or("true"))?,
            MANAGED_IT => self.managed_it = boolean(flag, inline.unwrap_or("true"))?,
            "local-containers" => {
                let value = option_value(inline, args);
                self.local_containers = Some(boolean(flag, &value)?);
            }
            "local-repository" => {
                self.local_repository = match option_value(inline, args).as_str() {
                    "default" => LocalRepository::Default,
                    "worktree" => LocalRepository::Worktree,
                    "isolated" => LocalRepository::Isolated,
                    _ => return Err(format!("{flag} requires default, worktree or isolated")),
                };
            }
            _ => unreachable!(),
        }
        Ok(true)
    }

    pub(crate) fn configure(
        self,
        command: &mut Command,
        repo: &Path,
        scoped_format: bool,
    ) -> Result<Option<IsolatedRepository>, String> {
        for name in [
            "MAKEVN_RUN_LOCAL_CONTAINERS",
            "MAKEVN_RUN_OFFLINE",
            "MAKEVN_RUN_MAVEN_REPOSITORY",
            "MAKEVN_RUN_MANAGED_IT",
            "MAKEVN_MANAGED_IT_ACTIVE",
            COMPOSITE_REPOSITORY,
            SCOPED_FORMAT_REPO,
        ] {
            command.env_remove(name);
        }
        if let Some(value) = self.local_containers {
            command.env("MAKEVN_RUN_LOCAL_CONTAINERS", value.to_string());
        }
        if self.offline {
            command.env("MAKEVN_RUN_OFFLINE", "true");
        }
        if self.managed_it {
            command.env("MAKEVN_RUN_MANAGED_IT", "true");
        }
        if scoped_format && self.local_repository == LocalRepository::Default {
            if let Some(repository) = scoped_format_repository() {
                command.env("MAKEVN_RUN_MAVEN_REPOSITORY", repository);
            }
        }
        let repository = match self.local_repository {
            LocalRepository::Default => return Ok(None),
            LocalRepository::Worktree => repo.join(".makevn/maven-repository"),
            LocalRepository::Isolated => {
                if let Some(repository) = composite_repository(repo) {
                    command.env("MAKEVN_RUN_MAVEN_REPOSITORY", repository);
                    return Ok(None);
                }
                let repository = IsolatedRepository::create(repo)?;
                command.env("MAKEVN_RUN_MAVEN_REPOSITORY", repository.path());
                return Ok(Some(repository));
            }
        };
        prepare_repository(&repository)?;
        command.env("MAKEVN_RUN_MAVEN_REPOSITORY", repository);
        Ok(None)
    }
}

pub(crate) struct IsolatedRepository(PathBuf);

fn isolated_parent(repo: &Path) -> PathBuf {
    repo.join(".makevn/maven-isolated")
}

fn scoped_format_repository() -> Option<PathBuf> {
    let source = PathBuf::from(std::env::var_os(SCOPED_FORMAT_REPO)?);
    let path = PathBuf::from(std::env::var_os("MAKEVN_RUN_MAVEN_REPOSITORY")?);
    if path == source.join(".makevn/maven-repository") && is_real_directory(&path) {
        return Some(path);
    }
    validated_isolated_repository(&source, path)
}

fn composite_repository(repo: &Path) -> Option<PathBuf> {
    validated_isolated_repository(repo, PathBuf::from(std::env::var_os(COMPOSITE_REPOSITORY)?))
}

fn is_real_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_dir())
}

fn validated_isolated_repository(repo: &Path, path: PathBuf) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    if path.parent()? != isolated_parent(repo)
        || crate::mcp_execution::validate_id(name).is_err()
        || !is_real_directory(&path)
    {
        return None;
    }
    Some(path)
}

impl IsolatedRepository {
    pub(crate) fn create(repo: &Path) -> Result<Self, String> {
        let path = isolated_parent(repo).join(crate::mcp_execution::new_id()?);
        prepare_repository(&path)?;
        Ok(Self(path))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for IsolatedRepository {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            if error.kind() != std::io::ErrorKind::NotFound {
                eprintln!("Could not remove the isolated MakeVN Maven repository: {error}");
            }
        }
    }
}

pub(crate) fn maven_arguments(args: &[OsString]) -> Vec<OsString> {
    let offline = std::env::var_os("MAKEVN_RUN_OFFLINE").is_some_and(|value| value == "true");
    let repository = std::env::var_os("MAKEVN_RUN_MAVEN_REPOSITORY");
    let containers = std::env::var_os("MAKEVN_RUN_LOCAL_CONTAINERS");
    apply_maven_arguments(args, offline, repository, containers)
}

fn apply_maven_arguments(
    args: &[OsString],
    offline: bool,
    repository: Option<OsString>,
    containers: Option<OsString>,
) -> Vec<OsString> {
    let mut maven = args.iter();
    let executable = match maven.next() {
        Some(arg) if arg == "env" => maven.find(|arg| !arg.as_encoded_bytes().contains(&b'=')),
        executable => executable,
    };
    if !matches!(
        executable.and_then(|arg| Path::new(arg).file_name()?.to_str()),
        Some("mvn" | "mvnw" | "mvnd"),
    ) {
        return args.to_vec();
    }

    let executable_end = args.len() - maven.len();
    let option_end = args[executable_end..]
        .iter()
        .position(|arg| arg == "--")
        .map_or(args.len(), |index| executable_end + index);
    let mut result = Vec::new();
    if let Some(containers) = containers {
        let mut assignment = OsString::from("LOCAL_CONTAINERS=");
        assignment.push(containers);
        let executable_index = executable_end - 1;
        result.push("env".into());
        if executable_index > 0 {
            result.extend(
                args[1..executable_index]
                    .iter()
                    .filter(|arg| !arg.as_encoded_bytes().starts_with(b"LOCAL_CONTAINERS="))
                    .cloned(),
            );
        }
        result.push(assignment);
        result.extend_from_slice(&args[executable_index..option_end]);
    } else {
        result.extend_from_slice(&args[..option_end]);
    }
    if offline {
        result.push("--offline".into());
    }
    if let Some(repository) = repository {
        let mut property = OsString::from("-Dmaven.repo.local=");
        property.push(repository);
        result.push(property);
    }
    result.extend_from_slice(&args[option_end..]);
    result
}

fn prepare_repository(repository: &Path) -> Result<(), String> {
    let root = repository
        .ancestors()
        .find(|ancestor| ancestor.file_name().is_some_and(|name| name == ".makevn"))
        .ok_or("Could not locate MakeVN state for the Maven local repository.")?;
    for directory in repository
        .ancestors()
        .take_while(|path| *path != root)
        .chain([root])
    {
        if let Ok(metadata) = fs::symlink_metadata(directory) {
            if !metadata.file_type().is_dir() {
                return Err("The MakeVN Maven repository path must contain only real directories. Move the conflicting path before retrying.".into());
            }
        }
    }
    DirBuilder::new().recursive(true).mode(0o700).create(repository)
        .map_err(|_| "Could not create the MakeVN Maven repository. Check worktree state directory permissions.".into())
}

fn option_value(inline: Option<&str>, args: &mut impl Iterator<Item = OsString>) -> String {
    inline
        .map(str::to_owned)
        .or_else(|| args.next()?.into_string().ok())
        .unwrap_or_default()
}

fn boolean(flag: &str, value: &str) -> Result<bool, String> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(format!("{flag} requires true or false")),
    }
}

#[cfg(test)]
#[path = "run_options_test.rs"]
mod tests;
