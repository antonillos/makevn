//! Native JDK resolution engine: legacy parity for the doctor Java keys.
//!
//! Mirrors `libexec/makevn/jdk/manager.sh`, `jdk/enforcer.py`,
//! `jdk/parent_properties.py`, and the snapshot code in
//! `libexec/makevn/common/doctor_snapshot.sh` plus
//! `libexec/makevn/common/java_maven.sh`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------------------
// JDK inventory and version parsing.
// ---------------------------------------------------------------------------

pub(crate) struct Jdk {
    pub(crate) home: PathBuf,
    pub(crate) major: u32,
    pub(crate) version_line: String,
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    let end = text[start..].find(close)? + start;
    Some(&text[start..end])
}

fn major_from_version_line(version_line: &str) -> Option<String> {
    if let Some(legacy) = between(version_line, "version \"1.", "\"") {
        let major = legacy.split('.').next().unwrap_or_default();
        if is_digits(major) {
            return Some(major.to_owned());
        }
    }
    let modern = between(version_line, "version \"", "\"")?;
    let major = modern
        .split(['.', '-', '+', '_'])
        .next()
        .unwrap_or_default();
    is_digits(major).then(|| major.to_owned())
}

fn is_digits(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_digit())
}

/// Numeric GA versions only, matching the legacy regex
/// `^[0-9]+([._][0-9]+)*(\+[0-9]+(-LTS)?)?$`: EA, internal and project
/// builds such as `25-loom` are not interchangeable with a GA JDK.
fn is_stable_version(version: &str) -> bool {
    let (body, build) = match version.split_once('+') {
        Some((body, build)) => (body, Some(build)),
        None => (version, None),
    };
    if body.is_empty() || !body.split(['.', '_']).all(is_digits) {
        return false;
    }
    match build.map(|build| build.strip_suffix("-LTS").unwrap_or(build)) {
        Some(build) => is_digits(build),
        None => true,
    }
}

fn version_in_line(line: &str) -> Option<&str> {
    between(line, "version \"", "\"")
}

fn is_stable_version_line(line: &str) -> bool {
    version_in_line(line).is_some_and(is_stable_version)
}

fn home_to_normalize(home: &Path) -> PathBuf {
    let mac = home.join("Contents/Home");
    if mac.is_dir() {
        mac
    } else {
        home.to_path_buf()
    }
}

#[cfg(test)]
#[path = "jdk_engine_test.rs"]
mod tests;

fn java_cmd_for_home(home: &Path) -> Option<PathBuf> {
    let home = home_to_normalize(home);
    ["java", "java.exe"]
        .into_iter()
        .map(|name| home.join("bin").join(name))
        .find(|cmd| cmd.is_file())
}

pub(crate) fn has_java(home: &Path) -> bool {
    java_cmd_for_home(home).is_some()
}

