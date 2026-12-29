//! Repository profile detection ports for the doctor diagnosis.
//!
//! Each detector mirrors its Bash reference in `profile_detection.sh` and
//! `java_maven.sh` while staying a focused function so the CRAP ratchet holds.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "doctor_profile_state.rs"]
mod state;
pub(crate) use state::refresh_profile;

/// The maven-invocation evidence a workflow line contributes to a profile.
#[derive(Default)]
pub(crate) struct InvocationEvidence {
    pub(crate) cli_flags: Vec<String>,
    pub(crate) prop_flags: Vec<String>,
    pub(crate) goals: Vec<String>,
}

/// The strongest workflow-driven profile observed for one makevn command.
pub(crate) struct CommandProfile {
    pub(crate) workflow_file: String,
    pub(crate) cli_flags: String,
    pub(crate) prop_flags: String,
    pub(crate) pre_goals: String,
    pub(crate) score: i32,
}

impl CommandProfile {
    pub(crate) fn none() -> Self {
        Self {
            workflow_file: String::new(),
            cli_flags: String::new(),
            prop_flags: String::new(),
            pre_goals: String::new(),
            score: -1,
        }
    }

    /// The legacy `makevn_detected_command_profile_summary` rendering.
    pub(crate) fn summary(&self) -> String {
        if self.workflow_file.is_empty() {
            return String::from("none");
        }
        let mut summary = self.workflow_file.clone();
        if !self.pre_goals.is_empty() {
            summary.push_str(&format!(" | pre-goals: {}", self.pre_goals));
        }
        if !self.cli_flags.is_empty() {
            summary.push_str(&format!(" | cli: {}", self.cli_flags));
        }
        if !self.prop_flags.is_empty() {
            summary.push_str(&format!(" | props: {}", self.prop_flags));
        }
        summary
    }

    fn from_observation(
        workflow_file: &str,
        evidence: &InvocationEvidence,
        pre_goals: &[String],
    ) -> Self {
        let prop_flags: Vec<String> = evidence
            .prop_flags
            .iter()
            .filter(keep_prop_flag)
            .cloned()
            .collect();
        Self {
            workflow_file: workflow_file.to_owned(),
            cli_flags: evidence.cli_flags.join(" "),
            prop_flags: prop_flags.join(" "),
            pre_goals: pre_goals.join(" "),
            score: 0,
        }
    }
}

fn push_unique(word: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !word.iter().any(|existing| existing == value) {
        word.push(value.to_owned());
    }
}

/// The maven invocation a workflow line runs, mirroring
/// `makevn_extract_maven_invocation`: the token run after the binary.
pub(crate) fn extract_maven_invocation(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let best = ["./mvnw ", "mvnw ", "mvn "]
        .iter()
        .filter_map(|marker| trimmed.find(marker).map(|at| at + marker.len()))
        .min();
    let position = best?;
    Some(trimmed[position..].to_owned())
}

/// Which invocation token list each flag consumes a following value.
fn consumes_next(token: &str) -> bool {
    matches!(
        token,
        "-f" | "--file"
            | "-pl"
            | "--projects"
            | "-rf"
            | "--resume-from"
            | "-s"
            | "--settings"
            | "-gs"
            | "--global-settings"
            | "-t"
            | "--toolchains"
    )
}

/// Parse a maven invocation body into flag/goal evidence, mirroring the
/// token walk in `makevn_detect_command_profile_from_invocation`.
pub(crate) fn parse_invocation(tokens: &[&str]) -> InvocationEvidence {
    let mut evidence = InvocationEvidence::default();
    let mut tokens = tokens.iter().copied();
    while let Some(token) = tokens.next() {
        if let Some(flag) = canonical_cli_flag(token) {
            push_unique(&mut evidence.cli_flags, flag);
        } else if token.starts_with("-D") {
            push_unique(&mut evidence.prop_flags, token);
        } else if consumes_next(token) {
            tokens.next();
        } else if !token.starts_with('-') {
            evidence.goals.push(token.to_owned());
        }
    }
    evidence
}

fn canonical_cli_flag(token: &str) -> Option<&'static str> {
    match token {
        "-B" | "--batch-mode" => Some("-B"),
        "-nsu" | "--no-snapshot-updates" => Some("-nsu"),
        _ => None,
    }
}

/// The command a goal maps to in the legacy command-profile model.
fn command_for_goal(goal: &str) -> Option<&'static str> {
    match goal {
        "compile" => Some("compile"),
        "package" => Some("build"),
        "test" => Some("test"),
        "verify" => Some("verify"),
        _ => None,
    }
}

