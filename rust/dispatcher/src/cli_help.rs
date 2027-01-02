pub(super) fn command_help(
    command: &str,
) -> Option<(&'static str, &'static str, &'static [&'static str])> {
    match command {
        "agent install" => Some(("makevn agent install <opencode|codex> [--scope global|project]", "Register MCP and six workflow skills for an agent client.", &["--scope global|project  Select configuration and skills scope"])),
        "agent status" => Some(("makevn agent status <opencode|codex> --scope global|project", "Inspect agent registration without changes.", &["--scope global|project  Required configuration and skills scope"])),
        "agent upgrade" => Some(("makevn agent upgrade [--scope global|project]", "Upgrade existing MCP and workflow skill integration, preferring project scope.", &["--scope global|project  Override detected scope"])),
        "profile refresh" => Some(("makevn [--repo PATH] profile refresh", "Refresh detected repository profile information.", &[])),
        "jdk current" => Some(("makevn [--repo PATH] jdk current", "Show the selected JDK installation.", &[])),
        "jdk list" => Some(("makevn [--repo PATH] jdk list", "List discovered JDK installations.", &[])),
        "crap install-analyzer" => Some(("makevn [--repo PATH] crap install-analyzer", "Download and verify the pinned crap4java release.", &[])),
        "execution-logs" => Some(("makevn execution-logs ID [--step N] [--tail N] [--contains TEXT] [--stream NAME] [--paginate] [--cursor TOKEN]", "Read captured logs from a recorded MCP execution as JSON.", &[])),
        "execution-cleanup" => Some(("makevn execution-cleanup [--retention-days DAYS] [--dry-run]", "Remove expired execution records and owned logs. Outputs JSON counts and candidate paths.", &["--retention-days DAYS  Retention period (MAKEVN_RETENTION_DAYS or 3 days)", "--dry-run  List candidates without deleting files"])),
        "help" => Some(("makevn help", "Print the full makevn help.", &[])),
        "capabilities" => Some(("makevn capabilities [--json]", "List installed operations, typed options and execution effects as JSON.", &[])),
        "agent" => Some(("makevn agent <install|status> <opencode|codex> [--scope global|project] | makevn agent upgrade [--scope global|project]", "Register MCP and six workflow skills, upgrade the existing integration (project before global), or inspect registration without changes. Installation does not prove a running client loaded a skill.", &["--scope global|project  Select configuration and skills scope; status requires it."])),
        "doctor" => Some(("makevn [--repo PATH] doctor [--compact] [--reset-config | --compose-env-file PATH | --compose-ports JSON]", "Inspect repository setup and makevn configuration.", &["--compact  Print brief, noninteractive setup advice", "--compose-env-file PATH  Select the shared Compose environment file (empty restores discovery)", "--compose-ports JSON  Validate and save proposed Compose host ports", "--reset-config  Back up settings and ask setup questions again (interactive CLI only)"])),
        "init" => Some(("makevn [--repo PATH] init [--dry-run] [--force]", "Initialize .makevn configuration for the repository.", &["--dry-run  Show what would change without writing files", "--force    Refresh existing generated files"])),
        "uninstall" => Some(("makevn [--repo PATH] uninstall [--dry-run]", "Remove makevn local repository state.", &["--dry-run  Show what would be removed"])),
        "refresh" => Some(("makevn [--repo PATH] refresh [--dry-run]", "Refresh initialization while preserving user configuration.", &["--dry-run  Show what would change without writing files"])),
        "profile" => Some(("makevn [--repo PATH] profile refresh", "Refresh detected repository profile information.", &[])),
        "compile" => maven_command_help("compile", "Compile project sources.", false),
        "test-compile" => maven_command_help("test-compile", "Compile project tests.", false),
        "compile-tests" => maven_command_help("compile-tests", "Compile project tests.", false),
        "validate" => maven_command_help("validate", "Validate the Maven project model.", false),
        "release-prepare-dry-run" => Some(("makevn [--repo PATH] [--compact] release-prepare-dry-run", "Simulate Maven release preparation in an isolated Git checkout.", &[])),
        "package" => maven_command_help("package", "Package the project without running tests.", false),
        "build" => maven_command_help("build", "Run the full Maven build.", false),
        "clean" => maven_command_help("clean", "Archive manifest-owned legacy focused JaCoCo HTML and clean Maven build output.", true),
        "test" => Some(("makevn [--repo PATH] [--compact] test [--tail] [--name TEST]... [--fast] [--mvnd] [-- EXTRA_MAVEN_ARGS...]", "Run tests with optional filtering.", &["--tail                              Start in interactive log tail mode", "--compact                           Use compact non-interactive output", "--name TEST                         Class or package.Class, optional #method, or comma-separated names", "--fast                              Skip compilation when sources have not changed"])),
        "verify-ut" => maven_command_help("verify-ut", "Run unit-test-only verification.", false),
        "verify-ut-coverage" => maven_command_help("verify-ut-coverage", "Run unit-test-only verification with coverage.", false),
        "verify-it" => maven_command_help("verify-it", "Run integration-test-only verification.", false),
        "verify-it-coverage" => maven_command_help("verify-it-coverage", "Run integration-test-only verification with coverage.", false),
        "verify" => maven_command_help("verify", "Run full combined verification.", false),
        "test-impact-preview" => Some(("makevn [--repo PATH] test-impact-preview [--graph [--focus CLASS [--depth N] [--limit N] [--all]]]", "Preview static dependencies without writes, Maven or tests.", &["--graph  Show the impact graph", "--focus CLASS  Explore a class in the graph"])),
        "test-impact-init" => Some(("makevn [--repo PATH] test-impact-init [--isolated]", "Create a static map without Maven/tests; normal executions add runtime observations. Use --isolated explicitly for complete-suite verification and isolated replays.", &["--isolated  Explicit expensive full-suite and isolated-class capture"])),
        "verify-changes-preview" => Some(("makevn [--repo PATH] verify-changes-preview [--diagram] [--explain] [--base REF] [--focused|--exhaustive|--changed-tests] [--record-test-impact] [--defer-global-coverage]", "Preview changed-code scope without Maven; focused by default. For user-requested faster local feedback, explain --focused limitations and use the same mode in preview and execution. A large preparation reactor does not mean its test suites run.", &["--diagram  Write a compact Markdown/Mermaid scope summary for a PR", "--explain  Include selection reasons", "--base REF  Explicit local comparison reference; no fetch or PR lookup", "--focused  Preview focused owner suites and selected tests (default)", "--exhaustive  Preview exhaustive changed-code verification", "--changed-tests  Preview only changed Java test classes", "--defer-global-coverage  Explicitly defer property-based JaCoCo failures; changed-code metrics and full CI gates remain separate", "--record-test-impact  Preview full-suite and isolated per-test capture (expensive, JDK 17+, single module)"])),
        "verify-changes" => maven_command_help("verify-changes", "Verify changed-code scope; focused by default, --exhaustive is explicit. --focused packages without UT/IT then verifies complete selected module/dependency suites together with -am in multimodule reactors; single-module projects retain selected tests or full owner suites; not a full integration/coverage gate. Use the same mode as preview and report its scope.", false),
        "coverage" => Some(("makevn [--repo PATH] coverage [--threshold PCT]", "Check the latest aggregate coverage report.", &["--threshold  Required coverage percentage"])),
        "jacoco-inspect" => Some(("makevn [--repo PATH] jacoco-inspect [--base REF [--jacoco-xml PATH]]", "Inspect the effective JaCoCo model using Maven; no tests run.", &[])),
        "coverage-changes" => Some(("makevn [--repo PATH] coverage-changes [--base REF] [--threshold PCT] [--overall-threshold PCT] [--verbose]", "Check incremental and per-module coverage.", &["--base REF           Explicit local comparison reference; reuse the verification base", "--threshold          Per-module coverage percentage", "--overall-threshold  Overall coverage percentage", "--verbose            Print detailed coverage output"])),
        "crap" => Some(("makevn [--repo PATH] crap [install-analyzer] [--jacoco-xml PATH] [--threshold SCORE] [--max-warnings COUNT]", "Calculate Java CRAP metrics from existing JaCoCo XML coverage.", &["install-analyzer  Download and verify the pinned crap4java release", "--jacoco-xml      Use a specific existing JaCoCo XML report", "--threshold       CRAP score warning threshold (default: 8)", "--max-warnings    Fail when the warning count exceeds this ratchet"])),
        "crap-changes" => Some(("makevn [--repo PATH] crap-changes [--base REF]", "Show CRAP for changed production Java methods using existing JaCoCo coverage.", &["--base  Override the detected base branch/ref"])),
        "pr-verify" => maven_command_help("pr-verify", "Run a local PR-style verification flow.", false),
        "format" => Some(("makevn [--repo PATH] [--compact] format [--tail] [--module MODULES] [--apply] [--mvnd] [-- EXTRA_MAVEN_ARGS...]", "Check or apply code formatting.", &["--tail     Start in interactive log tail mode", "--compact  Use compact non-interactive output", "--apply    Apply formatting changes", "--module   Comma-separated Maven reactor selectors", "--mvnd     Automatically selected when installed"])),
        "checkstyle" => Some(("makevn [--repo PATH] [--compact] checkstyle [--tail] [--module MODULE] [--verbose] [-- EXTRA_MAVEN_ARGS...]", "Run Checkstyle code style checks.", &["--tail     Start in interactive log tail mode", "--compact  Use compact non-interactive output", "--module   Maven module to check", "--verbose  Print detailed output"])),
        "docker-up" => Some(("makevn [--repo PATH] docker-up [--tail] [--recreate-service NAME]", "Start boot services or recreate a single Compose service while preserving volumes.", &["--recreate-service NAME  Recreate the selected service without its dependencies"])),
        "docker-down" => tail_command_help("docker-down", "Stop boot Docker services while preserving volumes."),
        "docker-reset" => Some(("makevn [--repo PATH] docker-reset [--tail]", "Delete the selected boot Compose volumes and restart its services. Requires explicit reset authorization; never prunes global volumes.", &["--tail  Start in interactive log tail mode"])),
        "docker-ps" => tail_command_help("docker-ps", "List Docker containers; --compose-file none selects engine-wide diagnostics without Compose, not readiness or repository ownership."),
        "docker-logs" => Some(("makevn [--repo PATH] docker-logs [--compose boot|karate] [--service NAME]... [--tail N] [--since TIME] [--contains TEXT] [--json]", "Read logs from selected Compose services, including stopped replicas. Defaults to boot and 100 lines per container (1..1000).", &["--compose boot|karate  Select stack", "--service NAME  Repeat to select services", "--tail N  Lines per container, 1..1000", "--json  Emit a structured log snapshot"])),
        "docker-stats" => tail_command_help("docker-stats", "Show Docker CPU and memory stats."),
        "docker-ps-required" => Some(("makevn [--repo PATH] docker-ps-required [--tail] [--compose boot|karate] [--wait-seconds N]", "Validate required Docker services are running and healthy.", &["--tail          Start in interactive log tail mode", "--compose       Compose profile: boot or karate", "--compose-file PATH|none  Override Compose for this execution only", "--wait-seconds  Seconds to wait for services"])),
        "karate-docker-up" => Some(("makevn [--repo PATH] karate-docker-up [--tail] [--recreate-service NAME]", "Start Karate services or recreate a single Compose service while preserving volumes.", &["--recreate-service NAME  Recreate the selected service without its dependencies"])),
        "karate-docker-down" => tail_command_help("karate-docker-down", "Stop Karate E2E Docker services while preserving volumes."),
        "karate-docker-reset" => Some(("makevn [--repo PATH] karate-docker-reset [--tail] [--wait-seconds N]", "Delete the selected Karate E2E Compose volumes and restart its services. Requires explicit reset authorization; never prunes global volumes.", &["--tail  Start in interactive log tail mode", "--wait-seconds N  Check required services after the reset"])),
        "karate-test" => Some(("makevn [--repo PATH] karate-test [--tail] [--tag TAG] [-- EXTRA_MAVEN_ARGS...] | karate-test --list-tags | karate-test --changed-tags", "Run Karate tests or list feature tags.", &["--tail  Start in interactive log tail mode", "--tag   Karate tag filter", "--list-tags  List literal tags without running tests", "--changed-tags  List tags of features changed against the comparison base"])),
        "karate-all" => Some(("makevn [--repo PATH] karate-all [--tail] [--retry] [--tag TAG] [--app-timezone ZONE] [-- EXTRA_MAVEN_ARGS...]", "Run the Karate app and test lifecycle.", &["--tail  Start in interactive log tail mode", "--retry  Reuse the previous successful package and Compose stack if inputs are unchanged", "--tag   Karate tag filter", "--app-timezone ZONE  Managed application JVM time zone"])),
        "run-app" => Some(("makevn [--repo PATH] run-app [--tail]", "Run the detected application in the foreground.", &["--tail  Start in interactive application log tail mode"])),
        "run-app-bg" => Some(("makevn [--repo PATH] run-app-bg [--app-timezone ZONE]", "Run the detected application in the background.", &["--app-timezone ZONE  Managed application JVM time zone"])),
        "stop-app" => Some(("makevn [--repo PATH] stop-app", "Stop the background application started by makevn.", &[])),
        "run" => Some(("makevn [--repo PATH] run", "Run the repository-configured command.", &[])),
        "jdk" => Some(("makevn [--repo PATH] jdk current|list", "Show or list discovered JDK installations.", &[])),
        "mutation" => Some(("makevn [--repo PATH] [--compact] mutation [--tail] [--module MODULE] [--verbose]", "Run PIT mutation testing.", &["--tail     Start in interactive log tail mode", "--compact  Use compact non-interactive output", "--module   Maven module to test", "--verbose  Print detailed output"])),
        _ => None,
    }
}