/// The first `java -version` arriving on stderr, like legacy sed -n 1p.
pub(crate) fn java_version_line(home: &Path) -> Option<String> {
    let cmd = java_cmd_for_home(home)?;
    let output = Command::new(&cmd).arg("-version").output().ok()?;
    let stderr = String::from_utf8(output.stderr).unwrap_or_default();
    let stdout = String::from_utf8(output.stdout).unwrap_or_default();
    stderr
        .lines()
        .chain(stdout.lines())
        .find(|line| !line.trim().is_empty())
        .map(str::to_owned)
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn candidate_bases() -> Vec<PathBuf> {
    if let Some(overrides) = std::env::var_os("MAKEVN_JDK_CANDIDATE_BASES") {
        let bases = overrides
            .to_string_lossy()
            .split(':')
            .filter(|entry| !entry.is_empty())
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        if !bases.is_empty() {
            return bases;
        }
    }
    let home = home_dir();
    let asdf_data = std::env::var_os("ASDF_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".asdf"));
    let mut bases = vec![
        home.join(".sdkman/candidates/java"),
        asdf_data.join("installs/java"),
        asdf_data.join("installs/ivm-java"),
        home.join(".jenv/versions"),
        PathBuf::from("/Library/Java/JavaVirtualMachines"),
        home.join("Library/Java/JavaVirtualMachines"),
        PathBuf::from("/usr/lib/jvm"),
    ];
    for prefix in ["/mnt/c", "/c"] {
        for vendor in [
            "Program Files/Java",
            "Program Files/Eclipse Adoptium",
            "Program Files/Microsoft",
            "Program Files/Amazon Corretto",
            "Program Files/Azul",
        ] {
            bases.push(PathBuf::from(prefix).join(vendor));
        }
    }
    bases
}

fn java_home_utility_homes() -> Vec<PathBuf> {
    // /usr/libexec/java_home -V lists installed JVM homes, on stderr.
    let Ok(output) = Command::new("/usr/libexec/java_home").arg("-V").output() else {
        return Vec::new();
    };
    let text = [String::from_utf8_lossy(&output.stderr).into_owned()]
        .into_iter()
        .chain([String::from_utf8_lossy(&output.stdout).into_owned()])
        .collect::<Vec<_>>()
        .join("\n");
    text.lines()
        .filter_map(|line| {
            let start = line.find('/')?;
            let path = line[start..].trim();
            path.contains(".jdk/Contents/Home")
                .then(|| PathBuf::from(path.to_owned()))
        })
        .collect()
}

fn brew_output(args: &[&str]) -> Option<String> {
    let output = probe_command("brew", args)?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn brew_homes() -> Vec<PathBuf> {
    brew_installed_homes().unwrap_or_default()
}

fn brew_installed_homes() -> Option<Vec<PathBuf>> {
    let list = brew_output(&["list", "--formula"])?;
    let root = brew_output(&["--prefix"])?;
    Some(brew_formula_homes(&list, &root))
}

fn brew_formula_homes(list: &str, root: &str) -> Vec<PathBuf> {
    list.lines()
        .filter(|formula| {
            let base = formula.split('@').next().unwrap_or_default();
            is_digits(
                formula
                    .strip_prefix(&format!("{base}@"))
                    .unwrap_or_default(),
            ) && matches!(base, "openjdk" | "temurin" | "zulu" | "liberica")
        })
        .map(|formula| {
            PathBuf::from(root)
                .join("opt")
                .join(formula)
                .join("libexec/openjdk.jdk/Contents/Home")
        })
        .collect()
}

/// One command probe; spawning failures answer None.
fn probe_command(program: &str, arguments: &[&str]) -> Option<std::process::Output> {
    Command::new(program).args(arguments).output().ok()
}

fn common_dir_homes() -> Vec<PathBuf> {
    let mut homes = Vec::new();
    for base in candidate_bases() {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry.path();
            homes.push(candidate.clone());
            // The legacy second glob "${base}"/*/Contents/Home produces the
            // normalized macOS layout directly; dedup covers both shapes.
            let nested = candidate.join("Contents/Home");
            if nested.is_dir() {
                homes.push(nested);
            }
        }
    }
    homes
}

/// Deduplicated candidate homes in legacy order: JAVA_HOME, java_home
/// utility, installed Homebrew formulas, then the common directories.
fn inventory_homes() -> Vec<PathBuf> {
    let homes: Vec<PathBuf> = {
        let mut homes = Vec::new();
        if let Some(java_home) = std::env::var_os("JAVA_HOME").map(PathBuf::from) {
            homes.push(java_home);
        }
        homes.extend(java_home_utility_homes());
        homes.extend(brew_homes());
        homes.extend(common_dir_homes());
        homes
    };
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut normalized: Vec<PathBuf> = Vec::new();
    for home in homes {
        if !has_java(&home) || seen.contains(&home) {
            continue;
        }
        seen.push(home.clone());
        let target = home_to_normalize(&home);
        if !normalized.contains(&target) {
            normalized.push(target);
        }
    }
    normalized
}

/// A home qualifies when its Java major meets the requirement, its version
/// line is a stable GA build, and it satisfies the Enforcer ranges.
fn probe_home(
    home: &Path,
    required_major: Option<u32>,
    ranges: &[(String, RuleValue)],
) -> Option<Jdk> {
    let version_line = java_version_line(home)?;
    if !is_stable_version_line(&version_line) {
        return None;
    }
    let major = major_gate(&major_from_version_line(&version_line)?, required_major)?;
    let version = version_in_line(&version_line)?.to_owned();
    if !enforcer_satisfied(
        &version,
        &ranges.iter().map(|(_, rule)| rule).collect::<Vec<_>>(),
    ) {
        return None;
    }
    Some(Jdk {
        home: home_to_normalize(home),
        major,
        version_line,
    })
}

/// The major meets the declared requirement, or the gate rejects the home.
fn major_gate(major_text: &str, required_major: Option<u32>) -> Option<u32> {
    let major = major_text.parse::<u32>().ok()?;
    match required_major {
        Some(required) if major < required => None,
        _ => Some(major),
    }
}

fn enforcer_satisfied(version: &str, ranges: &[&RuleValue]) -> bool {
    ranges.iter().all(|rule| rule.accepts(version))
}

/// Compatible homes for one required major, in inventory order.
pub(crate) fn compatible_homes(
    required_major: Option<u32>,
    ranges: &[(String, RuleValue)],
) -> Vec<Jdk> {
    inventory_homes()
        .iter()
        .filter_map(|home| probe_home(home, required_major, ranges))
        .collect()
}

/// The legacy recommended home: the lowest compatible major.
pub(crate) fn recommended_home(
    required_major: Option<u32>,
    ranges: &[(String, RuleValue)],
) -> Option<Jdk> {
    compatible_homes(required_major, ranges)
        .into_iter()
        .min_by_key(|jdk| jdk.major)
}

// ---------------------------------------------------------------------------
// Enforcer range matching (port of jdk/enforcer.py accepts/number/intervals).
// ---------------------------------------------------------------------------

/// One parsed requireJavaVersion value; the string stays verbatim for
/// recommendation texts while the parsed intervals drive matching.
pub(crate) struct RuleValue {
    text: String,
}

impl RuleValue {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let rule = Self {
            text: text.to_owned(),
        };
        rule.intervals()?;
        Ok(rule)
    }

    /// The verbatim range expression as legacy prints it.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Maven uses the same Enforcer interval semantics without the JVM
    /// `+build` handling of runtime versions.
    pub(crate) fn accepts_maven(&self, version: &str) -> bool {
        self.accepts(version)
    }

    fn accepts(&self, version: &str) -> bool {
        let actual = match runtime_version(version) {
            Some(actual) => actual,
            None => return false,
        };
        let Ok(intervals) = self.intervals() else {
            return false;
        };
        intervals
            .into_iter()
            .any(|(low, low_closed, high, high_closed)| {
                let lower = match low.as_deref() {
                    None => 1,
                    Some(low) => compare(actual.as_slice(), low),
                };
                let upper = match high.as_deref() {
                    None => -1,
                    Some(high) => compare(actual.as_slice(), high),
                };
                (lower > 0 || (lower == 0 && low_closed))
                    && (upper < 0 || (upper == 0 && high_closed))
            })
    }

    /// Legacy `intervals`: one point range or a comma union of bounds.
    fn intervals(&self) -> Result<Vec<(Option<Vec<u32>>, bool, Option<Vec<u32>>, bool)>, String> {
        let value = &self.text;
        if !value.starts_with(['[', '(']) {
            return Ok(vec![(
                Some(enforcer_version_number(value)?),
                true,
                None,
                false,
            )]);
        }
        let mut result = Vec::new();
        let mut remaining = value.as_str();
        loop {
            let Some((low_closed, body, high_closed, rest)) = split_bound(remaining) else {
                return Err(format!("unsupported Enforcer range: {value}"));
            };
            result.push(bound_interval(body, low_closed, high_closed, value)?);
            remaining = union_tail(rest, value)?;
            if remaining.is_empty() {
                break;
            }
        }
        Ok(result)
    }
}

/// One parsed bound group as an interval tuple.
fn bound_interval(
    body: &str,
    low_closed: bool,
    high_closed: bool,
    value: &str,
) -> Result<(Option<Vec<u32>>, bool, Option<Vec<u32>>, bool), String> {
    if !body.contains(',') {
        return exact_interval(body, low_closed, high_closed, value);
    }
    let (low, high) = body
        .split_once(',')
        .ok_or_else(|| format!("unsupported Enforcer range: {value}"))?;
    let low = low.trim();
    let high = high.trim();
    Ok((
        bound_number(low)?,
        low_closed,
        bound_number(high)?,
        high_closed,
    ))
}

/// `[x]` requires both bounds closed and defaults to the exact version.
fn exact_interval(
    body: &str,
    low_closed: bool,
    high_closed: bool,
    value: &str,
) -> Result<(Option<Vec<u32>>, bool, Option<Vec<u32>>, bool), String> {
    if !low_closed || !high_closed {
        return Err(format!("invalid exact Enforcer range: {value}"));
    }
    let bound = enforcer_version_number(body.trim())?;
    Ok((Some(bound.clone()), true, Some(bound), true))
}

/// An empty side loses its bound; a populated side parses fail-closed.
fn bound_number(side: &str) -> Result<Option<Vec<u32>>, String> {
    if side.is_empty() {
        return Ok(None);
    }
    Ok(Some(enforcer_version_number(side)?))
}

/// The remainder after one bound group: empty, or a comma union tail.
fn union_tail<'a>(rest: &'a str, value: &str) -> Result<&'a str, String> {
    let remaining = rest.trim_start();
    if remaining.is_empty() {
        return Ok(remaining);
    }
    let Some(after) = remaining.strip_prefix(',') else {
        return Err(format!("invalid Enforcer range union: {value}"));
    };
    let after = after.trim_start();
    if after.is_empty() {
        return Err(format!("incomplete Enforcer range union: {value}"));
    }
    Ok(after)
}