/// The single primary goal an invocation must resolve to for the legacy
/// profile to count it (`primary_goal_count -eq 1`).
fn primary_goal(goals: &[String]) -> Option<(usize, &'static str)> {
    let mut found: Option<(usize, &'static str)> = None;
    let mut count = 0;
    for (index, goal) in goals.iter().enumerate() {
        if let Some(command) = command_for_goal(goal) {
            found = Some((index, command));
            count += 1;
        }
    }
    (count == 1).then(|| found.expect("count is one implies a value"))
}

/// Pre-goals recorded before the primary goal, mirroring the legacy rule
/// that `clean` only counts when the command is not verify itself.
fn pre_goals(command: &str, goals: &[String], primary_index: usize) -> Vec<String> {
    if command == "verify" {
        return Vec::new();
    }
    goals[..primary_index]
        .iter()
        .filter(|goal| goal.as_str() == "clean")
        .map(|goal| goal.clone())
        .collect()
}

/// The legacy scoring heuristics for one command-profile observation.
fn command_score(command: &str, workflow_file: &str, evidence: &InvocationEvidence) -> i32 {
    let mut score = 10;
    if workflow_path_matches(command, workflow_file) {
        score += 30;
    }
    if evidence.goals.len() == 1 {
        score += 10;
    }
    if evidence.goals.len() == 2 && evidence.goals[0] == "clean" {
        score += 8;
    }
    if command == "build" && evidence.prop_flags.iter().any(|flag| flag == "-DskipTests") {
        score += 5;
    }
    score
}

/// Legacy `makevn_command_profile_path_match`: the workflow filename test.
fn workflow_path_matches(command: &str, workflow_file: &str) -> bool {
    let markers: &[&str] = match command {
        "compile" => &["compile", "build"],
        "build" => &["build", "package", "release", "publish"],
        "test" => &["test", "unit"],
        "verify" => &["verify", "e2e", "integration", "acceptance", "quality"],
        _ => return false,
    };
    let file = workflow_file.to_lowercase();
    markers.iter().any(|marker| file.contains(marker))
}

/// The legacy inferred-prop-flag drop list: test-skipping and release
/// bookkeeping flags never describe a repository command profile.
fn is_inferred_prop_flag(token: &str) -> bool {
    let name = token.split('=').next().unwrap_or(token);
    is_skip_prop_flag(token)
        || matches!(
            name,
            "-DskipUTs"
                | "-Dskip.unit.tests"
                | "-Dskip.integration.tests"
                | "-Dmaven.build.cache.enabled"
                | "-DreleaseType"
                | "-DreleaseForce"
                | "-DreleaseVersion"
                | "-DyankRelease"
                | "-DnewVersion"
                | "-DprojectType"
                | "-DoutputName"
                | "-DoutputFormat"
                | "-DoutputDirectory"
                | "-DgenerateReports"
                | "-DalwaysGenerateSurefireReport"
                | "-DalwaysGenerateFailsafeReport"
                | "-Dexec.executable"
                | "-Dexec.args"
                | "-Dexpression"
                | "-DforceStdout"
                | "-Dartifact"
                | "-Dtransitive"
                | "-DincludeTestScope"
                | "-DAPP_PORT"
        )
        || token.starts_with("-Dsonar.")
        || token.starts_with("-Dkarate.")
        || credential_prop_flag(token)
}

/// The test-skipping flags the legacy verify filter names with accepted values.
fn is_skip_prop_flag(token: &str) -> bool {
    let (name, value) = match token.split_once('=') {
        Some((name, value)) => (name, value),
        None => (token, ""),
    };
    let skip_names = [
        "-DskipTests",
        "-Dmaven.test.skip",
        "-DskipIT",
        "-DskipITs",
        "-DskipITests",
        "-DskipIntegrationTests",
        "-DskipFailsafeTests",
        "-Dmaven.failsafe.skip",
    ];
    if !skip_names.contains(&name) {
        return false;
    }
    value.is_empty() || matches!(value, "true" | "1" | "yes")
}

/// Credential-shaped `-D` flags are never recorded in a profile.
fn credential_prop_flag(token: &str) -> bool {
    let name = token.split('=').next().unwrap_or(token);
    ["token", "password", "secret", "accesskey", "secretkey"]
        .iter()
        .any(|suffix| name == &format!("-D{suffix}") || name.ends_with(&format!(".{suffix}")))
        && name.starts_with("-D")
}

fn keep_prop_flag(token: &&String) -> bool {
    !is_inferred_prop_flag(token)
}

/// Record one invocation observation into the command profile it belongs to.
fn observe_invocation(
    profiles: &mut [&mut CommandProfile],
    commands: [&'static str; 4],
    workflow_file: &str,
    evidence: &InvocationEvidence,
) {
    let Some((primary_index, command)) = primary_goal(&evidence.goals) else {
        return;
    };
    let score = command_score(command, workflow_file, evidence);
    let slot = commands
        .iter()
        .position(|name| *name == command)
        .and_then(|index| profiles.get_mut(index).map(|profile| &mut **profile));
    let Some(profile) = slot else {
        return;
    };
    if score <= profile.score {
        return;
    }
    let pre = pre_goals(command, &evidence.goals, primary_index);
    *profile = CommandProfile::from_observation(workflow_file, evidence, &pre);
    profile.score = score;
}

/// Detect the coverage-profile flags a `-P`/`--activate-profiles` token
/// carries, mirroring `makevn_extract_coverage_profiles_flag`.
fn coverage_profile_flag(token: &str) -> Option<String> {
    let profiles = token
        .strip_prefix("--activate-profiles")
        .map(str::trim_start)
        .or_else(|| token.strip_prefix("-P").filter(|values| !values.is_empty()))?;
    let mut matched = Vec::new();
    for entry in profiles
        .split(',')
        .filter(|entry| entry.contains("jacoco") || entry.contains("coverage"))
    {
        push_unique(&mut matched, entry);
    }
    (!matched.is_empty()).then(|| format!("-P{}", matched.join(",")))
}

/// Parse one invocation for coverage activation signals, mirroring
/// `makevn_detect_coverage_activation_from_invocation` up to the goal check.
fn coverage_from_tokens(tokens: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut cli_flags = Vec::new();
    let mut prop_flags = Vec::new();
    let mut tokens = tokens.iter().copied();
    while let Some(token) = tokens.next() {
        let profile_flag = if token == "--activate-profiles" {
            tokens
                .next()
                .and_then(|value| coverage_profile_flag(&format!("--activate-profiles {value}")))
        } else {
            coverage_profile_flag(token)
        };
        if let Some(flag) = profile_flag {
            push_unique(&mut cli_flags, &flag);
        } else if consumes_next(token) {
            tokens.next();
        } else if is_coverage_prop(token) {
            push_unique(&mut prop_flags, token);
        }
    }
    (cli_flags, prop_flags)
}

/// Whether a `-D` token counts as a coverage activation signal.
fn is_coverage_prop(token: &str) -> bool {
    token == "-Djacoco.skip=false"
        || token.starts_with("-Dcoverage.")
        || token.starts_with("-Djacoco-agent.")
        || token == "-Damiga.jacoco"
        || token.starts_with("-Damiga.jacoco=")
}

fn goal_requires_build(goal: &str) -> bool {
    matches!(goal, "test" | "verify" | "install" | "package")
}

/// Score one coverage observation like the legacy scoring heuristics.
fn coverage_score(
    workflow_file: &str,
    cli_flags: &[String],
    prop_flags: &[String],
    goals: usize,
) -> i32 {
    let mut score = 10;
    let file = workflow_file.to_lowercase();
    if ["test", "coverage", "sonar"]
        .iter()
        .any(|marker| file.contains(marker))
    {
        score += 20;
    }
    if cli_flags.iter().any(|flag| flag.starts_with("-Pjacoco")) {
        score += 20;
    }
    if prop_flags.iter().any(|flag| flag == "-Djacoco.skip=false") {
        score += 10;
    }
    if goals == 1 {
        score += 5;
    }
    score
}

/// The coverage pom markers, one scan over the reactor poms.
fn jacoco_pom_profile(base: &Path) -> bool {
    walk_poms(base, &|text| text.contains("<id>jacoco</id>"))
}

/// Whether the repository declares the Maven build cache extension.
pub(crate) fn maven_cache_source(base: &Path) -> &'static str {
    let extensions = base.join(".mvn/extensions.xml");
    if read_contains_words(
        &extensions,
        &["maven-build-cache-extension", "maven-build-cache"],
    ) {
        return "pom";
    }
    let config = base.join(".mvn/maven.config");
    if read_contains_words(&config, &["maven.build.cache.enabled=true"]) {
        return "pom";
    }
    if walk_poms(base, &|text| {
        text.contains("maven-build-cache-extension") || text.contains("maven.build.cache.enabled")
    }) {
        return "pom";
    }
    "unresolved"
}

fn read_contains_words(path: &Path, words: &[&str]) -> bool {
    fs::read_to_string(path)
        .map(|text| words.iter().any(|word| text.contains(word)))
        .unwrap_or(false)
}

/// Walk the reactor pom files under `base` until the predicate matches.
fn walk_poms(base: &Path, predicate: &dyn Fn(&str) -> bool) -> bool {
    let mut pending = vec![base.to_path_buf()];
    let mut visited = BTreeSet::new();
    while let Some(dir) = pending.pop() {
        let canonical = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if !visited.insert(canonical) {
            continue;
        }
        if has_matching_pom(&dir, predicate, &mut pending) {
            return true;
        }
        push_subdirectories(&dir, &mut pending);
    }
    false
}

fn has_matching_pom(
    dir: &Path,
    predicate: &dyn Fn(&str) -> bool,
    pending: &mut Vec<PathBuf>,
) -> bool {
    let pom = dir.join("pom.xml");
    if !pom.is_file() || is_ignored_pom_dir(&pom) {
        return false;
    }
    let Ok(text) = fs::read_to_string(&pom) else {
        return false;
    };
    if predicate(&text) {
        return true;
    }
    collect_module_dirs(&text, &pom, pending);
    false
}

/// Target and node_modules directories never contribute reactor poms.
fn is_ignored_pom_dir(pom: &Path) -> bool {
    pom.components().any(|component| {
        let name = component.as_os_str().to_string_lossy();
        name == "target" || name == "node_modules"
    })
}

fn push_subdirectories(dir: &Path, pending: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        pending.extend(
            entries
                .filter_map(std::result::Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_dir()),
        );
    }
}

