//! Inventory and ownership of the portable workflow skill bundle.
use crate::agent_transaction::error_text;
use crate::agent_transaction::{self, Changes};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[path = "agent_skill_diagnostics.rs"]
mod diagnostics;

const CAPABILITIES_VERSION: u32 = 1;

pub(crate) fn runtime_identity() -> serde_json::Value {
    identity(distributed_inventory().as_ref())
}

pub(crate) fn doctor_fields(repo: &Path) -> (serde_json::Value, Vec<diagnostics::SkillCopy>) {
    let distributed = distributed_inventory();
    let identity = identity(distributed.as_ref());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    (identity, project_copies(repo, distributed, home.as_deref()))
}

fn distributed_inventory() -> Option<Inventory> {
    let exe = std::env::current_exe().ok()?;
    let root = crate::install_root(&exe).ok()?;
    inventory(&source(&root), true).ok()
}

fn identity(distributed: Option<&Inventory>) -> serde_json::Value {
    serde_json::json!({
        "version": crate::makevn_version(),
        "revision": option_env!("MAKEVN_BUILD_REVISION").filter(|revision| !revision.is_empty()),
        "skillsFingerprint": distributed.map(diagnostics::fingerprint),
        "capabilitiesVersion": CAPABILITIES_VERSION,
    })
}

pub(crate) fn status_copies(
    repo: &Path,
    source: &Path,
    home: &Path,
) -> Vec<diagnostics::SkillCopy> {
    project_copies(repo, inventory(source, true).ok(), Some(home))
}

fn project_copies(
    repo: &Path,
    distributed: Option<Inventory>,
    home: Option<&Path>,
) -> Vec<diagnostics::SkillCopy> {
    let global = home.map(|path| path.join(".agents/skills"));
    diagnostics::inspect(repo, distributed, global.as_deref())
}

pub const NAMES: [&str; 6] = [
    "makevn",
    "makevn-test",
    "makevn-docker",
    "makevn-karate",
    "makevn-quality",
    "makevn-product-test",
];
const MANIFEST: &str = ".makevn-skills.json";
type Inventory = BTreeMap<String, Vec<u8>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    version: String,
    files: BTreeMap<String, String>,
}

fn collect(root: &Path, dir: &Path, files: &mut Inventory) -> Result<(), String> {
    agent_transaction::reject_links(dir)?;
    for entry in fs::read_dir(dir).map_err(|e| format!("Cannot inspect {}: {e}", dir.display()))? {
        collect_entry(root, entry.map_err(error_text)?, files)?;
    }
    Ok(())
}

fn collect_entry(root: &Path, entry: fs::DirEntry, files: &mut Inventory) -> Result<(), String> {
    let path = entry.path();
    let ty = entry.file_type().map_err(error_text)?;
    if ty.is_dir() {
        collect(root, &path, files)?;
    } else if ty.is_file() {
        let (name, bytes) = read_resource(root, &path)?;
        files.insert(name, bytes);
    } else {
        return Err(format!("Unsupported skill resource: {}", path.display()));
    }
    Ok(())
}

fn read_resource(root: &Path, path: &Path) -> Result<(String, Vec<u8>), String> {
    let relative = path.strip_prefix(root).map_err(error_text)?;
    let name = relative.to_str().ok_or("Skill paths must be UTF-8")?;
    let bytes = fs::read(path).map_err(error_text)?;
    Ok((name.to_owned(), bytes))
}

fn inventory(root: &Path, required: bool) -> Result<Inventory, String> {
    let mut files = Inventory::new();
    for name in NAMES {
        inspect_skill(root, name, required, &mut files)?;
    }
    Ok(files)
}

fn inspect_skill(
    root: &Path,
    name: &str,
    required: bool,
    files: &mut Inventory,
) -> Result<(), String> {
    let dir = root.join(name);
    agent_transaction::reject_links(&dir)?;
    if !dir.exists() && !required {
        return Ok(());
    }
    collect(root, &dir, files)?;
    if required {
        validate_metadata(files, name)?;
    }
    Ok(())
}

fn validate_metadata(files: &Inventory, name: &str) -> Result<(), String> {
    let key = format!("{name}/SKILL.md");
    let text = files.get(&key).ok_or_else(|| format!("Missing {key}"))?;
    let text = std::str::from_utf8(text).map_err(error_text)?;
    if !text.starts_with(&format!("---\nname: {name}\n")) || !text.contains("\ndescription:") {
        return Err(format!("Invalid skill metadata: {key}"));
    }
    Ok(())
}

fn reject_unmanaged_directories(target: &Path) -> Result<(), String> {
    for name in NAMES {
        if target.join(name).exists() {
            return Err(format!(
                "Unmanaged skill directory: {}",
                target.join(name).display()
            ));
        }
    }
    Ok(())
}

fn hashes(files: &Inventory) -> BTreeMap<String, String> {
    files
        .iter()
        .map(|(name, bytes)| (name.clone(), hex_digest(&Sha256::digest(bytes))))
        .collect()
}

