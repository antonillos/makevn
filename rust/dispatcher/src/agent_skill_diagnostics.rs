//! Read-only comparison of project skill copies and the installed bundle.
use super::{hashes, hex_digest, inspect_skill, manifest, Inventory, Manifest, NAMES};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

const PROJECT_ROOTS: [&str; 5] = [
    ".agents/skills",
    ".codex/skills",
    ".opencode/skills",
    ".opencode/skill",
    ".claude/skills",
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillCopy {
    name: &'static str,
    path: String,
    provenance: Provenance,
    fingerprint: Option<String>,
    distributed_fingerprint: Option<String>,
    global_fingerprint: Option<String>,
    warning: Option<&'static str>,
}

impl SkillCopy {
    pub(crate) fn warning_line(&self) -> Option<String> {
        Some(format!("{}: {}", self.path, self.warning?))
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Provenance {
    Managed,
    Modified,
    Unmanaged,
    Unreadable,
}

pub(crate) fn fingerprint(files: &Inventory) -> String {
    let mut digest = Sha256::new();
    for (name, bytes) in files {
        digest.update((name.len() as u64).to_be_bytes());
        digest.update(name.as_bytes());
        digest.update((bytes.len() as u64).to_be_bytes());
        digest.update(bytes);
    }
    hex_digest(&digest.finalize())
}

fn by_skill(files: Inventory) -> BTreeMap<String, Inventory> {
    let mut skills = BTreeMap::<_, Inventory>::new();
    for (path, bytes) in files {
        if let Some((name, _)) = path.split_once('/') {
            skills
                .entry(name.to_owned())
                .or_default()
                .insert(path, bytes);
        }
    }
    skills
}

pub(crate) fn inspect(
    repo: &Path,
    source: Option<Inventory>,
    global: Option<&Path>,
) -> Vec<SkillCopy> {
    let mut copies: Vec<_> = PROJECT_ROOTS
        .into_iter()
        .flat_map(|location| {
            let root = repo.join(location);
            let owner = if location == PROJECT_ROOTS[0] {
                manifest(&root)
            } else {
                Ok(None)
            };
            NAMES
                .into_iter()
                .filter_map(move |name| inspect_copy(&root, name, &owner))
        })
        .collect();
    if copies.is_empty() {
        return copies;
    }
    let distributed = source.map(by_skill).unwrap_or_default();
    let global = global_fingerprints(global, &copies);
    for copy in &mut copies {
        copy.distributed_fingerprint = distributed.get(copy.name).map(fingerprint);
        copy.global_fingerprint = global.get(copy.name).cloned();
        copy.warning = warning(copy);
    }
    copies
}

fn global_fingerprints(
    global: Option<&Path>,
    copies: &[SkillCopy],
) -> BTreeMap<&'static str, String> {
    let Some(root) = global else {
        return BTreeMap::new();
    };
    NAMES
        .into_iter()
        .filter(|name| copies.iter().any(|copy| copy.name == *name))
        .filter_map(|name| Some((name, inspect_copy(root, name, &Ok(None))?.fingerprint?)))
        .collect()
}

fn inspect_copy(
    root: &Path,
    name: &'static str,
    owner: &Result<Option<Manifest>, String>,
) -> Option<SkillCopy> {
    let path = root.join(name);
    if path
        .join("SKILL.md")
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return None;
    }
    let mut files = Inventory::new();
    let (provenance, fingerprint) = match inspect_skill(root, name, false, &mut files) {
        Ok(()) if files.contains_key(&format!("{name}/SKILL.md")) => {
            (provenance(name, owner, &files), Some(fingerprint(&files)))
        }
        _ => (Provenance::Unreadable, None),
    };
    Some(SkillCopy {
        name,
        path: path.display().to_string(),
        provenance,
        fingerprint,
        distributed_fingerprint: None,
        global_fingerprint: None,
        warning: None,
    })
}

fn provenance(
    name: &str,
    owner: &Result<Option<Manifest>, String>,
    files: &Inventory,
) -> Provenance {
    match owner {
        Ok(Some(manifest)) => {
            let prefix = format!("{name}/");
            let actual = hashes(files);
            let expected = manifest
                .files
                .iter()
                .filter(|(path, _)| path.starts_with(&prefix));
            if actual.iter().eq(expected) {
                Provenance::Managed
            } else {
                Provenance::Modified
            }
        }
        Err(_) => Provenance::Unreadable,
        Ok(None) => Provenance::Unmanaged,
    }
}

fn warning(copy: &SkillCopy) -> Option<&'static str> {
    if copy.provenance == Provenance::Unreadable {
        return Some("Project MakeVN skill could not be verified and may shadow another copy. Inspect its path, metadata and ownership before changing it.");
    }
    let reference = copy
        .distributed_fingerprint
        .as_ref()
        .or(copy.global_fingerprint.as_ref())?;
    if copy.fingerprint.as_ref() == Some(reference) {
        return None;
    }
    Some(match copy.provenance {
        Provenance::Managed if copy.distributed_fingerprint.is_some() => "Project MakeVN skill differs from the distributed bundle and may shadow another copy. Run makevn agent upgrade --scope project explicitly, then reload the client.",
        Provenance::Managed => "Project MakeVN skill differs from the global copy and may shadow it. Check the installed MakeVN bundle before updating the project.",
        _ => "Modified or unmanaged project MakeVN skill may shadow another copy. Compare it with the distributed or global copy and preserve customizations before moving or replacing it.",
    })
}