fn split_bound(value: &str) -> Option<(bool, &str, bool, &str)> {
    let open = value.chars().next()?;
    if open != '[' && open != '(' {
        return None;
    }
    // The legacy regex `(\[|\()([^\[\]()]*) (\]|\))` pairs the body with
    // whichever closing bracket follows: "(17,21]" is a valid low-open,
    // high-closed range.
    let body_end = value[1..]
        .char_indices()
        .find(|(_, ch)| "[()]".contains(*ch))
        .map(|(index, _)| index + 1)?;
    let body = &value[1..body_end];
    let close_char = value[body_end..].chars().next()?;
    Some((
        open == '[',
        body,
        close_char == ']',
        &value[body_end + close_char.len_utf8()..],
    ))
}

fn compare(left: &[u32], right: &[u32]) -> i32 {
    let size = left.len().max(right.len());
    for index in 0..size {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        if a != b {
            return if a > b { 1 } else { -1 };
        }
    }
    0
}

/// Legacy `number`: numeric tuple; Enforcer maps Java "8" to (1, 8).
fn enforcer_version_number(value: &str) -> Result<Vec<u32>, String> {
    let ok = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '_' || c == '-')
        && value.split(['.', '_', '-']).all(|group| is_digits(group));
    if !ok {
        return Err(format!("unsupported Enforcer version: {value}"));
    }
    let mut parts: Vec<u32> = value
        .split(['.', '_', '-'])
        .filter_map(|group| group.parse::<u32>().ok())
        .collect();
    if parts.first() == Some(&8) {
        parts.insert(0, 1);
    }
    Ok(parts)
}

/// The runtime version with its build segment appended when present.
/// Legacy `accepts`: `actual` grows by the build number, defaulting 0.
fn runtime_version(version: &str) -> Option<Vec<u32>> {
    let (base, build) = match version.split_once('+') {
        Some((base, build)) => (base, Some(build.strip_suffix("-LTS").unwrap_or(build))),
        None => (version, None),
    };
    let mut actual = enforcer_version_number(base).ok()?;
    append_build(&mut actual, build)?;
    Some(actual)
}

/// The `+build` extension pads to three components and appends the build.
fn append_build(actual: &mut Vec<u32>, build: Option<&str>) -> Option<()> {
    let Some(build) = build else {
        return Some(());
    };
    if !is_digits(build) {
        return None;
    }
    while actual.len() < 3 {
        actual.push(0);
    }
    actual.push(build.parse::<u32>().ok()?);
    Some(())
}

// ---------------------------------------------------------------------------
// Rule extraction from POM files: an owned XML tree keeps every merge and
// property expansion allocation-local, with no lifetime gymnastics.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct X {
    name: String,
    text: String,
    children: Vec<X>,
}

impl X {
    fn text_of(&self, name: &str) -> Option<&str> {
        self.children
            .iter()
            .find(|child| child.name == name)
            .map(|child| child.text.as_str())
    }

    fn children_named(&self, name: &str) -> Vec<&X> {
        self.children
            .iter()
            .filter(|child| child.name == name)
            .collect()
    }

    fn child(&self, path: &[&str]) -> Option<&X> {
        let mut current = self;
        for name in path {
            current = current.children.iter().find(|child| child.name == *name)?;
        }
        Some(current)
    }

    fn from_document(document: &roxmltree::Document<'_>) -> X {
        build_tree(document.root_element())
    }

    fn properties(&self) -> HashMap<String, String> {
        let mut properties = HashMap::new();
        if let Some(properties_node) = self.child(&["properties"]) {
            for child in &properties_node.children {
                properties.insert(child.name.clone(), child.text.clone());
            }
        }
        properties
    }
}

