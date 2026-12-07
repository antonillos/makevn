//! Maven POM parsing for the app signals, mirroring http_server.py scope rules.
//!
//! The legacy tool resolves `dependencyManagement` scopes with parent POMs for
//! accurate results; the detection here stays conservative: unmanaged
//! dependencies default to `compile` scope, exactly what http_server.py does
//! when no managed entry exists.

use crate::doctor_detection::{
    dependency_is_actuator, dependency_is_http_server, scope_is_applicable,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Whether the Maven project rooted at `base` declares a server dependency in
/// an applicable scope, walking modules and active-by-default profiles.
pub(crate) fn has_http_server(base: &Path, actuator_only: bool) -> bool {
    let mut pending = vec![base.to_path_buf()];
    let mut visited = BTreeSet::new();
    while let Some(directory) = pending.pop() {
        let outcome = scan_pom(&directory, &mut visited, actuator_only);
        if outcome.matched {
            return true;
        }
        for module in outcome.modules {
            pending.push(directory.join(module));
        }
    }
    false
}

/// The result of reading one POM: whether it declares a server dependency and
/// the reactor children worth visiting next.
struct PomScan {
    matched: bool,
    modules: Vec<String>,
}

fn scan_pom(
    directory: &Path,
    visited: &mut BTreeSet<std::path::PathBuf>,
    actuator_only: bool,
) -> PomScan {
    let pom = directory.join("pom.xml");
    let canonical = pom.canonicalize().unwrap_or(pom.clone());
    if !visited.insert(canonical) || !pom.is_file() {
        return PomScan {
            matched: false,
            modules: Vec::new(),
        };
    }
    let Ok(text) = std::fs::read_to_string(&pom) else {
        return PomScan {
            matched: false,
            modules: Vec::new(),
        };
    };
    let sections = active_pom_sections(&text);
    PomScan {
        matched: sections
            .iter()
            .any(|section| section_declares_server(section, actuator_only)),
        modules: section_modules(&text),
    }
}

/// The `<project>` root plus profiles activated by default, as raw XML
/// fragments. A fragment-level scan keeps the regex-only dependency simple.
fn active_pom_sections(text: &str) -> Vec<PomSection> {
    let mut sections = vec![PomSection {
        dependencies: pom_dependencies(root_dependencies_scope(text)),
    }];
    sections.extend(active_profiles(text).into_iter().map(|profile| PomSection {
        dependencies: pom_dependencies(&profile),
    }));
    sections
}

struct PomSection {
    dependencies: Vec<DependencyText>,
}

/// The root scan mirrors root.findall("./dependencies/…") and must not read
/// dependencies declared inside inactive profiles.
fn root_dependencies_scope(text: &str) -> &str {
    match text.find("<profiles>") {
        Some(index) => &text[..index],
        None => text,
    }
}

fn active_profiles(text: &str) -> Vec<String> {
    let mut profiles = Vec::new();
    let mut rest = text;
    while let Some(index) = rest.find("<profile>") {
        let after = &rest[index + "<profile>".len()..];
        let Some(end) = after.find("</profile>") else {
            break;
        };
        let profile = &after[..end];
        if profile.contains("<activeByDefault>true</activeByDefault>") {
            profiles.push(profile.to_owned());
        }
        rest = &after[end + "</profile>".len()..];
    }
    profiles
}

fn section_modules(section: &str) -> Vec<String> {
    let mut modules = Vec::new();
    let mut rest = section;
    while let Some(start) = rest.find("<module>") {
        let after = &rest[start + "<module>".len()..];
        let Some(end) = after.find("</module>") else {
            break;
        };
        let name = after[..end].trim();
        if !name.contains("${") {
            modules.push(name.to_owned());
        }
        rest = &after[end + "</module>".len()..];
    }
    modules
}

fn section_declares_server(section: &PomSection, actuator_only: bool) -> bool {
    section
        .dependencies
        .iter()
        .any(|dependency| declarable(dependency, actuator_only))
}

fn declarable(dependency: &DependencyText, actuator_only: bool) -> bool {
    let Some(artifact) = dependency.artifact.as_deref() else {
        return false;
    };
    let scope = dependency.scope.as_deref().unwrap_or("");
    scope_is_applicable(scope)
        && if actuator_only {
            dependency_is_actuator(artifact)
        } else {
            dependency_is_http_server(artifact)
        }
}

struct DependencyText {
    artifact: Option<String>,
    scope: Option<String>,
}

fn pom_dependencies(text: &str) -> Vec<DependencyText> {
    dependency_blocks(text).flat_map(block_entries).collect()
}

/// Only declared `<dependencies>` blocks contribute, so profiles and plugin
/// sections elsewhere cannot inject evidence.
fn dependency_blocks(text: &str) -> impl Iterator<Item = &str> {
    text.split("<dependencies>")
        .skip(1)
        .filter_map(|rest| rest.find("</dependencies>").map(|end| &rest[..end]))
}

fn block_entries(block: &str) -> Vec<DependencyText> {
    block
        .split("<dependency>")
        .skip(1)
        .filter_map(|rest| rest.find("</dependency>").map(|end| &rest[..end]))
        .filter(|body| tagged_value(body, "artifactId").is_some())
        .map(|body| DependencyText {
            artifact: tagged_value(body, "artifactId"),
            scope: tagged_value(body, "scope"),
        })
        .collect()
}

/// Extract a `<tag>value</tag>` value from one dependency body.
fn tagged_value(body: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let index = body.find(&open)?;
    let after = &body[index + open.len()..];
    let Some(end) = after.find(&format!("</{tag}>")) else {
        return None;
    };
    Some(after[..end].trim().to_owned())
}

#[cfg(test)]
#[path = "pom_scan_test.rs"]
mod tests;
