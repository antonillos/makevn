//! The derived inspection impact state, ported from `changes_scope.py`.
//!
//! Doctor reports the generated summary and writes `.makevn/impact.json`;
//! planning never reads this snapshot, so the payload stays inspectable
//! data only.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The legacy `write_generated_impact` summary: write the state and report.
pub(crate) fn generate_state(repo: &Path, base: &Path) -> Result<String, ()> {
    let destination = repo.join(".makevn/impact.json");
    if destination.is_symlink() || repo.join(".makevn").is_symlink() {
        return Err(());
    }
    let (payload, has_rules) = impact_payload(base);
    write_impact_state(&destination, &legacy_order_json(&payload))?;
    Ok(summary_text(has_rules))
}

fn impact_payload(base: &Path) -> (serde_json::Value, bool) {
    let mut payload = serde_json::json!({
        "version": 1,
        "origin": "generated",
        "scope": "Maven module suites only; external/E2E and global gates not evaluated",
        "mavenBase": base.display().to_string(),
        "strategy": "unavailable",
        "modules": [],
    });
    let Some(modules) = declared_modules(base) else {
        return (payload, false);
    };
    match automatic_resource_rules(base, &modules) {
        Ok(true) => {
            payload["strategy"] = serde_json::json!("all-reactor-suites");
            payload["modules"] = serde_json::json!(modules);
            payload["sharedResourcePath"] =
                serde_json::json!(base.join("src/test/resources").to_string_lossy());
            (payload, true)
        }
        Ok(false) => (payload, false),
        Err(()) => {
            payload["reason"] = serde_json::json!("Refusing linked shared-resource prefix");
            (payload, false)
        }
    }
}

fn write_impact_state(destination: &Path, content: &str) -> Result<(), ()> {
    let mut staged = crate::doctor_config::staged_file(destination).map_err(|_| ())?;
    crate::doctor_config::write_staged(&mut staged, content.as_bytes(), 0o600).map_err(|_| ())?;
    fs::rename(staged.path(), destination).map_err(|_| ())
}

/// The legacy dict literal order: version, origin, scope, mavenBase,
/// strategy, reason, modules, sharedResourcePath.
fn legacy_order_json(payload: &serde_json::Value) -> String {
    let text = |key: &str| payload[key].to_string();
    let mut lines = vec![
        format!("  \"version\": {}", text("version")),
        format!("  \"origin\": {}", text("origin")),
        format!("  \"scope\": {}", text("scope")),
        format!("  \"mavenBase\": {}", text("mavenBase")),
        format!("  \"strategy\": {}", text("strategy")),
    ];
    if let Some(reason) = payload["reason"].as_str() {
        lines.push(format!("  \"reason\": {reason:?}"));
    }
    lines.push(format!("  \"modules\": {}", text("modules")));
    if let Some(shared) = payload["sharedResourcePath"].as_str() {
        lines.push(format!("  \"sharedResourcePath\": {shared:?}"));
    }
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

fn summary_text(has_rules: bool) -> String {
    format!(
        "generated .makevn/impact.json; shared-root test resources use {}; Maven only, external/E2E and global gates not evaluated",
        if has_rules {
            "all declared reactor suites when no narrower scope is proven"
        } else {
            "exhaustive when root/reactor scope is ambiguous"
        },
    )
}

/// The legacy `automatic_resource_rules`: a shared root test-resources
/// prefix owning every declared module, when no root-level owner exists.
fn automatic_resource_rules(base: &Path, modules: &BTreeSet<String>) -> Result<bool, ()> {
    if !aggregator_pom(base)? || modules.is_empty() || has_root_owner(base)? {
        return Ok(false);
    }
    validate_shared_resource_path(base)?;
    Ok(true)
}

fn aggregator_pom(base: &Path) -> Result<bool, ()> {
    let root_text = fs::read_to_string(base.join("pom.xml")).map_err(|_| ())?;
    let document = read_document(&root_text).ok_or(())?;
    let packaging = element_children(document.root_element(), "packaging")
        .next()
        .and_then(|node| node.text());
    Ok(packaging == Some("pom"))
}

fn has_root_owner(base: &Path) -> Result<bool, ()> {
    for (kind, allowed) in [
        ("main", &(["config", "resources"][..])),
        ("test", &(["resources"][..])),
    ] {
        let directory = base.join("src").join(kind);
        if directory.is_dir() && has_disallowed_entry(&directory, &allowed)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn validate_shared_resource_path(base: &Path) -> Result<(), ()> {
    let prefix = base.join("src/test/resources");
    // Resolve the existing portion, since an aggregator need not have resources yet.
    let existing = prefix
        .ancestors()
        .find(|path| fs::symlink_metadata(path).is_ok())
        .ok_or(())?;
    if fs::canonicalize(existing).map_err(|_| ())? != existing {
        return Err(());
    }
    Ok(())
}

/// Whether any directory entry lies outside the allowed names.
fn has_disallowed_entry(directory: &Path, allowed: &[&str]) -> Result<bool, ()> {
    let entries = fs::read_dir(directory).map_err(|_| ())?;
    Ok(entries.filter_map(std::result::Result::ok).any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        !allowed.contains(&name.as_str())
    }))
}

/// The legacy `declared_modules`: literal unconditional modules only.
fn declared_modules(base: &Path) -> Option<BTreeSet<String>> {
    let base = fs::canonicalize(base).ok()?;
    let root_text = fs::read_to_string(base.join("pom.xml")).ok()?;
    let mut pending = vec![(base.clone(), root_text)];
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut modules: BTreeSet<String> = BTreeSet::new();
    while let Some((directory, text)) = pending.pop() {
        for name in unconditional_module_names(&text)? {
            let (owner, relative, text) =
                read_declared_module(&base, &directory, &name, &mut seen)?;
            modules.insert(relative);
            pending.push((owner, text));
        }
    }
    Some(modules)
}

fn unconditional_module_names(text: &str) -> Option<Vec<String>> {
    let document = read_document(text)?;
    let root = document.root_element();
    (!profile_modules_declared(root)).then(|| module_names(root))
}

fn read_declared_module(
    base: &Path,
    directory: &Path,
    name: &str,
    seen: &mut BTreeSet<PathBuf>,
) -> Option<(PathBuf, String, String)> {
    let owner = module_owner(base, directory, name, seen)?;
    let relative = owner
        .strip_prefix(base)
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    let text = module_pom_text(&owner.join("pom.xml"))?;
    Some((owner, relative, text))
}

fn module_owner(
    base: &Path,
    directory: &Path,
    name: &str,
    seen: &mut BTreeSet<PathBuf>,
) -> Option<PathBuf> {
    if name.is_empty() || name.contains("$") {
        return None;
    }
    let owner = fs::canonicalize(directory.join(name)).ok()?;
    (owner.starts_with(base) && seen.insert(owner.clone())).then_some(owner)
}

fn module_pom_text(pom: &Path) -> Option<String> {
    if !pom.is_file() {
        return None;
    }
    fs::read_to_string(pom).ok()
}

/// The literal module text nodes of one POM root.
fn module_names(root: roxmltree::Node) -> Vec<String> {
    element_children(root, "modules")
        .flat_map(|node| element_children(node, "module"))
        .map(|node| node.text().unwrap_or_default().trim().to_owned())
        .collect()
}

/// The legacy guard: any profile module declaration voids the scan.
fn profile_modules_declared(root: roxmltree::Node) -> bool {
    element_children(root, "profiles")
        .flat_map(|profiles| element_children(profiles, "profile"))
        .any(|profile| {
            element_children(profile, "modules").any(|node| !module_names(node).is_empty())
        })
}

fn element_children<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &'a str,
) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> + 'a {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