fn build_tree(node: roxmltree::Node<'_, '_>) -> X {
    X {
        name: node.tag_name().name().to_owned(),
        text: node.text().unwrap_or_default().trim().to_owned(),
        children: node
            .children()
            .filter(|child| child.is_element())
            .map(build_tree)
            .collect(),
    }
}

/// One POM model: the parsed root of the ancestor chain.
struct PomModel {
    root: X,
}

/// Legacy `models()`: ancestor-first chain through relativePath parents.
/// Published parents resolve from the local `~/.m2` repository only;
/// unresolvable parents fail closed without invoking Maven.
fn pom_models(pom: &Path) -> Result<Vec<PomModel>, String> {
    let mut chain: Vec<(PathBuf, PomModel)> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut current = pom.to_path_buf();
    loop {
        current = canonicalized(&current)?;
        if seen.iter().any(|visited| visited == &current) {
            return Err(String::from("cyclic local parent POM"));
        }
        seen.push(current.clone());
        let root = read_pom(&current)?;
        let reference = parent_reference(&root);
        let next = reference.map(|reference| next_parent_path(&root, &current, &reference));
        chain.push((current.clone(), PomModel { root }));
        current = match next {
            Some(result) => result?,
            None => break,
        };
    }
    Ok(chain.into_iter().map(|(_, model)| model).rev().collect())
}

fn canonicalized(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path)
        .map_err(|error| format!("cannot resolve {}: {error}", path.display()))
}

fn read_pom(path: &Path) -> Result<X, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let document = roxmltree::Document::parse(&text)
        .map_err(|error| format!("invalid POM XML {}: {error}", path.display()))?;
    Ok(X::from_document(&document))
}

/// The next parent POM path, honoring the declared `relativePath`.
fn next_parent_path(
    root: &X,
    current: &Path,
    reference: &(String, String, String),
) -> Result<PathBuf, String> {
    let relative = root
        .child(&["parent"])
        .and_then(|node| node.text_of("relativePath"))
        .unwrap_or("../pom.xml")
        .to_owned();
    resolve_parent_path(current, reference, &relative)
}

fn parent_reference(root: &X) -> Option<(String, String, String)> {
    let parent = root.child(&["parent"])?;
    let group = parent
        .text_of("groupId")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let artifact = parent
        .text_of("artifactId")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let version = parent
        .text_of("version")
        .unwrap_or_default()
        .trim()
        .to_owned();
    (!group.is_empty() && !artifact.is_empty() && !version.is_empty())
        .then_some((group, artifact, version))
}

/// Legacy artifact_path: literal coordinates under the local repository.
fn artifact_path(group: &str, artifact: &str, version: &str) -> Option<PathBuf> {
    let literal = |value: &str| {
        !value.is_empty()
            && !value.contains("..")
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
    };
    if !literal(group) || !literal(artifact) || !literal(version) {
        return None;
    }
    let mut path = home_dir().join(".m2/repository");
    for segment in group.split('.') {
        path = path.join(segment);
    }
    Some(
        path.join(artifact)
            .join(version)
            .join(format!("{artifact}-{version}.pom")),
    )
}

fn resolve_parent_path(
    pom: &Path,
    reference: &(String, String, String),
    relative: &str,
) -> Result<PathBuf, String> {
    if !relative.is_empty() {
        let mut local = pom.parent().unwrap_or(Path::new("/")).join(relative);
        if local.is_dir() {
            local.push("pom.xml");
        }
        if local.is_file() {
            return Ok(local);
        }
    }
    artifact_path(&reference.0, &reference.1, &reference.2).ok_or_else(|| {
        format!(
            "Cannot resolve parent POM with missing or nonliteral coordinates: {}:{}",
            reference.0, reference.1
        )
    })
}

/// Legacy `expand`: 20 rounds of `${name}` substitution, unresolved names
/// fail closed.
fn expand_property(value: &str, properties: &HashMap<String, String>) -> Result<String, String> {
    let mut current = value.to_owned();
    for _ in 0..20 {
        let next = substitute_once(&current, properties);
        let unchanged = next == current;
        current = next;
        if unchanged {
            break;
        }
    }
    if current.contains("${") {
        return Err(format!("unresolved Enforcer property: {value}"));
    }
    Ok(current.trim().to_owned())
}

/// One substitution round: resolved names replace their references.
fn substitute_once(current: &str, properties: &HashMap<String, String>) -> String {
    let mut updated = String::with_capacity(current.len());
    let mut changed = false;
    let mut rest = current;
    loop {
        let Some(start) = rest.find("${") else {
            updated.push_str(rest);
            break;
        };
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            updated.push_str(rest);
            break;
        };
        updated.push_str(&rest[..start]);
        let name = &after[..end];
        match properties.get(name) {
            Some(value) => {
                updated.push_str(value);
                changed = true;
            }
            None => updated.push_str(&rest[start..start + 2 + end + 1]),
        }
        rest = &after[end + 1..];
    }
    if !changed {
        return current.to_owned();
    }
    updated
}

/// Legacy `merge_execution_configuration`: the execution configuration
/// dominates the shared plugin configuration.
fn merge_configuration(shared: Option<&X>, specific: Option<&X>) -> Option<X> {
    let Some(specific) = specific else {
        return shared.cloned();
    };
    let Some(shared) = shared else {
        return Some(specific.clone());
    };
    let overridden = specific.text == "override"
        || specific
            .text_of("combine")
            .is_some_and(|value| value.contains("override"));
    if overridden {
        return Some(specific.clone());
    }
    let mut merged = specific.clone();
    for child in &shared.children {
        let existing = merged
            .children
            .iter()
            .position(|candidate| candidate.name == child.name);
        match existing {
            Some(index) => {
                let current = merged.children[index].clone();
                merged.children[index] =
                    merge_configuration(Some(child), Some(&current)).unwrap_or(current);
            }
            None => merged.children.push(child.clone()),
        }
    }
    Some(merged)
}