fn collect_module_dirs(text: &str, pom: &Path, pending: &mut Vec<PathBuf>) {
    pending.extend(
        text.lines()
            .filter_map(module_text)
            .map(|module| pom.parent().unwrap_or(pom).join(module)),
    );
}

fn module_text(line: &str) -> Option<String> {
    let start = line.find("<module>")? + "<module>".len();
    let end = line.find("</module>")?;
    let module = line[start..end].trim();
    (!module.is_empty()).then(|| module.to_owned())
}

/// The tool-versions file the code context pins, mirroring
/// `makevn_detect_code_tool_versions_fresh` (base first, repo root second).
pub(crate) fn detect_code_tool_versions(
    repo_root: &Path,
    base: &Path,
    config_value: &str,
) -> Option<PathBuf> {
    if !config_value.is_empty() {
        return Some(PathBuf::from(config_value));
    }
    [
        base.join(".tool-versions"),
        repo_root.join(".tool-versions"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

/// The tool-versions file the karate context pins, mirroring
/// `makevn_detect_karate_tool_versions_fresh`.
pub(crate) fn detect_karate_tool_versions(repo_root: &Path, config_value: &str) -> Option<PathBuf> {
    if !config_value.is_empty() {
        return Some(PathBuf::from(config_value));
    }
    let path = repo_root.join("e2e/karate/.tool-versions");
    path.is_file().then_some(path)
}

/// The Java major a `.tool-versions` pins, mirroring
/// `makevn_tool_versions_java_major`: first `java` or `ivm-java` entry.
pub(crate) fn tool_versions_java_major(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let Some((tool, version)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if tool != "java" && tool != "ivm-java" {
            continue;
        }
        return major_from_designator(version.trim());
    }
    None
}

/// The legacy `sed -E 's/.*-([0-9]+)(\..*)?$/\1/'` major extraction.
fn major_from_designator(designator: &str) -> Option<String> {
    let major = designator.rsplit('-').next()?.split('.').next()?.to_owned();
    major.parse::<u32>().ok().map(|_| major)
}
/// One workflow-file observation pass, mirroring
/// `makevn_detect_workflow_maven_flags` across all workflow files.
pub(crate) struct WorkflowDetections {
    pub(crate) relative_files: Vec<String>,
    pub(crate) maven_cli_flags: Vec<String>,
    pub(crate) coverage: CoverageActivationSummary,
    pub(crate) compile: CommandProfile,
    pub(crate) build: CommandProfile,
    pub(crate) test: CommandProfile,
    pub(crate) verify: CommandProfile,
}

impl WorkflowDetections {
    pub(crate) fn new() -> Self {
        Self {
            relative_files: Vec::new(),
            maven_cli_flags: Vec::new(),
            coverage: CoverageActivationSummary::none(),
            compile: CommandProfile::none(),
            build: CommandProfile::none(),
            test: CommandProfile::none(),
            verify: CommandProfile::none(),
        }
    }

    fn collect(repo_root: &Path) -> Self {
        let mut workflows = Self::new();
        for path in workflow_files_sorted(repo_root) {
            let relative = path
                .strip_prefix(repo_root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            if let Ok(text) = fs::read_to_string(&path) {
                workflows.scan(&relative, &text);
            }
        }
        workflows
    }

    /// Scan one workflow file, mirroring the legacy line walk.
    pub(crate) fn scan(&mut self, relative_path: &str, text: &str) {
        self.relative_files.push(relative_path.to_owned());
        for line in text.lines() {
            if line.contains("mvn ") || line.contains("./mvnw ") || line.contains("mvnw ") {
                self.scan_line(relative_path, line);
            }
        }
    }

    fn scan_line(&mut self, relative_path: &str, line: &str) {
        let Some(invocation) = extract_maven_invocation(line) else {
            return;
        };
        if line.contains(" -B") || line.contains(" --batch-mode") {
            push_unique(&mut self.maven_cli_flags, "-B");
        }
        if line.contains(" -nsu") || line.contains(" --no-snapshot-updates") {
            push_unique(&mut self.maven_cli_flags, "-nsu");
        }
        // Keep CI expressions out of local profiles and prevent their words
        // from being counted as Maven goals.
        static CI_EXPRESSION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"\$\{\{(?:'[^']*'|[^'])*?\}\}")
                .expect("valid GitHub Actions expression pattern")
        });
        let invocation = CI_EXPRESSION.replace_all(&invocation, regex::NoExpand("${{"));
        let tokens: Vec<&str> = invocation
            .split_whitespace()
            .map(|token| if token.contains("${{") { "-" } else { token })
            .collect();
        let evidence = parse_invocation(&tokens);
        let commands = ["compile", "build", "test", "verify"];
        let mut profiles = [
            &mut self.compile as &mut CommandProfile,
            &mut self.build,
            &mut self.test,
            &mut self.verify,
        ];
        observe_invocation(&mut profiles, commands, relative_path, &evidence);
        self.observe_coverage(relative_path, &tokens, evidence.goals.len());
    }

    fn observe_coverage(&mut self, relative_path: &str, tokens: &[&str], goal_count: usize) {
        let (cli, props) = coverage_from_tokens(tokens);
        if cli.is_empty() && props.is_empty() {
            return;
        }
        let has_build_goal = tokens.iter().any(|token| goal_requires_build(token));
        if !has_build_goal {
            return;
        }
        let score = coverage_score(relative_path, &cli, &props, goal_count);
        if score <= self.coverage.score {
            return;
        }
        self.coverage = CoverageActivationSummary {
            summary: coverage_summary(&cli, &props),
            source: relative_path.to_owned(),
            cli_flags: cli.join(" "),
            prop_flags: props.join(" "),
            score,
        };
    }
}

/// The rendered coverage activation the snapshot exposes.
pub(crate) struct CoverageActivationSummary {
    pub(crate) summary: String,
    source: String,
    cli_flags: String,
    prop_flags: String,
    pub(crate) score: i32,
}

/// The legacy `makevn_detected_coverage_activation_summary` rendering.
fn coverage_summary(cli_flags: &[String], prop_flags: &[String]) -> String {
    let mut summary = String::from("detected");
    if !cli_flags.is_empty() {
        summary.push_str(&format!(" | cli: {}", cli_flags.join(" ")));
    }
    if !prop_flags.is_empty() {
        summary.push_str(&format!(" | props: {}", prop_flags.join(" ")));
    }
    summary
}

impl CoverageActivationSummary {
    pub(crate) fn none() -> Self {
        Self {
            summary: String::from("none"),
            source: String::new(),
            cli_flags: String::new(),
            prop_flags: String::new(),
            score: -1,
        }
    }
}

/// The legacy `repository_analysis` fields a full doctor snapshot reports.
pub(crate) struct RepoAnalysis {
    pub(crate) code_tool_versions: String,
    pub(crate) karate_tool_versions: String,
    pub(crate) code_java_version: String,
    pub(crate) detected_workflow_files: String,
    pub(crate) detected_maven_cli_flags: String,
    pub(crate) detected_maven_prop_flags: String,
    pub(crate) detected_maven_cache_source: String,
    pub(crate) detected_coverage_activation: String,
    pub(crate) detected_coverage_threshold: String,
    pub(crate) detected_coverage_changes_threshold: String,
    pub(crate) compile_profile: String,
    pub(crate) build_profile: String,
    pub(crate) test_profile: String,
    pub(crate) verify_profile: String,
    pub(crate) jacoco_report_layout: String,
    pub(crate) jacoco_report_dir: String,
    pub(crate) jacoco_xml_reports: String,
    pub(crate) crap_analyzer: String,
    pub(crate) checkstyle_available: String,
    pub(crate) mutation_available: String,
    pub(crate) mutation_goal: String,
    pub(crate) resolved_code_maven: String,
    pub(crate) code_maven_diagnostic: String,
    pub(crate) resolved_karate_maven: String,
    pub(crate) karate_maven_diagnostic: String,
    pub(crate) run_command_configured: String,
    pub(crate) persisted_profile: String,
    /// The detected `maven_base_path` kept for the deferred Maven diagnostics.
    pub(crate) maven_base_path: String,
}

impl RepoAnalysis {
    /// Collect the analysis fields for one repository, mirroring
    /// `makevn_detect_repo_profile` plus the snapshot assembly defaults.
    pub(crate) fn collect(
        repo_root: &Path,
        base: &Path,
        code_tool_versions_config: &str,
        karate_tool_versions_config: &str,
        coverage_config: &CoverageConfig,
    ) -> Self {
        let workflows = WorkflowDetections::collect(repo_root);
        let thresholds = workflow_thresholds(repo_root);
        let cache = maven_cache_source(base);
        let jacoco = jacoco_analysis(base);
        let pom_jacoco = jacoco_pom_profile(base);
        let mutation = mutation_analysis(base);
        let code_tool_versions =
            detect_code_tool_versions(repo_root, base, code_tool_versions_config).map_or_else(
                || String::from("unresolved"),
                |path| path.to_string_lossy().into_owned(),
            );
        Self {
            code_java_version: code_java_version(base, &code_tool_versions),
            code_tool_versions,
            karate_tool_versions: detect_karate_tool_versions(
                repo_root,
                karate_tool_versions_config,
            )
            .map_or_else(
                || String::from("unresolved"),
                |path| path.to_string_lossy().into_owned(),
            ),
            detected_workflow_files: join_or(&workflows.relative_files, " ", "none"),
            detected_maven_cli_flags: join_or(&workflows.maven_cli_flags, " ", "none"),
            detected_maven_prop_flags: if cache == "pom" {
                String::from("-Dmaven.build.cache.enabled=true")
            } else {
                String::from("none")
            },
            detected_maven_cache_source: String::from(cache),
            detected_coverage_activation: detection_summary(&workflows.coverage, pom_jacoco),
            detected_coverage_threshold: threshold_report(
                &coverage_config.min,
                &thresholds.coverage,
            ),
            detected_coverage_changes_threshold: threshold_report(
                &coverage_config.min_changes,
                &thresholds.changes,
            ),
            compile_profile: workflows.compile.summary(),
            build_profile: workflows.build.summary(),
            test_profile: workflows.test.summary(),
            verify_profile: workflows.verify.summary(),
            jacoco_report_layout: jacoco.layout,
            jacoco_report_dir: jacoco.report_dir,
            jacoco_xml_reports: jacoco.xml_reports,
            crap_analyzer: crap_analyzer(),
            checkstyle_available: if checkstyle_available(base) {
                String::from("yes")
            } else {
                String::from("no")
            },
            mutation_available: mutation.available,
            mutation_goal: if mutation.goal.is_empty() {
                String::from("pitest:mutationCoverage")
            } else {
                mutation.goal
            },
            resolved_code_maven: String::new(),
            code_maven_diagnostic: String::new(),
            resolved_karate_maven: String::new(),
            karate_maven_diagnostic: String::new(),
            run_command_configured: if std::env::var_os("MAKEVN_RUN_CMD")
                .is_some_and(|value| !value.is_empty())
            {
                String::from("yes")
            } else {
                String::from("no")
            },
            persisted_profile: persisted_profile(repo_root),
            maven_base_path: base.to_string_lossy().into_owned(),
        }
    }

    /// The Maven executables and diagnostics need the resolved code
    /// `JAVA_HOME`, so they settle after the JDK engine ran.
    pub(crate) fn with_maven_diagnostics(mut self, repo_root: &Path, code_java_home: &str) -> Self {
        let base = PathBuf::from(&self.maven_base_path);
        self.resolved_code_maven =
            resolved_maven(repo_root, &base, &self.code_tool_versions, "code");
        self.code_maven_diagnostic = maven_diagnostic(
            repo_root,
            &base,
            &self.code_tool_versions,
            "code",
            code_java_home,
        );
        self.resolved_karate_maven = resolved_karate_maven(repo_root, &self.karate_tool_versions);
        self.karate_maven_diagnostic =
            karate_maven_diagnostic(repo_root, &self.karate_tool_versions);
        self
    }
}

/// Coverage thresholds from `.makevn/config`, mirroring
/// `MAKEVN_MIN_COVERAGE_THRESHOLD` and `MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD`.
pub(crate) struct CoverageConfig {
    pub(crate) min: String,
    pub(crate) min_changes: String,
}

impl CoverageConfig {
    pub(crate) fn from_assignments(config: &[crate::doctor_config::Assignment]) -> Self {
        let value = |key: &str| {
            config
                .iter()
                .find(|entry| entry.key == key)
                .map(|entry| entry.value.clone())
                .unwrap_or_default()
        };
        Self {
            min: value("MAKEVN_MIN_COVERAGE_THRESHOLD"),
            min_changes: value("MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD"),
        }
    }
}

fn join_or(values: &[String], separator: &str, empty: &str) -> String {
    if values.is_empty() {
        empty.to_owned()
    } else {
        values.join(separator)
    }
}

/// The coverage activation summary with the legacy pom-profile fallback:
/// workflow evidence wins, then a reactor `-Pjacoco` profile, then `none`.
fn detection_summary(coverage: &CoverageActivationSummary, pom_jacoco: bool) -> String {
    if coverage.score >= 0 {
        return coverage.summary.clone();
    }
    if pom_jacoco {
        return String::from("pom profile | cli: -Pjacoco");
    }
    String::from("none")
}

/// The legacy code Java version chain: pom declaration first, then the
/// `.tool-versions` major.
fn code_java_version(base: &Path, code_tool_versions: &str) -> String {
    detect_java_version_from_pom(base)
        .or_else(|| {
            let path = std::path::PathBuf::from(code_tool_versions);
            if path.as_os_str() == "unresolved" {
                return None;
            }
            tool_versions_java_major(&path)
        })
        .unwrap_or_else(|| String::from("unresolved"))
}

/// The legacy threshold rendering: explicit config wins, then workflow
/// detection, then `unresolved`.
fn threshold_report(configured: &str, detected: &str) -> String {
    if !configured.is_empty() {
        format!("{configured} (from config)")
    } else if !detected.is_empty() {
        format!("{detected} (from workflow)")
    } else {
        String::from("unresolved")
    }
}
/// The workflow-driven coverage thresholds, mirroring
/// `makevn_detect_workflow_coverage_threshold` and the changes variant.
pub(crate) struct WorkflowThresholds {
    pub(crate) coverage: String,
    pub(crate) changes: String,
}

pub(crate) fn workflow_thresholds(repo_root: &Path) -> WorkflowThresholds {
    let mut thresholds = WorkflowThresholds {
        coverage: String::new(),
        changes: String::new(),
    };
    for path in workflow_files_sorted(repo_root) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if thresholds.coverage.is_empty() {
            thresholds.coverage =
                threshold_line(&text, threshold_coverage_line, "MIN_COVERAGE_THRESHOLD")
                    .unwrap_or_default();
        }
        if thresholds.changes.is_empty() {
            thresholds.changes = threshold_line(
                &text,
                threshold_changes_line,
                "MIN_COVERAGE_CHANGES_THRESHOLD",
            )
            .unwrap_or_default();
        }
    }
    thresholds
}