fn read_document(text: &str) -> Option<roxmltree::Document<'_>> {
    roxmltree::Document::parse(text).ok()
}
/// The `<rule>` text values of one name under each enforcer configuration.
pub(crate) fn collect_enforcer_rules(
    document: &roxmltree::Document<'_>,
    rule_name: &str,
    values: &mut Vec<String>,
) {
    walk_enforcer_rules(document.root_element(), rule_name, values);
}

fn walk_enforcer_rules(node: roxmltree::Node, rule_name: &str, values: &mut Vec<String>) {
    if node.tag_name().name() == rule_name {
        let version = node
            .children()
            .find(|child| child.is_element() && child.tag_name().name() == "version")
            .and_then(|version| version.text())
            .unwrap_or_default()
            .trim()
            .to_owned();
        if !version.is_empty() && !values.contains(&version) {
            values.push(version);
        }
    }
    for child in node.children() {
        if child.is_element() {
            walk_enforcer_rules(child, rule_name, values);
        }
    }
}

/// The `pom.xml` paths of literal unconditional `<module>` entries.
pub(crate) fn literal_module_poms(
    document: &roxmltree::Document<'_>,
    current: &Path,
    base: &Path,
) -> Vec<PathBuf> {
    let root = document.root_element();
    if profile_modules_declared(root) {
        return Vec::new();
    }
    element_children(root, "modules")
        .flat_map(|node| element_children(node, "module"))
        .filter_map(|node| {
            let name = node.text().unwrap_or_default().trim();
            literal_module_pom(name, current, base)
        })
        .collect()
}

fn literal_module_pom(name: &str, current: &Path, base: &Path) -> Option<PathBuf> {
    if name.is_empty() || name.contains("$") {
        return None;
    }
    let candidate = current.parent().unwrap_or(Path::new("/")).join(name);
    let canonical = fs::canonicalize(candidate.join("pom.xml")).ok()?;
    let canonical_base = fs::canonicalize(base).ok()?;
    canonical.starts_with(&canonical_base).then_some(canonical)
}

#[cfg(test)]
#[path = "doctor_impact_test.rs"]
mod tests;