/// Legacy `merge_enforcer_execution` for one execution id.
fn merge_execution(shared: Option<&X>, declared: &X) -> X {
    let mut merged =
        merge_configuration(shared, Some(declared)).unwrap_or_else(|| declared.clone());
    let mut goals: Vec<String> = Vec::new();
    for execution in [shared, Some(declared)].into_iter().flatten() {
        if let Some(configuration) = execution.child(&["goals"]) {
            for goal in configuration.children_named("goal") {
                if !goals.iter().any(|existing| existing == &goal.text) {
                    goals.push(goal.text.clone());
                }
            }
        }
    }
    if !goals.is_empty() {
        let goals_node = X {
            name: String::from("goals"),
            text: String::new(),
            children: goals
                .into_iter()
                .map(|goal| X {
                    name: String::from("goal"),
                    text: goal,
                    children: Vec::new(),
                })
                .collect(),
        };
        if let Some(existing) = merged
            .children
            .iter_mut()
            .find(|child| child.name == "goals")
        {
            *existing = goals_node;
        } else {
            merged.children.push(goals_node);
        }
    }
    merged
}

/// Legacy `effective_enforcer_configuration` on the model chain.
fn effective_enforcer_configuration(models: &[PomModel]) -> (Option<X>, Vec<X>) {
    let mut shared: Option<X> = None;
    let mut executions: Vec<(String, X)> = Vec::new();
    let mut inherited = true;
    for model in models {
        if !inherited {
            shared = None;
            executions.clear();
        }
        executions.retain(|(_, execution)| execution.text_of("inherited") != Some("false"));
        let plugin = enforcer_plugin(&model.root);
        let Some(plugin) = plugin else {
            continue;
        };
        inherited = plugin.text_of("inherited") != Some("false");
        let configuration = plugin.child(&["configuration"]);
        shared = merge_configuration(shared.as_ref(), configuration);
        for execution in plugin
            .child(&["executions"])
            .map(|executions| executions.children_named("execution"))
            .unwrap_or_default()
        {
            let id = execution
                .text_of("id")
                .unwrap_or("default")
                .trim()
                .to_owned();
            let previous = executions
                .iter()
                .find(|(existing, _)| existing == &id)
                .map(|(_, node)| node);
            let merged = merge_execution(previous, execution);
            if let Some(slot) = executions.iter_mut().find(|(existing, _)| existing == &id) {
                slot.1 = merged;
            } else {
                executions.push((id, merged));
            }
        }
    }
    (
        shared,
        executions.into_iter().map(|(_, node)| node).collect(),
    )
}

fn enforcer_plugin(root: &X) -> Option<&X> {
    root.child(&["build"])?
        .child(&["plugins"])?
        .children_named("plugin")
        .into_iter()
        .find(|plugin| {
            plugin.text_of("artifactId") == Some("maven-enforcer-plugin")
                && plugin
                    .text_of("groupId")
                    .map(|group| group == "org.apache.maven.plugins")
                    .unwrap_or(true)
        })
}

/// Legacy `rules`: requireJavaVersion values from live executions.
fn enforcer_rules(models: &[PomModel]) -> Result<Vec<RuleValue>, String> {
    let properties = merged_properties(models);
    let (shared, executions) = effective_enforcer_configuration(models);
    let mut values: Vec<String> = Vec::new();
    for execution in &executions {
        let Some(configuration) = enforce_configuration(&shared, execution.type_and_goals()) else {
            continue;
        };
        values.extend(execution_rules(&configuration, &properties)?);
    }
    values.dedup();
    values
        .into_iter()
        .map(|value| RuleValue::parse(&value))
        .collect()
}

fn merged_properties(models: &[PomModel]) -> HashMap<String, String> {
    let mut properties = HashMap::new();
    for model in models {
        properties.extend(model.root.properties());
    }
    properties
}

/// One merged live execution: the phase, goal names, and configuration.
struct Execution<'a> {
    node: &'a X,
    goals: Vec<&'a str>,
}

impl X {
    /// The execution view used by the legacy rule pass.
    fn type_and_goals(&self) -> Execution<'_> {
        let goals = self
            .child(&["goals"])
            .map(|goals| goals.children_named("goal"))
            .unwrap_or_default()
            .iter()
            .map(|node| node.text.as_str())
            .collect();
        Execution { node: self, goals }
    }
}

/// The merged configuration when the execution is live: not phase=none,
/// the enforce goal present, a configuration available, and not skipped.
fn enforce_configuration<'a>(shared: &'a Option<X>, execution: Execution<'a>) -> Option<X> {
    if execution.node.text_of("phase") == Some("none") {
        return None;
    }
    if !execution.goals.iter().any(|goal| goal == &"enforce") {
        return None;
    }
    let configuration =
        merge_configuration(shared.as_ref(), execution.node.child(&["configuration"]))?;
    if skipped(&configuration) {
        return None;
    }
    Some(configuration)
}

/// A resolvable explicit skip is honored; an unresolvable one is not.
fn skipped(configuration: &X) -> bool {
    let raw = configuration.text_of("skip").unwrap_or("false");
    raw.eq_ignore_ascii_case("true")
}

/// The requireJavaVersion values of one merged execution configuration.
fn execution_rules(
    configuration: &X,
    properties: &HashMap<String, String>,
) -> Result<Vec<String>, String> {
    let Some(rules) = configuration.child(&["rules"]) else {
        return Ok(Vec::new());
    };
    rules
        .children_named("requireJavaVersion")
        .iter()
        .map(|rule| {
            let raw = rule.text_of("version").unwrap_or_default();
            expand_property(raw, properties)
        })
        .collect()
}