type ThresholdMatcher = fn(&str) -> Option<String>;

/// The first threshold a workflow yields, mirroring the legacy per-line
/// regex fallback order: an inline `--threshold` wins, then the honored
/// environment assignment.
fn threshold_line(text: &str, matcher: ThresholdMatcher, variable: &str) -> Option<String> {
    let mut from_assignment = String::new();
    for line in text.lines() {
        if let Some(value) = matcher(line) {
            return Some(value);
        }
        if let Some(value) = threshold_assignment(line, variable) {
            from_assignment = value;
        }
    }
    (!from_assignment.is_empty()).then_some(from_assignment)
}

fn threshold_assignment(line: &str, variable: &str) -> Option<String> {
    let pattern = format!(r#"\b(?:MAKEVN_)?{variable}\s*[:=]\s*"?([0-9]+(?:\.[0-9]+)?)"?"#);
    let regex = regex::Regex::new(&pattern).ok()?;
    Some(regex.captures(line)?.get(1)?.as_str().to_owned())
}

fn threshold_coverage_line(line: &str) -> Option<String> {
    let regex =
        regex::Regex::new(r"(?:^|\s)coverage\s.*--threshold\s+([0-9]+(?:\.[0-9]+)?)").ok()?;
    Some(regex.captures(line)?.get(1)?.as_str().to_owned())
}

fn threshold_changes_line(line: &str) -> Option<String> {
    let regex =
        regex::Regex::new(r"coverage-changes\s.*--threshold\s+([0-9]+(?:\.[0-9]+)?)").ok()?;
    Some(regex.captures(line)?.get(1)?.as_str().to_owned())
}

/// Sorted `.github/workflows/*.{yml,yaml}` files, matching the legacy
/// `LC_ALL=C sort` traversal order.
pub(crate) fn workflow_files_sorted(repo_root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let entries = match fs::read_dir(repo_root.join(".github/workflows")) {
        Ok(entries) => entries,
        Err(_) => return files,
    };
    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();
        let extension = path
            .extension()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_file() && (extension == "yml" || extension == "yaml") {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// The legacy JaCoCo snapshot fields for one Maven base path.
pub(crate) struct JacocoAnalysis {
    pub(crate) layout: String,
    pub(crate) report_dir: String,
    pub(crate) xml_reports: String,
}

pub(crate) fn jacoco_analysis(base: &Path) -> JacocoAnalysis {
    let module = jacoco_aggregate_module(base).map(str::to_owned);
    let xml_reports = count_jacoco_xml(base).to_string();
    if let Some(module) = module.as_deref() {
        return JacocoAnalysis {
            layout: format!("aggregate:{module}"),
            report_dir: base
                .join(module)
                .join("target/site/jacoco-aggregate")
                .to_string_lossy()
                .into_owned(),
            xml_reports,
        };
    }
    let single = base.join("target/site/jacoco/jacoco.csv").is_file();
    if single {
        return JacocoAnalysis {
            layout: String::from("single-module"),
            report_dir: base
                .join("target/site/jacoco")
                .to_string_lossy()
                .into_owned(),
            xml_reports,
        };
    }
    let csv_dirs = jacoco_csv_dirs(base);
    if csv_dirs.is_empty() {
        return JacocoAnalysis {
            layout: String::from("not detected"),
            report_dir: String::from("not detected"),
            xml_reports,
        };
    }
    JacocoAnalysis {
        layout: format!("multi-module:{} reports", csv_dirs.len()),
        report_dir: csv_dirs[0].display().to_string(),
        xml_reports,
    }
}

/// The legacy `makevn_detect_jacoco_module_name` directory probes.
fn jacoco_aggregate_module(base: &Path) -> Option<&'static str> {
    [
        "jacoco-report-aggregate",
        "coverage-report",
        "test-coverage",
    ]
    .into_iter()
    .find(|module| base.join(module).is_dir())
}

/// The legacy `find -name jacoco.xml -path '*/target/*'` count.
fn count_jacoco_xml(base: &Path) -> usize {
    let mut count = 0;
    walk(base, &mut |path: &Path| {
        if path
            .file_name()
            .map(|name| name == "jacoco.xml")
            .unwrap_or(false)
            && path
                .components()
                .any(|component| component.as_os_str() == "target")
        {
            count += 1;
        }
    });
    count
}

/// Every `*/target/site/jacoco/jacoco.csv` directory, sorted (legacy order).
fn jacoco_csv_dirs(base: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    walk(base, &mut |path: &Path| {
        if path
            .file_name()
            .map(|name| name == "jacoco.csv")
            .unwrap_or(false)
            && path
                .parent()
                .is_some_and(|parent| parent.ends_with("target/site/jacoco"))
        {
            if let Some(parent) = path.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
    });
    dirs.sort();
    dirs
}
/// The crap4java analyzer source, mirroring the legacy environment, config
/// and managed-cache precedence.
pub(crate) fn crap_analyzer() -> String {
    if let Some(jar) = std::env::var_os("MAKEVN_CRAP4JAVA_JAR") {
        let jar = PathBuf::from(jar);
        if jar.is_file() {
            return format!("{} (from environment)", jar.display());
        }
    }
    if let Some(jar) = crap_cache_jar() {
        return format!("{} (managed)", jar.display());
    }
    String::from("not installed")
}

/// The legacy `makevn_crap_cache_jar` location: `$XDG_CACHE_HOME` or
/// `$HOME/.cache`, per the managed crap4java version.
fn crap_cache_jar() -> Option<PathBuf> {
    const CRAP4JAVA_VERSION: &str = "0.1.0";
    let cache_root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".cache"))
                .filter(|path| !path.as_os_str().is_empty())
        })?;
    let jar = cache_root
        .join("makevn")
        .join("crap4java")
        .join(CRAP4JAVA_VERSION)
        .join(format!("crap4java-{CRAP4JAVA_VERSION}.jar"));
    jar.is_file().then_some(jar)
}

