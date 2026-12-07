//! Maven POM parsing for application HTTP dependency detection.

use crate::doctor_detection::{
    dependency_is_actuator, dependency_is_http_server, scope_is_applicable,
};
use roxmltree::{Document, Node};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub(crate) fn has_http_server(base: &Path, actuator_only: bool) -> bool {
    let mut pending = vec![base.join("pom.xml")];
    let mut visited = BTreeSet::new();
    while let Some(pom) = pending.pop() {
        let canonical = pom.canonicalize().unwrap_or(pom);
        if visited.insert(canonical.clone()) && scan_pom(&canonical, actuator_only, &mut pending) {
            return true;
        }
    }
    false
}

fn scan_pom(pom: &Path, actuator_only: bool, pending: &mut Vec<PathBuf>) -> bool {
    let Ok(text) = std::fs::read_to_string(pom) else {
        return false;
    };
    let Ok(doc) = Document::parse(&text) else {
        return false;
    };
    let project = doc.root_element();
    let scopes = managed_scopes(project);
    let sections = std::iter::once(project)
        .chain(entries(project, "profiles", "profile").filter(active_by_default));
    for section in sections {
        let modules = entries(section, "modules", "module")
            .filter_map(|module| module_path(pom, module.text()?.trim()));
        pending.extend(modules);
        if entries(section, "dependencies", "dependency")
            .any(|dependency| is_http_dependency(dependency, &scopes, actuator_only))
        {
            return true;
        }
    }
    false
}

fn entries<'a, 'input>(
    parent: Node<'a, 'input>,
    container: &'static str,
    entry: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    parent
        .children()
        .filter(move |node| node.tag_name().name() == container)
        .flat_map(|node| node.children())
        .filter(move |node| node.tag_name().name() == entry)
}

fn active_by_default(profile: &Node<'_, '_>) -> bool {
    profile
        .children()
        .find(|node| node.tag_name().name() == "activation")
        .is_some_and(|node| child_text(node, "activeByDefault").eq_ignore_ascii_case("true"))
}

fn module_path(pom: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains("${") {
        return None;
    }
    let path = pom.parent()?.join(name);
    if path.ends_with("pom.xml") {
        Some(path)
    } else {
        Some(path.join("pom.xml"))
    }
}

fn child_text<'a>(parent: Node<'a, '_>, tag: &str) -> &'a str {
    parent
        .children()
        .find(|node| node.tag_name().name() == tag)
        .and_then(|node| node.text())
        .unwrap_or_default()
        .trim()
}

fn coordinates<'a>(dependency: Node<'a, '_>) -> (&'a str, &'a str) {
    (
        child_text(dependency, "groupId"),
        child_text(dependency, "artifactId"),
    )
}

fn managed_scopes<'a>(project: Node<'a, '_>) -> HashMap<(&'a str, &'a str), &'a str> {
    entries(project, "dependencyManagement", "dependencies")
        .flat_map(|dependencies| dependencies.children())
        .filter(|node| node.tag_name().name() == "dependency")
        .filter_map(|node| {
            let scope = child_text(node, "scope");
            (!scope.is_empty()).then(|| (coordinates(node), scope))
        })
        .collect()
}

fn is_http_dependency(
    dependency: Node<'_, '_>,
    scopes: &HashMap<(&str, &str), &str>,
    actuator_only: bool,
) -> bool {
    let coordinates = coordinates(dependency);
    let scope = match child_text(dependency, "scope") {
        "" => scopes.get(&coordinates).copied().unwrap_or("compile"),
        explicit => explicit,
    };
    let artifact = coordinates.1;
    scope_is_applicable(scope)
        && if actuator_only {
            dependency_is_actuator(artifact)
        } else {
            dependency_is_http_server(artifact)
        }
}

#[cfg(test)]
#[path = "pom_scan_test.rs"]
mod tests;