/// Legacy `reactor_rules`: aggregate rules from the root and its modules.
pub(crate) fn reactor_rules(pom: &Path) -> Result<Vec<RuleValue>, String> {
    let mut values: Vec<String> = Vec::new();
    let mut pending = vec![(pom.to_path_buf(), Vec::<PathBuf>::new())];
    while let Some((current, mut ancestors)) = pending.pop() {
        extend_reactor_ancestors(&current, &mut ancestors)?;
        let models = pom_models(&current)?;
        pending.extend(
            module_paths(models.last().map(|leaf| &leaf.root), &current)?
                .into_iter()
                .map(|path| (path, ancestors.clone())),
        );
        for rule in enforcer_rules(&models)? {
            values.push(rule.text().to_owned());
        }
    }
    values.dedup();
    values.iter().map(|value| RuleValue::parse(value)).collect()
}

fn extend_reactor_ancestors(current: &Path, ancestors: &mut Vec<PathBuf>) -> Result<(), String> {
    let canonical = std::fs::canonicalize(current)
        .map_err(|error| format!("cannot resolve {}: {error}", current.display()))?;
    if ancestors.contains(&canonical) {
        return Err(String::from("cyclic reactor module POM"));
    }
    ancestors.push(canonical);
    Ok(())
}

/// The expanded module pom paths of one reactor leaf.
fn module_paths(leaf: Option<&X>, current: &Path) -> Result<Vec<PathBuf>, String> {
    let Some(leaf) = leaf else {
        return Ok(Vec::new());
    };
    let Some(modules) = leaf.child(&["modules"]) else {
        return Ok(Vec::new());
    };
    let properties = leaf.properties();
    let mut paths = Vec::new();
    for module in modules.children_named("module") {
        let Ok(name) = expand_property(&module.text, &properties) else {
            return Err(format!("unresolved reactor module name: {}", module.text));
        };
        if name.is_empty() {
            return Err(String::from("empty reactor module path"));
        }
        paths.push(module_pom(current, &name));
    }
    Ok(paths)
}

/// The pom path candidate for one module name.
fn module_pom(current: &Path, name: &str) -> PathBuf {
    let mut candidate = current.parent().unwrap_or(Path::new("/")).join(name);
    if candidate.is_dir() || candidate.extension().is_none_or(|ext| ext != "xml") {
        candidate = candidate.join("pom.xml");
    }
    candidate
}

/// Legacy `makevn_java_enforcer_ranges`: newline-joined rules, or a leading
/// `!` diagnostic when inspection fails.
pub(crate) fn enforcer_ranges_text(base: &Path) -> String {
    let pom = base.join("pom.xml");
    if !pom.is_file() {
        return String::new();
    }
    match reactor_rules(&pom) {
        Ok(ranges) => ranges
            .iter()
            .map(|rule| rule.text().to_owned())
            .collect::<Vec<_>>()
            .join("\n"),
        Err(message) => format!("!{message}"),
    }
}

// ---------------------------------------------------------------------------
// Doctor resolution: the snapshot Java keys and the JDK question inputs.
// ---------------------------------------------------------------------------

/// The legacy doctor Java block: resolution per context plus the
/// recommendation and error texts.
pub(crate) struct JavaResolution {
    /// `resolved_code_java_home` / `resolved_karate_java_home`.
    pub(crate) code_java_home: String,
    pub(crate) karate_java_home: String,
    /// Comma-joined compatible homes, or `none`.
    pub(crate) compatible_code_java_homes: String,
    pub(crate) code_java_home_recommendation: String,
    /// `resolved_code_java_version` / `resolved_karate_java_version`.
    pub(crate) code_java_version_line: String,
    pub(crate) karate_java_version_line: String,
    pub(crate) code_java_error: String,
    /// Question inputs: candidate homes (one per line), the recommended
    /// home, and the per-home version detail lines.
    pub(crate) java_homes: String,
    pub(crate) java_recommended: String,
    pub(crate) java_details: String,
}

/// Intermediate resolution state shared by the split helpers.
struct Resolved<'a> {
    code_java_home: Option<PathBuf>,
    recommendation: String,
    compatible_csv: String,
    code_java_error: String,
    java_homes: String,
    java_recommended: String,
    java_details: String,
    ranges: Vec<(String, RuleValue)>,
    inspection_failed: bool,
    code_java_version: &'a str,
    tool_versions_path: &'a str,
}

/// Resolve the doctor Java block for one repository, mirroring the
/// legacy snapshot code (doctor_snapshot.sh 395-447 + jdk_selection.sh).
pub(crate) fn resolve(
    repo_root: &Path,
    base: &Path,
    config_code_java_home: &str,
    code_java_version: &str,
    code_tool_versions_java_version: &str,
    code_tool_versions_path: &str,
    global_java_home: &str,
) -> JavaResolution {
    let ranges_text = enforcer_ranges_text(base);
    let inspection_failed = ranges_text.starts_with('!');
    let ranges = parse_ranges(ranges_text);
    if !base.join("pom.xml").is_file() && !root_has_pom(repo_root) {
        // Legacy returns without candidates when the Maven base is missing.
        return JavaResolution::unresolved();
    }
    let karate_java_home = resolve_karate_home();
    let karate_version_line = match &karate_java_home {
        Some(home) => java_version_line(home).unwrap_or_default(),
        None => String::new(),
    };
    let mut state = Resolved {
        code_java_home: resolve_code_home(
            config_code_java_home,
            global_java_home,
            code_java_version,
            code_tool_versions_java_version,
            code_tool_versions_path,
            &ranges,
            inspection_failed,
        ),
        recommendation: String::new(),
        compatible_csv: String::from("none"),
        code_java_error: String::new(),
        java_homes: String::new(),
        java_recommended: String::new(),
        java_details: String::new(),
        ranges,
        inspection_failed,
        code_java_version,
        tool_versions_path: code_tool_versions_path,
    };
    state.apply_recommendation(base, code_tool_versions_java_version);
    state.apply_question(base);
    let code_version_line = match &state.code_java_home {
        Some(home) => java_version_line(home).unwrap_or_default(),
        None => String::new(),
    };
    JavaResolution {
        code_java_home: state
            .code_java_home
            .map_or_else(|| String::from("unresolved"), |home| display(&home)),
        karate_java_home: karate_java_home
            .map_or_else(|| String::from("unresolved"), |home| display(&home)),
        compatible_code_java_homes: state.compatible_csv,
        code_java_home_recommendation: state.recommendation,
        code_java_version_line: code_version_line,
        karate_java_version_line: karate_version_line,
        code_java_error: state.code_java_error,
        java_homes: state.java_homes,
        java_recommended: state.java_recommended,
        java_details: state.java_details,
    }
}