/// Whether Checkstyle can run, mirroring the legacy plugin scan.
pub(crate) fn checkstyle_available(base: &Path) -> bool {
    pom_plugin(base, checkstyle_plugin_goal).is_some()
}

/// The legacy Checkstyle goal rendering from the plugin tag.
fn checkstyle_plugin_goal(_pom: &str, artifact: &str, group: &str) -> Option<String> {
    if artifact != "maven-checkstyle-plugin" {
        return None;
    }
    if group.is_empty() || group == "org.apache.maven.plugins" {
        return Some(String::from(
            "org.apache.maven.plugins:maven-checkstyle-plugin:check",
        ));
    }
    Some(format!("{group}:maven-checkstyle-plugin:check"))
}

/// The legacy mutation fields for one Maven base path.
pub(crate) struct MutationAnalysis {
    pub(crate) available: String,
    pub(crate) goal: String,
}

pub(crate) fn mutation_analysis(base: &Path) -> MutationAnalysis {
    match pom_plugin(base, pit_goal_for_plugin) {
        Some(goal) => MutationAnalysis {
            available: String::from("yes"),
            goal,
        },
        None => MutationAnalysis {
            available: String::from("no"),
            goal: String::new(),
        },
    }
}

/// The legacy pit goal extraction: an explicit `<goal>` wins, otherwise
/// the default `pitest:mutationCoverage`.
fn pit_goal_for_plugin(pom: &str, artifact: &str, group: &str) -> Option<String> {
    if artifact != "pitest-maven" {
        return None;
    }
    let _ = group;
    let regex =
        regex::Regex::new(r"<goal(\s[^>]*)?>\s*(mutationCoverage|pit|run)\s*</goal>").ok()?;
    let goal = regex
        .captures(pom)
        .and_then(|captures| captures.get(2))
        .map(|goal| goal.as_str().to_owned())
        .unwrap_or_else(|| String::from("mutationCoverage"));
    Some(format!("pitest:{goal}"))
}