fn hex_digest(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn manifest(root: &Path) -> Result<Option<Manifest>, String> {
    agent_transaction::reject_links(&root.join(MANIFEST))?;
    agent_transaction::read(&root.join(MANIFEST))?
        .map(|bytes| {
            let manifest: Manifest = serde_json::from_slice(&bytes)
                .map_err(|e| format!("Invalid ownership manifest: {e}"))?;
            if manifest.schema != 1 {
                return Err("Unsupported skill manifest schema".into());
            }
            Ok(manifest)
        })
        .transpose()
}

fn validate_owned(
    root: &Path,
    current: &Inventory,
    owner: Option<&Manifest>,
) -> Result<(), String> {
    let actual = hashes(current);
    let expected = owner.map(|owner| &owner.files).cloned().unwrap_or_default();
    if actual == expected {
        return Ok(());
    }
    let paths: BTreeSet<_> = actual
        .keys()
        .chain(expected.keys())
        .filter(|key| actual.get(*key) != expected.get(*key))
        .map(|key| root.join(key).display().to_string())
        .collect();
    Err(format!(
        "Unmanaged or locally modified skills; no files changed: {}",
        paths.into_iter().collect::<Vec<_>>().join(", ")
    ))
}

fn modified_owned(
    target: &Path,
    current: &Inventory,
    owner: Option<&Manifest>,
) -> Result<Vec<String>, String> {
    let Some(owner) = owner else {
        reject_unmanaged_directories(target)?;
        return Ok(Vec::new());
    };
    let actual = hashes(current);
    if actual.keys().ne(owner.files.keys()) {
        return Err("Missing or unmanaged skill resources; no files changed".into());
    }
    Ok(actual
        .iter()
        .filter(|(name, hash)| owner.files.get(*name) != Some(*hash))
        .map(|(name, _)| name.clone())
        .collect())
}

pub fn prepare(source: &Path, target: &Path, version: &str) -> Result<Changes, String> {
    let desired = inventory(source, true)?;
    let current = inventory(target, false)?;
    let owner = manifest(target)?;
    let modified = modified_owned(target, &current, owner.as_ref())?;
    let mut changes = build_changes(target, current.clone(), desired, version)?;
    changes.extend(backups(target, &current, modified)?);
    Ok(changes)
}

fn backups(target: &Path, current: &Inventory, modified: Vec<String>) -> Result<Changes, String> {
    let actual = hashes(current);
    let mut changes = Changes::new();
    for name in modified {
        let bytes = current.get(&name).expect("modified resource exists");
        let backup = target
            .with_file_name("makevn-skills-backup")
            .join(format!("{}-{}", name, actual[&name]));
        agent_transaction::reject_links(&backup)?;
        if let Some(existing) = agent_transaction::read(&backup)? {
            if existing != *bytes {
                return Err(format!("Skill backup conflicts: {}", backup.display()));
            }
        } else {
            changes.insert(backup, Some(bytes.clone()));
        }
    }
    Ok(changes)
}

fn build_changes(
    target: &Path,
    current: Inventory,
    desired: Inventory,
    version: &str,
) -> Result<Changes, String> {
    let mut changes = Changes::new();
    for name in current.keys() {
        changes.insert(target.join(name), None);
    }
    let owner = Manifest {
        schema: 1,
        version: version.into(),
        files: hashes(&desired),
    };
    for (name, bytes) in desired {
        changes.insert(target.join(name), Some(bytes));
    }
    changes.insert(
        target.join(MANIFEST),
        Some(serde_json::to_vec_pretty(&owner).map_err(error_text)?),
    );
    Ok(changes)
}

pub fn status(source: &Path, target: &Path, version: &str) -> String {
    match inspect(source, target, version) {
        Ok(status) => status,
        Err(error) => format!("conflict: {error}"),
    }
}

fn inspect(source: &Path, target: &Path, version: &str) -> Result<String, String> {
    let desired = inventory(source, true)?;
    let current = inventory(target, false)?;
    let owner = manifest(target)?;
    validate_owned(target, &current, owner.as_ref())?;
    let Some(owner) = owner else {
        reject_unmanaged_directories(target)?;
        return Ok("absent".into());
    };
    Ok(describe_registration(&owner, &desired, version))
}

fn describe_registration(owner: &Manifest, desired: &Inventory, version: &str) -> String {
    if owner.version != version || owner.files != hashes(desired) {
        return format!("outdated (registered {})", owner.version);
    }
    "current (six skills; client loading unverified)".into()
}

pub fn legacy_skill_warnings<'a>(
    target: &'a Path,
    legacy: &'a Path,
) -> impl Iterator<Item = String> + 'a {
    NAMES.into_iter().filter_map(move |name| {
        let old = legacy.join(name);
        let canonical = target.join(name);
        if !old.join("SKILL.md").is_file()
            || old
                .canonicalize()
                .is_ok_and(|resolved| canonical.canonicalize().is_ok_and(|path| path == resolved))
        {
            return None;
        }
        Some(format!(
            "Potential duplicate MakeVN skill at {}. Use {} as the canonical location. Compare the copies and move the legacy directory outside the skill search paths after preserving any local changes.",
            old.display(),
            canonical.display()
        ))
    })
}

pub fn source(root: &Path) -> PathBuf {
    root.join("share/makevn/skills")
}

#[cfg(test)]
#[path = "agent_skills_test.rs"]
mod tests;