fn display(home: &Path) -> String {
    home.display().to_string()
}

impl JavaResolution {
    fn unresolved() -> Self {
        Self {
            code_java_home: String::from("unresolved"),
            karate_java_home: String::from("unresolved"),
            compatible_code_java_homes: String::from("none"),
            code_java_home_recommendation: String::new(),
            code_java_version_line: String::new(),
            karate_java_version_line: String::new(),
            code_java_error: String::new(),
            java_homes: String::new(),
            java_recommended: String::new(),
            java_details: String::new(),
        }
    }
}

impl Resolved<'_> {
    /// The legacy recommendation chain: tool-versions gap, version gap,
    /// then the Enforcer override.
    fn apply_recommendation(&mut self, base: &Path, tool_versions_version: &str) {
        if self.code_java_home.is_none() {
            if self.inspection_failed {
                self.recommendation = format!(
                    "Cannot inspect Maven Enforcer requirements: {}",
                    enforcer_ranges_text(base).trim_start_matches('!')
                );
                return;
            }
            let csv = self.tool_gap(tool_versions_version);
            let csv = self.version_gap(csv);
            self.compatible_csv = csv;
            self.enforcer_gap(base);
        }
    }

    /// The tool-versions branch of the legacy recommendation chain.
    fn tool_gap(&mut self, tool_versions_version: &str) -> String {
        if tool_versions_version.is_empty() {
            return self.compatible_csv.clone();
        }
        let compatible = compatible_homes(tool_versions_version.parse::<u32>().ok(), &self.ranges);
        self.recommendation = tool_gap_text(
            tool_versions_version,
            compatible.is_empty(),
            &csv_of(&compatible),
        );
        csv_of(&compatible)
    }

    /// The declared code Java version branch of the chain.
    fn version_gap(&mut self, csv: String) -> String {
        let version = self.code_java_version;
        if version.is_empty() || version == "unresolved" {
            return csv;
        }
        let compatible = compatible_homes(version.parse::<u32>().ok(), &self.ranges);
        if compatible.is_empty() {
            self.recommendation = version_gap_text(version);
        }
        csv_of(&compatible)
    }

    /// The Enforcer text overrides any earlier recommendation.
    fn enforcer_gap(&mut self, base: &Path) {
        let text = enforcer_ranges_text(base);
        if !text.is_empty() && !text.starts_with('!') {
            self.recommendation = enforcer_gap_text(&text);
        }
    }

    /// The legacy multi-JDK question or the pinned-home error path.
    fn apply_question(&mut self, base: &Path) {
        if self.inspection_failed && self.code_java_home.is_none() {
            self.code_java_error.clone_from(&self.recommendation);
            return;
        }
        let config_java_home =
            std::env::var_os("MAKEVN_JAVA_HOME").is_some_and(|value| !value.is_empty());
        self.apply_question_with_config(base, config_java_home);
    }

    fn apply_question_with_config(&mut self, base: &Path, config_java_home: bool) {
        if self.inspection_failed && self.code_java_home.is_none() {
            self.code_java_error.clone_from(&self.recommendation);
            return;
        }
        let tool_versions_declared =
            !self.tool_versions_path.is_empty() && self.tool_versions_path != "unresolved";
        let pinned = self.code_java_home.is_some() || config_java_home || tool_versions_declared;
        if pinned {
            self.pin_error(tool_versions_declared, &enforcer_ranges_text(base));
            return;
        }
        self.multi_jdk_question(tool_versions_declared);
        if self.java_homes.is_empty() {
            self.pin_error(false, &enforcer_ranges_text(base));
        }
    }

    /// Prompt when multiple JDKs satisfy the declared requirement.
    fn multi_jdk_question(&mut self, tool_versions_declared: bool) {
        if tool_versions_declared {
            return;
        }
        let required = self.code_java_version.parse::<u32>().ok();
        if required.is_none() && self.ranges.is_empty() {
            return;
        }
        let compatible = compatible_homes(required, &self.ranges);
        if compatible.len() <= 1 {
            return;
        }
        self.set_java_question(&compatible, required);
    }

    fn set_java_question(&mut self, compatible: &[Jdk], required: Option<u32>) {
        for jdk in compatible {
            self.java_homes.push_str(&display(&jdk.home));
            self.java_homes.push('\n');
            self.java_details
                .push_str(&format!("{}: {}\n", display(&jdk.home), jdk.version_line));
        }
        self.java_recommended = recommended_home(required, &self.ranges)
            .map_or_else(String::new, |jdk| display(&jdk.home));
        self.recommendation = String::from(
            "Multiple compatible JDKs detected. Choose code_java_home through doctor_configure or interactive makevn doctor.",
        );
    }

    /// Legacy error condition: any declared requirement, pin, or explicit
    /// selection while the resolved home is missing or has no launcher.
    fn pin_error(&mut self, tool_versions_declared: bool, ranges_text: &str) {
        let declared = [
            String::from(self.code_java_version),
            String::from(ranges_text),
        ]
        .into_iter()
        .find(|value| !value.is_empty() && value != "unresolved");
        let any_requirement = declared.is_some() || tool_versions_declared;
        let home_valid = self
            .code_java_home
            .as_ref()
            .is_some_and(|home| home.is_dir() && java_cmd_for_home(home).is_some());
        if any_requirement && !home_valid {
            let requirement = declared.unwrap_or_else(|| String::from("explicit selection"));
            self.code_java_error = format!(
                "No usable JDK satisfies the repository Java requirement ({requirement}). Install a compatible JDK and run makevn doctor again. {}",
                self.recommendation
            );
        }
    }
}