/// Scan the reactor poms for the first plugin block a decider accepts.
fn pom_plugin(base: &Path, decide: fn(&str, &str, &str) -> Option<String>) -> Option<String> {
    let mut result = None;
    walk(base, &mut |path: &Path| {
        if result.is_some()
            || path
                .file_name()
                .map(|name| name != "pom.xml")
                .unwrap_or(true)
        {
            return;
        }
        if is_ignored_pom_dir(path) {
            return;
        }
        if let Ok(text) = fs::read_to_string(path) {
            for (artifact, group) in plugin_blocks(&text) {
                if let Some(decided) = decide(&text, &artifact, &group) {
                    result = Some(decided);
                }
            }
        }
    });
    result
}

/// The `(artifactId, groupId)` pairs inside pom `<plugin>` blocks.
fn plugin_blocks(pom: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let rest = pom;
    let mut cursor = 0;
    while let Some(start) = rest[cursor..].find("<plugin") {
        let block_start = cursor + start;
        let Some(end) = rest[block_start..].find("</plugin>") else {
            break;
        };
        let block = &rest[block_start..block_start + end];
        pairs.push(plugin_pair(block));
        cursor = block_start + end + "</plugin>".len();
    }
    pairs
}

fn plugin_pair(block: &str) -> (String, String) {
    (tag_value(block, "artifactId"), tag_value(block, "groupId"))
}

fn tag_value(block: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = match block.find(&open) {
        Some(start) => start + open.len(),
        None => return String::new(),
    };
    let end = block[start..].find(&close).map(|end| start + end);
    match end {
        Some(end) => block[start..end].trim().to_owned(),
        None => String::new(),
    }
}

/// Visit regular files without following symbolic links, like the legacy `find`.
pub(crate) fn walk(base: &Path, visit: &mut dyn FnMut(&Path)) {
    let mut pending = vec![base.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_file() {
                visit(&entry.path());
            } else if file_type.is_dir() {
                pending.push(entry.path());
            }
        }
    }
}

/// The Java version the pom declares, mirroring the legacy property and
/// plugin fallback order.
pub(crate) fn detect_java_version_from_pom(base: &Path) -> Option<String> {
    let pom_text = fs::read_to_string(base.join("pom.xml")).ok()?;
    for tag in [
        "maven.compiler.release",
        "maven.compiler.target",
        "maven.compiler.source",
        "java.version",
    ] {
        if let Some(candidate) = normalize_java_version(&tag_value(&pom_text, tag)) {
            return Some(candidate);
        }
    }
    compiler_plugin_release(&pom_text)
        .as_deref()
        .and_then(normalize_java_version)
}