pub(super) fn maven_command_help(
    command: &'static str,
    description: &'static str,
    clean_contract: bool,
) -> Option<(&'static str, &'static str, &'static [&'static str])> {
    let usages = [
        ("compile", "makevn [--repo PATH] [--compact] compile [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("test-compile", "makevn [--repo PATH] [--compact] test-compile [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("compile-tests", "makevn [--repo PATH] [--compact] compile-tests [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("validate", "makevn [--repo PATH] [--compact] validate [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("package", "makevn [--repo PATH] [--compact] package [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("build", "makevn [--repo PATH] [--compact] build [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("clean", "makevn [--repo PATH] [--compact] clean [--tail] [--clean-generated-contract-targets] [-- EXTRA_MAVEN_ARGS...]"),
        ("verify-ut", "makevn [--repo PATH] [--compact] verify-ut [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("verify-ut-coverage", "makevn [--repo PATH] [--compact] verify-ut-coverage [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("verify-it", "makevn [--repo PATH] [--compact] verify-it [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("verify-it-coverage", "makevn [--repo PATH] [--compact] verify-it-coverage [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("verify", "makevn [--repo PATH] [--compact] verify [--tail] [-- EXTRA_MAVEN_ARGS...]"),
        ("verify-changes", "makevn [--repo PATH] [--compact] verify-changes [--tail] [--base REF] [--focused|--exhaustive|--changed-tests] [--record-test-impact] [--defer-global-coverage] [-- EXTRA_MAVEN_ARGS...]"),
        ("pr-verify", "makevn [--repo PATH] [--compact] pr-verify [--tail] [-- EXTRA_MAVEN_ARGS...]"),
    ];
    let usage = usages.iter().find(|(name, _)| *name == command)?.1;
    let base_options = &[
        "--tail     Start in interactive log tail mode",
        "--compact  Use compact non-interactive output",
        "--          Forward remaining arguments to Maven",
    ];
    if matches!(command, "verify" | "verify-it" | "verify-it-coverage") {
        return Some((
            usage,
            description,
            &[
                "--compose-file PATH|none  Override boot Compose for this execution only",
                "--tail  Start in interactive log tail mode",
                "--compact  Use compact non-interactive output",
                "--  Forward remaining arguments to Maven",
            ],
        ));
    }
    if clean_contract {
        let options: &[&str] = &[
            "--tail                              Start in interactive log tail mode",
            "--compact                           Use compact non-interactive output",
            "--clean-generated-contract-targets  Remove stale generated sources after Maven clean",
            "--                                  Forward remaining arguments to Maven",
        ];
        Some((usage, description, options))
    } else {
        Some((usage, description, base_options))
    }
}

pub(super) fn tail_command_help(
    command: &'static str,
    description: &'static str,
) -> Option<(&'static str, &'static str, &'static [&'static str])> {
    let usage = [
        ("docker-up", "makevn [--repo PATH] docker-up [--tail]"),
        (
            "docker-down",
            "makevn [--repo PATH] docker-down [--tail] [--owned-only]",
        ),
        ("docker-ps", "makevn [--repo PATH] docker-ps [--tail]"),
        ("docker-stats", "makevn [--repo PATH] docker-stats [--tail]"),
        (
            "karate-docker-up",
            "makevn [--repo PATH] karate-docker-up [--tail]",
        ),
        (
            "karate-docker-down",
            "makevn [--repo PATH] karate-docker-down [--tail] [--owned-only]",
        ),
    ]
    .iter()
    .find(|(name, _)| *name == command)?
    .1;
    let options: &[&str] = match command {
        "docker-down" | "karate-docker-down" => &[
            "--tail  Start in interactive log tail mode",
            "--compose-file PATH|none  Override Compose for this execution only",
            "--owned-only  Remove only verified checkout containers, preserving volumes and networks",
        ],
        _ => &["--tail  Start in interactive log tail mode", "--compose-file PATH|none  Override Compose for this execution only"],
    };
    Some((usage, description, options))
}

use std::io::{self, IsTerminal};

const COMMANDS: &[&str] = &[
    "agent",
    "capabilities",
    "doctor",
    "init",
    "refresh",
    "uninstall",
    "profile",
    "compile",
    "test-compile",
    "compile-tests",
    "validate",
    "release-prepare-dry-run",
    "package",
    "build",
    "clean",
    "test",
    "verify-ut",
    "verify-ut-coverage",
    "verify-it",
    "verify-it-coverage",
    "verify",
    "test-impact-preview",
    "test-impact-init",
    "verify-changes-preview",
    "verify-changes",
    "coverage",
    "jacoco-inspect",
    "coverage-changes",
    "crap",
    "crap-changes",
    "pr-verify",
    "format",
    "checkstyle",
    "docker-up",
    "docker-down",
    "docker-reset",
    "docker-ps",
    "docker-stats",
    "docker-logs",
    "docker-ps-required",
    "karate-docker-up",
    "karate-docker-down",
    "karate-docker-reset",
    "karate-test",
    "karate-all",
    "run-app",
    "run-app-bg",
    "stop-app",
    "run",
    "jdk",
    "mutation",
    "execution-cleanup",
    "execution-logs",
    "help",
];
const GLOBAL_FLAGS: &[&str] = &[
    "--repo PATH  Select the repository root",
    "--compact  Use compact non-interactive output",
    "--tail  Start managed commands in interactive log tail mode",
    "-h, --help  Print help for this command",
    "--version  Print the MakeVN version",
];

pub(super) fn print_help(_with_header: bool) {
    print!("{}", render_root(color_enabled()));
}

pub(super) fn print_command_help(command: &str) {
    match render_command(command, color_enabled()) {
        Some(help) => print!("{help}"),
        None => super::exit_with_error(format!("Unknown command: {command}")),
    }
}

pub(super) fn print_mcp_help() {
    print!("{}", page(
        "Model Context Protocol server for MakeVN. Run without arguments from an MCP client; communication uses stdio.",
        "makevn-mcp",
        &[],
        &[],
        &["-h, --help  Print help", "--version  Print the MakeVN version"],
        color_enabled(),
    ));
}

fn color_enabled() -> bool {
    use std::env;
    io::stdout().is_terminal()
        && env::var_os("NO_COLOR").is_none()
        && env::var("TERM").as_deref() != Ok("dumb")
        && env::var("MAKEVN_AGENT_OUTPUT").as_deref() != Ok("1")
}

fn paint(text: &str, code: &str, color: bool) -> String {
    if color {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

fn syntax(text: &str, literal: &str, color: bool) -> String {
    text.split_inclusive(' ')
        .map(|part| {
            let token = part.trim_end();
            let code = if token.trim_start_matches('[').starts_with('-') {
                "38;5;155"
            } else if token.starts_with('<') || token.chars().any(|c| c.is_ascii_uppercase()) {
                "38;5;245"
            } else {
                literal
            };
            format!("{}{}", paint(token, code, color), &part[token.len()..])
        })
        .collect()
}

fn rows(output: &mut String, heading: &str, entries: &[&str], literal: &str, color: bool) {
    if entries.is_empty() {
        return;
    }
    output.push_str(&format!("\n{}\n", paint(heading, "1", color)));
    let mut entries: Vec<_> = entries
        .iter()
        .map(|entry| entry.split_once("  ").unwrap_or((entry, "")))
        .collect();
    entries.sort_by_key(|(name, _)| name.trim_start_matches('-'));
    let width = entries
        .iter()
        .map(|(name, _)| name.len())
        .max()
        .unwrap_or(0);
    for (name, description) in entries {
        output.push_str(&format!(
            "  {}{:padding$}  {}\n",
            syntax(name, literal, color),
            "",
            description.trim(),
            padding = width - name.len()
        ));
    }
}

fn page(
    description: &str,
    usage: &str,
    arguments: &[&str],
    flags: &[&str],
    globals: &[&str],
    color: bool,
) -> String {
    let mut output = format!(
        "{}\n  {description}\n\n{}\n  {}\n",
        paint("DESCRIPTION", "1", color),
        paint("USAGE", "1", color),
        syntax(usage, "38;5;147", color)
    );
    rows(&mut output, "ARGUMENTS", arguments, "38;5;245", color);
    rows(&mut output, "FLAGS", flags, "38;5;155", color);
    rows(&mut output, "GLOBAL FLAGS", globals, "38;5;155", color);
    output
}

fn render_root(color: bool) -> String {
    let commands: Vec<_> = COMMANDS
        .iter()
        .filter_map(|name| {
            let (_, description, _) = command_help(name)?;
            Some(format!(
                "{name}  {}",
                description.split(". ").next().unwrap_or(description)
            ))
        })
        .collect();
    let commands: Vec<_> = commands.iter().map(String::as_str).collect();
    let mut output = page(
        "Terminal-first workflows for Java Maven repositories.",
        "makevn [GLOBAL FLAGS] <COMMAND> [FLAGS]",
        &[],
        &[],
        GLOBAL_FLAGS,
        color,
    );
    rows(&mut output, "COMMANDS", &commands, "38;5;147", color);
    output.push_str("\nRun makevn <command> --help for command usage and flags.\n");
    output
}

fn render_command(command: &str, color: bool) -> Option<String> {
    let (usage, description, flags) = command_help(command)?;
    let mut flags: Vec<_> = flags
        .iter()
        .copied()
        .filter(|flag| !flag.starts_with("--compact ") && !flag.starts_with("--tail "))
        .collect();
    if crate::run_options::maven_command(command) {
        flags.extend([
            "--offline  Run Maven offline using dependencies available in the selected local repository",
            "--local-repository MODE  Use Maven's default, a worktree cache, or an isolated repository (default, worktree, isolated)",
            "--local-containers BOOL  Override the local-container preference for this run",
        ]);
    }
    if crate::run_options::managed_it_command(command) {
        flags.push("--managed-it  Manage integration test services and clean up resources started for this run");
    }
    if matches!(command, "test" | "verify-changes") {
        flags.push("--compose-file PATH  Override the selected boot Compose file for this run (absolute path or none)");
    }
    if command == "verify-changes" {
        flags.extend([
            "--base REF  Explicit local comparison reference; use the same base in preview and metrics",
            "--focused  Verify owner suites and selected tests (default)",
            "--exhaustive  Run exhaustive changed-code verification",
            "--defer-global-coverage  Explicitly defer property-based JaCoCo failures, retaining instrumentation and warnings; requires focused mode without capture",
            "--record-test-impact  Capture an expensive reusable baseline: full suite plus isolated verification per test class (JDK 17+, single module)",
        ]);
    }
    let children = subcommands(command);
    let globals = global_flags(command);
    let arguments: &[&str] = if matches!(command, "agent install" | "agent status") {
        &["<CLIENT>  Agent client: opencode or codex"]
    } else {
        &[]
    };
    let mut output = page(description, usage, arguments, &flags, globals, color);
    rows(&mut output, "SUBCOMMANDS", children, "38;5;147", color);
    Some(output)
}

fn global_flags(command: &str) -> &[&str] {
    if command.starts_with("agent") || matches!(command, "execution-cleanup" | "execution-logs") {
        &GLOBAL_FLAGS[3..4]
    } else {
        &GLOBAL_FLAGS[..4]
    }
}

fn subcommands(command: &str) -> &[&str] {
    match command {
        "agent" => &[
            "install  Register MCP and workflow skills",
            "status  Inspect registration",
            "upgrade  Upgrade existing integration",
        ],
        "profile" => &["refresh  Refresh detected repository profile"],
        "jdk" => &["current  Show selected JDK", "list  List discovered JDKs"],
        "crap" => &["install-analyzer  Download and verify the pinned analyzer"],
        _ => &[],
    }
}

#[cfg(test)]
#[path = "cli_help_test.rs"]
mod tests;

pub(super) fn requested_command(args: &[std::ffi::OsString]) -> Result<Option<String>, String> {
    let args = help_words(args);
    let help_command = args.first().is_some_and(|arg| *arg == "help");
    let help_flag = args
        .last()
        .is_some_and(|arg| *arg == "--help" || *arg == "-h");
    if !help_command && !help_flag {
        return Ok(None);
    }
    let start = usize::from(help_command);
    let end = args.len() - usize::from(help_flag);
    resolve_help(&args[start..end], help_command)
}

fn help_words(args: &[std::ffi::OsString]) -> Vec<&str> {
    let mut words = Vec::new();
    let mut args = args.iter().filter_map(|arg| arg.to_str());
    while let Some(arg) = args.next() {
        match arg {
            "--repo" if words.is_empty() => {
                args.next();
            }
            "--compact" | "--tail" if words.is_empty() => {}
            "--" => return Vec::new(),
            "-h" | "--help" => {
                words.push(arg);
                break;
            }
            _ => words.push(arg),
        }
    }
    words
}

fn resolve_help(words: &[&str], explicit: bool) -> Result<Option<String>, String> {
    let Some(parent) = words.first() else {
        return Ok(None);
    };
    let nested = words.get(1).map(|child| format!("{parent} {child}"));
    let command = nested
        .filter(|name| command_help(name).is_some())
        .unwrap_or_else(|| (*parent).to_owned());
    if command_help(&command).is_none() || (explicit && words.join(" ") != command) {
        return Err(format!("Unknown command: {}", words.join(" ")));
    }
    Ok(Some(command))
}