fn tool_gap_text(version: &str, empty: bool, csv: &str) -> String {
    if !empty {
        return format!(
            "No exact JDK {version} detected from .tool-versions. Compatible newer local JDKs: {csv}. Set MAKEVN_CODE_JAVA_HOME in .makevn/config after choosing one."
        );
    }
    format!(
        "No exact or compatible JDK {version}+ detected from .tool-versions. Install a matching JDK or set MAKEVN_CODE_JAVA_HOME in .makevn/config."
    )
}

fn version_gap_text(version: &str) -> String {
    format!(
        "No stable JDK {version}+ detected. Automatic selection excludes EA/internal/project builds. Install a stable JDK or explicitly set MAKEVN_CODE_JAVA_HOME in .makevn/config."
    )
}

fn enforcer_gap_text(ranges: &str) -> String {
    format!(
        "No stable JDK satisfies Maven Enforcer requireJavaVersion: {ranges}. Install an accepted stable JDK; do not bypass Enforcer."
    )
}

fn parse_ranges(text: String) -> Vec<(String, RuleValue)> {
    if text.is_empty() || text.starts_with('!') {
        return Vec::new();
    }
    text.lines()
        .filter_map(|rule| {
            RuleValue::parse(rule)
                .ok()
                .map(|parsed| (rule.to_owned(), parsed))
        })
        .collect()
}

fn csv_of(jdks: &[Jdk]) -> String {
    if jdks.is_empty() {
        return String::from("none");
    }
    jdks.iter()
        .map(|jdk| jdk.home.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn declared_asdf_home(tool_path: &str, expected_major: u32) -> Option<PathBuf> {
    let contents = std::fs::read_to_string(tool_path).ok()?;
    let asdf_data = std::env::var_os("ASDF_DATA_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".asdf"));
    contents.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let tool = fields.next()?;
        let version = fields.next().unwrap_or_default();
        if !matches!(tool, "java" | "ivm-java")
            || version.contains('/')
            || matches!(version, "." | "..")
        {
            return None;
        }
        let home = asdf_data.join("installs").join(tool).join(version);
        if !has_java(&home) {
            return None;
        }
        // .tool-versions passes the extracted major, matching the shell's JDK_VERSION gate.
        let actual_major = major_from_version_line(&java_version_line(&home)?)?
            .parse::<u32>()
            .ok()?;
        (actual_major == expected_major).then(|| home_to_normalize(&home))
    })
}

fn tool_versions_pin_home(tool_version: &str, tool_path: &str) -> Option<PathBuf> {
    if tool_path.is_empty() || tool_path == "unresolved" {
        return None;
    }
    let expected_major = tool_version.parse::<u32>().ok()?;
    declared_asdf_home(tool_path, expected_major)
}

/// Resolve explicit pins and the unambiguous compatible JDK.
fn resolve_code_home(
    pin: &str,
    global: &str,
    version: &str,
    tool_version: &str,
    tool_path: &str,
    ranges: &[(String, RuleValue)],
    inspection_failed: bool,
) -> Option<PathBuf> {
    if !pin.is_empty() {
        return Some(PathBuf::from(pin));
    }
    let tool_declared = !tool_path.is_empty() && tool_path != "unresolved";
    if !tool_declared && !global.is_empty() {
        return Some(PathBuf::from(global));
    }
    tool_versions_pin_home(tool_version, tool_path).or_else(|| {
        if inspection_failed {
            return None;
        }
        let required = required_java_major(tool_declared, tool_version, version, ranges)?;
        let homes = compatible_homes(Some(required), ranges);
        let java_home = std::env::var_os("JAVA_HOME")
            .map(PathBuf::from)
            .map(|path| home_to_normalize(&path));
        select_code_home(&homes, required, tool_declared, java_home.as_deref())
    })
}

fn required_java_major(
    tool_declared: bool,
    tool_version: &str,
    version: &str,
    ranges: &[(String, RuleValue)],
) -> Option<u32> {
    if tool_declared {
        tool_version.parse().ok()
    } else if let Ok(major) = version.parse() {
        Some(major)
    } else if !ranges.is_empty() {
        Some(1)
    } else {
        None
    }
}

fn select_code_home(
    homes: &[Jdk],
    required: u32,
    tool_declared: bool,
    java_home: Option<&Path>,
) -> Option<PathBuf> {
    if tool_declared {
        return homes
            .iter()
            .find(|jdk| jdk.major == required)
            .or_else(|| homes.iter().min_by_key(|jdk| jdk.major))
            .map(|jdk| jdk.home.clone());
    }
    if let Some(home) = java_home {
        if homes.iter().any(|jdk| jdk.home == home) {
            return Some(home.to_path_buf());
        }
    }
    if homes.len() == 1 {
        Some(homes[0].home.clone())
    } else {
        None
    }
}

/// Legacy karate context: `MAKEVN_KARATE_JAVA_HOME`, otherwise JAVA_HOME.
/// The legacy karate `effective_java_home` order without a tool-versions
/// pin: the configured karate home, then `MAKEVN_JAVA_HOME`. Plain
/// `JAVA_HOME` stays out of the snapshot, like the legacy report.
/// TODO: Resolve exact asdf tool-versions pins for karate as the shell does.
fn resolve_karate_home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("MAKEVN_KARATE_JAVA_HOME") {
        if !home.is_empty() {
            return Some(PathBuf::from(home));
        }
    }
    if let Some(home) = std::env::var_os("MAKEVN_JAVA_HOME") {
        if !home.is_empty() {
            return Some(PathBuf::from(home));
        }
    }
    None
}

/// `Option::is_none_or` equivalent for plain methods.
fn root_has_pom(repo_root: &Path) -> bool {
    repo_root.join("pom.xml").is_file()
}

#[cfg(test)]
#[path = "jdk_engine_resolution_test.rs"]
mod resolution_tests;