/// The `<release>/<target>/<source>` inside the compiler plugin block.
fn compiler_plugin_release(pom: &str) -> Option<String> {
    for block in pom
        .split("<plugin")
        .skip(1)
        .filter_map(|chunk| chunk.split("</plugin>").next().map(str::to_owned))
    {
        for tag in ["release", "target", "source"] {
            let value = tag_value(&block, tag);
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

/// The legacy java-major normalization: drop `1.` prefixes and patch parts.
fn normalize_java_version(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.starts_with("${") {
        return None;
    }
    let without_legacy = trimmed.strip_prefix("1.").unwrap_or(trimmed);
    let major = without_legacy.split('.').next()?;
    major.parse::<u32>().ok().map(|_| major.to_owned())
}

/// The legacy makevn_mvnd_status classification for one repository.
pub(crate) struct MvndStatus {
    pub(crate) preference: String,
    pub(crate) status: String,
    pub(crate) available: bool,
    pub(crate) executor: String,
    pub(crate) warning: String,
    pub(crate) pin: String,
}

/// Named tests and formatting always prefer an installed daemon.
pub(crate) fn mvnd_status(
    repo_root: &Path,
    base: &Path,
    config: &[crate::doctor_config::Assignment],
    supported: bool,
) -> MvndStatus {
    let preference = String::from("automatic");
    let executable = crate::doctor_detection::executable_on_path("mvnd");
    if !executable {
        return MvndStatus {
            warning: if supported {
                String::from("mvnd is unavailable on PATH. Install with sdk install mvnd or see https://github.com/apache/maven-mvnd#how-to-install-mvnd. Run mvnd --version and ensure mvnd is on the MakeVN process PATH.")
            } else {
                String::new()
            },
            pin: String::new(),
            preference,
            status: String::from("missing"),
            available: false,
            executor: String::from("maven"),
        };
    }
    let configured = value_from(config, "MAKEVN_CODE_TOOL_VERSIONS", "");
    let pin = maven_pin(repo_root, base, &configured);
    mvnd(true, "mvnd", preference, pin)
}

fn mvnd(available: bool, status: &str, preference: String, pin: String) -> MvndStatus {
    MvndStatus {
        available,
        executor: if status == "mvnd" {
            String::from("mvnd")
        } else {
            String::from("maven")
        },
        warning: String::new(),
        status: status.to_owned(),
        preference,
        pin,
    }
}

fn value_from(config: &[crate::doctor_config::Assignment], key: &str, empty: &str) -> String {
    config
        .iter()
        .find(|entry| entry.key == key)
        .map(|entry| entry.value.clone())
        .unwrap_or_else(|| empty.to_owned())
}

/// The legacy `makevn_maven_executable` selection: declared pin, wrapper,
/// then PATH `mvn` (name only, like the legacy default).
fn resolved_maven(repo_root: &Path, base: &Path, configured: &str, context: &str) -> String {
    let pinned = pinned_maven_executable(repo_root, base, configured, context);
    if !pinned.is_empty() {
        return pinned;
    }
    if is_executable_file(&base.join("mvnw")) || is_executable_file(&repo_root.join("mvnw")) {
        return String::from("mvnw");
    }
    String::from("mvn")
}

fn resolved_karate_maven(repo_root: &Path, karate_tool_versions: &str) -> String {
    match karate_base_path(repo_root) {
        Some(base) => resolved_maven(repo_root, &base, karate_tool_versions, "karate"),
        None => String::from("not detected"),
    }
}

fn karate_maven_diagnostic(repo_root: &Path, karate_tool_versions: &str) -> String {
    match karate_base_path(repo_root) {
        Some(base) => maven_diagnostic(repo_root, &base, karate_tool_versions, "karate", ""),
        None => String::from("not detected"),
    }
}

/// The legacy `makevn_maven_diagnostic` via a native `maven_inspection`
/// port: spawn the executable and summarize its declared constraints.
fn maven_diagnostic(
    repo_root: &Path,
    base: &Path,
    configured: &str,
    context: &str,
    java_home: &str,
) -> String {
    if !base.join("pom.xml").is_file() {
        return String::from("not detected");
    }
    let executable = resolved_maven(repo_root, base, configured, context);
    let home = if java_home.is_empty() {
        None
    } else {
        Some(java_home)
    };
    match describe_maven(&base.join("pom.xml"), &executable, base, home) {
        Ok(summary) => summary,
        Err(error) => format!("Maven version unresolved or incompatible: {error}"),
    }
}

/// The legacy `makevn_pinned_maven_executable` + `makevn_declared_maven_executable`.
fn pinned_maven_executable(
    repo_root: &Path,
    base: &Path,
    configured: &str,
    _context: &str,
) -> String {
    let declaration = maven_declaration(repo_root, base, configured);
    let Some((tool, version)) = declaration.split_once(' ') else {
        return String::new();
    };
    if version == "system" {
        return system_maven_executable().unwrap_or_default();
    }
    let installs = std::env::var_os("ASDF_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".asdf"))
        .join("installs")
        .join(tool)
        .join(version)
        .join("bin")
        .join("mvn");
    if is_executable_file(&installs) {
        installs.to_string_lossy().into_owned()
    } else {
        String::new()
    }
}

/// The legacy `makevn_maven_declaration` search order.
fn maven_declaration(repo_root: &Path, base: &Path, configured: &str) -> String {
    for file in [
        PathBuf::from(configured),
        base.join(".tool-versions"),
        repo_root.join(".tool-versions"),
    ]
    .into_iter()
    .filter(|file| !file.as_os_str().is_empty() && file.is_file())
    {
        if let Some(declaration) = tool_versions_maven_declaration(&file) {
            return declaration;
        }
    }
    String::new()
}

/// The legacy `makevn_system_maven_executable`: first PATH directory with a
/// real `mvn`, excluding the asdf shim directory.
fn system_maven_executable() -> Option<String> {
    let path = std::env::var_os("PATH")?
        .into_string()
        .ok()
        .unwrap_or_default();
    system_maven_from_path(&shims_directory(), &path)
}

fn shims_directory() -> PathBuf {
    let shims = std::env::var_os("ASDF_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".asdf"))
        .join("shims");
    fs::canonicalize(&shims).unwrap_or(shims)
}

/// The legacy PATH scan excluding the asdf shim directory.
fn system_maven_from_path(shims: &Path, path: &str) -> Option<String> {
    path.split(':').find_map(|directory| {
        fs::canonicalize(directory)
            .ok()
            .filter(|canonical| *canonical != shims)
            .filter(|canonical| is_executable_file(&canonical.join("mvn")))
            .map(|canonical| canonical.join("mvn").to_string_lossy().into_owned())
    })
}
fn karate_base_path(repo_root: &Path) -> Option<PathBuf> {
    [repo_root.join("e2e/karate"), repo_root.join("karate")]
        .into_iter()
        .find(|base| base.join("pom.xml").is_file())
}

fn persisted_profile(repo_root: &Path) -> String {
    let profile = repo_root.join(".makevn/profile.env");
    if profile.is_file() {
        profile.to_string_lossy().into_owned()
    } else {
        String::from("not generated")
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The legacy `maven_inspection.py inspect`: resolve the version, honor the
/// wrapper declaration, and enforce `requireMavenVersion` locally.
fn describe_maven(
    pom: &Path,
    executable: &str,
    base: &Path,
    java_home: Option<&str>,
) -> Result<String, String> {
    let requirements = maven_version_rules(pom, base);
    let selected = if Path::new(executable).is_absolute() {
        PathBuf::from(executable)
    } else {
        which_maven(executable).unwrap_or_else(|| base.join(executable))
    };
    let wrapper = selected.file_name().is_some_and(|name| name == "mvnw");
    let (version, source) = if wrapper {
        (
            wrapper_maven_version(&selected).map_err(unresolved_maven)?,
            String::from("wrapper declaration; runtime not probed"),
        )
    } else {
        (
            installed_maven_version(&selected, base, java_home).map_err(unresolved_maven)?,
            String::from("installed"),
        )
    };
    let required = if requirements.is_empty() {
        String::from("none detected locally")
    } else {
        requirements.join(" & ")
    };
    if requirements
        .iter()
        .any(|rule| !accepts_maven_version(rule, &version))
    {
        return Err(format!(
            "Maven {version} at {} does not satisfy requireMavenVersion: {required}. Install/select a compatible Maven using .tool-versions or the wrapper; do not bypass Enforcer.",
            selected.display()
        ));
    }
    let status = if requirements.is_empty() {
        "not constrained locally"
    } else {
        "compatible"
    };
    Ok(format!(
        "{version} ({source}); executable: {}; required: {required}; {status}",
        selected.display()
    ))
}

fn which_maven(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .into_string()
        .ok()?
        .split(':')
        .map(|directory| PathBuf::from(directory).join(name))
        .find(|candidate| is_executable_file(candidate))
}

/// The legacy `wrapper_version`: the distributionUrl version declaration.
fn wrapper_maven_version(wrapper: &Path) -> Result<String, String> {
    let properties = wrapper
        .parent()
        .unwrap_or(Path::new("."))
        .join(".mvn/wrapper/maven-wrapper.properties");
    let text = fs::read_to_string(&properties).map_err(|_| {
        String::from("Cannot determine the wrapper Maven version from distributionUrl")
    })?;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "distributionUrl" {
            continue;
        }
        if let Some(version) = wrapper_url_version(value.trim()) {
            return Ok(version);
        }
    }
    Err(String::from(
        "Cannot determine the wrapper Maven version from distributionUrl",
    ))
}

fn wrapper_url_version(value: &str) -> Option<String> {
    let marker = "apache-maven-";
    let start = value.find(marker)? + marker.len();
    let tail = &value[start..];
    let end = tail
        .find(|character: char| !character.is_ascii_digit() && character != '.')
        .unwrap_or(tail.len());
    let version = &tail[..end];
    (!version.is_empty() && version.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .then(|| version.to_owned())
}

/// The legacy `installed_version`: run `<mvn> --version` with a 20s timeout.
fn installed_maven_version(
    executable: &Path,
    cwd: &Path,
    java_home: Option<&str>,
) -> Result<String, String> {
    let mut command = std::process::Command::new(executable);
    command.arg("--version").current_dir(cwd);
    if let Some(home) = java_home {
        let home_path = PathBuf::from(home);
        let mut paths = vec![home_path.join("bin")];
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        command.env("JAVA_HOME", home);
        command.env("PATH", std::env::join_paths(paths).unwrap_or_default());
    }
    let output = command
        .output()
        .map_err(|error| format!("failed to run {}: {error}", executable.display()))?;
    let text = strip_ansi(&String::from_utf8_lossy(&output.stdout));
    let version = text
        .lines()
        .find_map(|line| line.strip_prefix("Apache Maven "))
        .map(|rest| {
            rest.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned()
        });
    if !output.status.success() || version.as_deref().is_none_or(str::is_empty) {
        return Err(String::from(
            "Cannot determine a stable Maven version from the selected executable",
        ));
    }
    Ok(version.unwrap())
}

fn strip_ansi(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\x1b' && characters.peek() == Some(&'[') {
            characters.next();
            while let Some(next) = characters.next() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            clean.push(character);
        }
    }
    clean
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .ok()
            .filter(|metadata| metadata.is_file())
            .is_some_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// The repository maven pin: a `.tool-versions` maven line or the wrapper,
/// mirroring `makevn_maven_declaration` plus the mvnw fallback.
fn maven_pin(repo_root: &Path, base: &Path, configured: &str) -> String {
    for file in [
        PathBuf::from(configured),
        base.join(".tool-versions"),
        repo_root.join(".tool-versions"),
    ]
    .into_iter()
    .filter(|file| !file.as_os_str().is_empty())
    {
        if let Some(declaration) = tool_versions_maven_declaration(&file) {
            return declaration;
        }
    }
    if repo_root.join("mvnw").is_file() || base.join("mvnw").is_file() {
        return String::from("Maven Wrapper (mvnw)");
    }
    String::new()
}

fn tool_versions_maven_declaration(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    for line in text.lines() {
        let Some((tool, version)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if tool == "maven" || tool == "ivm-maven" {
            return Some(format!("{tool} {version}", version = version.trim()));
        }
    }
    None
}

/// The `requireMavenVersion` values across the reactor, mirroring
/// `enforcer.reactor_rules(rule_name='requireMavenVersion')`: the root plus
/// literal unconditional modules.
fn maven_version_rules(pom: &Path, base: &Path) -> Vec<String> {
    let mut values: Vec<String> = Vec::new();
    let mut texts = vec![(pom.to_path_buf(), fs::read_to_string(pom).ok())];
    let mut seen: Vec<PathBuf> = Vec::new();
    while let Some((current, text)) = texts.pop() {
        let canonical = fs::canonicalize(&current).unwrap_or_else(|_| current.clone());
        if seen.contains(&canonical) {
            continue;
        }
        seen.push(canonical);
        let Some(text) = text else {
            continue;
        };
        let Some(document) = read_pom_document(&text) else {
            continue;
        };
        crate::doctor_impact::collect_enforcer_rules(&document, "requireMavenVersion", &mut values);
        let modules = crate::doctor_impact::literal_module_poms(&document, &current, base);
        for module in modules {
            let text = fs::read_to_string(&module).ok();
            texts.push((module, text));
        }
    }
    values
}

fn unresolved_maven(error: String) -> String {
    format!("Maven version unresolved or incompatible: {error}")
}

fn read_pom_document(text: &str) -> Option<roxmltree::Document<'_>> {
    roxmltree::Document::parse(text).ok()
}
/// Whether an Enforcer interval accepts a Maven version.
fn accepts_maven_version(rule: &str, version: &str) -> bool {
    crate::jdk_engine::RuleValue::parse(rule)
        .map(|parsed| parsed.accepts_maven(version))
        .unwrap_or(false)
}

#[cfg(test)]
#[path = "doctor_profile_test.rs"]
mod tests;
