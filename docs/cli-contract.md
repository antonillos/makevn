# CLI Contract

## Purpose

This document freezes the intended public CLI contract for `makevn` as the project moves from a shell-first CLI entrypoint to a Rust frontend with a shell execution backend.

It serves two goals:

- preserve a stable command surface for humans, advanced developers, and AI agents
- make future implementation changes explicit instead of accidental

## Status

This contract is a mix of:

- current behavior that already exists in the shell implementation
- target behavior that the Rust frontend should implement while preserving the public command model

Current implemented frontend-owned behavior already includes:

- `--version`
- global `--help`
- `help`
- public command validation for the known command surface
- repo-path normalization before backend invocation
- dispatch through the internal `libexec/makevn/backend.sh` entrypoint
- interactive loader rendering for supported run commands
- interactive command header and log-path header rendering for supported run commands

Current repository-aware commands already verified through the Rust frontend include:

- `doctor`
- `compile`
- `build`

Target-state items in this document include:

- `--json` on every public command
- `--no-color` as a frontend-owned global flag
- `--tail` as an optional frontend-owned log-following mode

## Scope

This contract applies to the installed `makevn` binary on:

- `macOS`
- `Linux`
- `Windows` through WSL

It does not define native `Windows` support outside WSL.

## Public Entry Point

The public entry point is:

```bash
makevn
```

The installed binary is the canonical interface for:

- humans
- AI agents

The AI skill is guidance, not a required runtime dependency.

## Global Syntax

The frontend should preserve this global shape:

```bash
makevn [GLOBAL_OPTIONS] COMMAND [COMMAND_OPTIONS] COMMAND [COMMAND_OPTIONS] ...
```

Compatibility sugar that is still accepted:

```bash
makevn COMMAND [COMMAND_OPTIONS] COMMAND [COMMAND_OPTIONS] ... [GLOBAL_OPTIONS]
```

Global options:

- `--repo PATH`
- `--help`, `-h`
- `--version`
- `--json`
- `--no-color`
- `--tail`

Global option rules:

- `--repo` selects the repository root to operate on
- `--help` prints help and exits `0`
- `--version` prints the CLI version and exits `0`
- `--json` switches output to structured machine-readable output
- `--no-color` disables ANSI color in human-oriented output
- `--tail` enables optional colorized log following for supported long-running commands
- when `--tail` is used as a global option, it applies to every managed-log command in the chain
- command-local options remain attached to the command they follow
- `--` remains command-local and ends command chaining for the rest of that command's delegated arguments

## Public Commands

### Agent Integration

```bash
makevn agent install <opencode|codex> [--scope global|project]
makevn agent status <opencode|codex> --scope global|project
```

This frontend-owned command installs or updates the global `makevn` MCP entry
in OpenCode without requiring a Maven repository.

### Repository Analysis And Integration

```bash
makevn doctor
makevn init [--dry-run] [--force]
makevn refresh [--dry-run]
makevn uninstall [--dry-run]
makevn profile refresh
```

### Maven-Oriented Commands

These commands accept extra Maven arguments after `--`:

```bash
makevn compile [-- EXTRA_MAVEN_ARGS...]
makevn test-compile [-- EXTRA_MAVEN_ARGS...]
makevn compile-tests [-- EXTRA_MAVEN_ARGS...]
makevn validate [-- EXTRA_MAVEN_ARGS...]
makevn package [-- EXTRA_MAVEN_ARGS...]
makevn build [-- EXTRA_MAVEN_ARGS...]
makevn clean [--clean-generated-contract-targets] [-- EXTRA_MAVEN_ARGS...]
makevn verify-ut [-- EXTRA_MAVEN_ARGS...]
makevn verify-ut-coverage [-- EXTRA_MAVEN_ARGS...]
makevn verify-it [-- EXTRA_MAVEN_ARGS...]
makevn verify-it-coverage [-- EXTRA_MAVEN_ARGS...]
makevn verify [-- EXTRA_MAVEN_ARGS...]
makevn verify-changes-preview [--base REF] [--explain] [--diagram]
makevn verify-changes [--base REF] [-- EXTRA_MAVEN_ARGS...]
makevn pr-verify [-- EXTRA_MAVEN_ARGS...]
```

`verify-changes-preview --diagram` exports a compact PR-ready Markdown/Mermaid
summary to `.makevn/reports/verify-changes/impact.md`. MCP `diagram: true` returns
the Markdown in `untrustedData.diagram` without writing an artifact. See
[PR scope diagrams](precise-test-selection.md#embed-the-planned-scope-in-a-pr).

### Changed-code comparison base

`verify-changes-preview`, `verify-changes`, `coverage-changes`, and `crap-changes`
accept `--base REF`. The reference must resolve locally to a commit with exactly
one merge base with HEAD. Invalid references, revision ranges, unrelated or
insufficient history, and multiple merge bases fail before planning or metrics.
No branch checkout, fetch, or PR lookup is performed.

An explicit base overrides offline parent inference, including detached worktrees
and checkouts named main, develop, or master. Without it, named long-lived branches
retain the existing HEAD/local-changes behavior. Other checkouts rank main,
develop, master, and release candidates by first-parent distance and ancestry.
Equally ranked candidates with different merge-base commits require an explicit
base; aliases and independently advanced tips sharing a merge base do not.
The heuristic describes ancestry, not a PR destination. Remote HEAD is not a PR
base signal. An agent with an authorized PR context should pass the locally
available destination reference explicitly; automatic PR-context resolution is
reserved for a future integration contract.

Use the same base in preview, verification and metrics:

```bash
makevn verify-changes-preview --base origin/develop
makevn verify-changes --base origin/develop
makevn coverage-changes --base origin/develop
makevn crap-changes --base origin/develop
```

The output includes the base source and comparison merge-base commit. Execution
replans from current inputs, so a moved reference is reflected in the new scope.
This preserves first-parent replay semantics (including merge-resolution changes),
committed and local changes, and the existing supported untracked inputs;
it does not redefine scope as a plain three-dot Git diff. `--base` neither enables
exhaustive mode nor relaxes unknown-impact safety checks.

Focused evidence records the reference, resolved tip, merge base, and source;
the verification summary exposes these as comparison metadata. Metric commands
reject a requested merge base that differs from the successful verification.
Aliases and tip advances with the same merge base reuse the successful snapshot;
source/config freshness checks still apply. Metrics never rerun tests to repair
incompatible evidence. Full verification and CI gates remain separate.

### Karate Commands

These commands are optional and require a detected Karate Maven project (`e2e/karate/pom.xml` or `karate/pom.xml`):

```bash
makevn karate-docker-up [--tail]
makevn karate-docker-down [--tail]
makevn karate-docker-reset [--tail]
makevn karate-test [--tag TAG] [-- EXTRA_MAVEN_ARGS...]
makevn karate-test --list-tags
makevn karate-test --changed-tags
makevn karate-all [--tag TAG] [-- EXTRA_MAVEN_ARGS...]
makevn run-app
makevn run-app-bg
makevn stop-app
```

`karate-docker-up` starts the detected E2E services while preserving volumes. Check readiness separately with `docker-ps-required --compose karate`. Karate up/down/reset include a sibling `docker-compose.override.yml` when present and honor `PROFILE`. Only `karate-docker-reset` removes the selected Compose project volumes before restarting; up/down never prune volumes. `karate-test --tag @tag` maps to Karate's tag filtering.

`karate-test --list-tags` lists up to 100 distinct literal tags from feature
files in the detected Karate project. It runs without Maven, Docker, or an
application. MCP exposes the same inventory through `karate_test` with
`list-tags: true`. Use a matching tag for a targeted run or omit the filter to
run the full suite.

`karate-test --changed-tags` lists the tags defined in Karate features added,
updated or renamed since the detected merge base, including staged edits,
unstaged edits and untracked features that Git does not ignore. Use the result
to find candidate tags and verify their scope before running tests. It runs
without Maven, Docker or an application. MCP exposes it through `karate_test`
with `changed-tags: true`. When the comparison base is `HEAD`, only uncommitted
features count as changed.

After packaging, `karate-all` can warn about a missing or older local Maven
JAR for a directly declared SNAPSHOT dependency with the same coordinates as a
conventional reactor output. This timestamp check is advisory. Custom Maven
settings flags or local repository overrides can make the check unavailable.

Use `makevn docker-up --recreate-service mock` for boot Compose or
`makevn karate-docker-up --recreate-service mock` for Karate Compose to reload a
mock that reads fixtures at startup. In MCP, set `recreate-service: "mock"` on
the corresponding up tool. The value is one Compose service name. MakeVN
recreates its replicas, preserves volumes and leaves dependencies running.

`run-app-bg` starts the built application jar, records its PID under `.makevn/app/`, waits for the configured or detected application health URL, and returns so it can be chained before `karate-test`. `stop-app` validates the recorded jar before stopping the process. `karate-all` composes `karate-docker-up`, `package` unless `SKIP_PACKAGE=true`, `run-app-bg`, `karate-test`, and `stop-app`.

After a test failure, `karate-all --retry` reuses a previous successful package
and the existing Compose stack when build and Compose inputs are unchanged and
the packaged artifacts are still present. It checks the required services again
and starts and verifies a fresh application before testing. MCP uses `retry: true`.

For an authorized `karate-docker-reset`, provide `--wait-seconds N` to check required
services after restart. A failed readiness probe after an applied reset returns a
nonzero exit code. MCP reports `untrustedData.resetReadiness` so clients can retry
readiness separately.

### Coverage Analysis Commands

```bash
makevn coverage [--threshold PCT]
makevn coverage-changes [--base REF] [--threshold PCT] [--overall-threshold PCT] [--verbose]
makevn jacoco-inspect [--base REF [--jacoco-xml PATH]]
makevn crap [--jacoco-xml PATH] [--threshold SCORE] [--max-warnings COUNT]
makevn crap-changes [--base REF]
makevn crap install-analyzer
```

`coverage` checks the latest aggregate JaCoCo CSV report against the configured repository threshold. It requires a prior coverage-producing command such as `verify`, `verify-ut-coverage`, or `verify-it-coverage`.

`coverage-changes` requires an existing JaCoCo aggregate report. If the aggregate module has already been built but the HTML report is missing, the backend may run `jacoco:report-aggregate` for the detected aggregate module before analysis. The command compares changed Java production code against the detected parent branch and uses the internal coverage runtime packaged under `libexec/makevn/`. It reports line-level incremental coverage, changed-code coverage grouped by JaCoCo module, top offending changed classes, and overall project coverage. `--threshold` applies to incremental coverage and changed-module instruction coverage, `--overall-threshold` applies to the aggregate JaCoCo CSV gate, and `--verbose` includes per-class detail plus ignored class paths.

The `verify-ut-coverage` and `verify-it-coverage` commands now fail when Maven
returns success but no JaCoCo XML report was generated. Passing
`-Djacoco.skip=false` only enables a configured JaCoCo plugin; it cannot create
coverage when the repository has no JaCoCo plugin or coverage profile.

`crap` analyzes Java only and never generates coverage or runs tests. Run
`verify-ut-coverage` or `verify-it-coverage` first. It prefers an aggregate
JaCoCo XML report and otherwise analyzes every detected module-local XML,
merging the results under `.makevn/reports/crap/`. When JaCoCo XML is absent,
it reads method counters and complexity from an existing JaCoCo HTML report;
JaCoCo CSV is also detected for diagnostics, but its class-level totals are not
sufficient to calculate method CRAP. If neither XML nor usable HTML exists, the
error lists the coverage artifacts found and explains what is missing. The
default finding threshold is CRAP `> 8`. Without
`--max-warnings` it is report-only; with a maximum it exits `1` when the gate is
exceeded. Configuration, analyzer, and coverage errors exit `2`.

`crap-changes` uses the same existing JaCoCo XML or HTML data, but reports only
production Java methods whose source ranges overlap changes since the merge base
of the detected parent branch (or `--base REF`). Committed, staged, unstaged, and
new untracked files are included. It does not run tests and does not change the
full-repository behavior of `crap`. Reports are written to
`.makevn/reports/crap-changes/` (JSON, Markdown, SARIF, summary, and raw analyzer
outputs). Unchanged methods without JaCoCo coverage do not block the report;
changed methods without coverage fail with their source location and whether
their class is absent from XML or their method could not be matched. A changed
source absent from analyzer output also fails as stale/uncompiled coverage.

For a coverage or CRAP diagnostic involving a changed class, pass the same
comparison base and existing XML report to `makevn jacoco-inspect --base REF
--jacoco-xml PATH`. The result compares classes in identifiable report modules
with configured agent and aggregate report exclusions. It identifies a present
class, a missing class that matches a configured report exclusion, an absence
without a known report exclusion, or inconclusive evidence. A configured agent
exclusion is listed separately because it can affect instrumentation even when
the class appears in the report. This diagnostic leaves gate results intact.

The XML analyzer is resolved from the `MAKEVN_CRAP4JAVA_JAR` environment variable,
then the setting with the same name in `.makevn/config`, then the managed
user cache. The internal HTML reader does not require crap4java.
`makevn crap install-analyzer` is the only operation that downloads
the pinned `antonillos/crap4java` v0.1.0 artifact, and verifies its SHA-256 before
installing it.

`verify-changes-preview` computes and prints the affected modules, classes, tests, and selected verification strategy without running Maven. It writes a short-lived preflight snapshot under `.makevn/` so an immediate follow-up `verify-changes` call can reuse the same affected-scope calculation.

`verify-changes` owns its repository-aware command construction in the backend and keeps an internal compatibility runtime script packaged at `libexec/makevn/compat/verify_changes.sh` for parity and future consolidation. It must not call or depend on a target repository's `scripts/make/*` files.

Use `--changed-tests` on both preview and execution for early feedback from
conventionally named changed Java UT and IT classes. MCP exposes the same mode
as `changed-tests: true`. The stage compiles and tests in a single Maven reactor,
checks fresh Surefire or Failsafe evidence for each selected class, and skips
when no supported changed tests are found. Full verification and coverage
checks remain separate.

These commands may also be chained sequentially in one invocation:

```bash
makevn clean verify-it
makevn --tail clean verify-it
makevn clean --tail verify-it
makevn clean verify-it --tail
```

Chaining rules:

- commands run sequentially in the order written
- execution stops at the first non-zero exit code
- command-local options apply only to the command they follow
- trailing global options apply to the whole chain as compatibility sugar

Verification intent:

- `verify-ut` is the unit-test-only verification path
- `verify-it` is the integration-test-only verification path
- `verify` is the combined verification path and should run both suites according to the repository workflow
- `verify` should reject UT/IT skip flags such as `-DskipUTs`, `-DskipITs`, and `-Dskip.unit.tests=true` because those belong to the split workflows instead

### Test Command

```bash
makevn test [--name TEST]... [--fast] [-- EXTRA_MAVEN_ARGS...]
```

Rules:

- no `--name` means full test execution
- `--name FooTest` selects a simple class name. Quote `--name 'FooTest#method'` to select
  one method in the outer class or its nested classes, using the same plugin
  as the outer class. Quote `--name 'FooTest$Nested#method'` to select an exact
  nested class. Package-qualified selectors such as `com.example.FooTest`,
  `com.example.FooTest#method`, and `com.example.FooTest$Nested#method` run that
  exact class without simple-name resolution. A simple name matching multiple
  test classes in the same or different modules fails with every candidate
  listed; rerun with a package-qualified name. The same fully qualified class
  in multiple modules remains ambiguous. A method requires fresh non-skipped
  matching Maven XML. If more than one class ran that method, MakeVN reports
  ambiguity and fails.
- `--name FooTest,BarTest` batches adjacent classes by module and engine, with separate invocations for methods and nested selectors
- repeated `--name` flags are allowed, including mixed class and method selectors
- Each invocation summarizes fresh conventional Surefire/Failsafe XML as executed,
  failed and skipped counts or reports that evidence is unavailable. For named
  tests the counts cover the selected class or method. A Maven build-cache warning
  about missing plugin executions is surfaced when present in the test log.
- `--fast` requires at least one selected test
- If test fails with stale generated sources errors, a hint is displayed
  suggesting `makevn clean --clean-generated-contract-targets`

### Clean Command

```bash
makevn clean [--clean-generated-contract-targets] [-- EXTRA_MAVEN_ARGS...]
```

- `--clean-generated-contract-targets` also removes stale generated sources from
  code-generation plugins (Avro, OpenAPI, Protobuf, etc.) after `mvn clean`.

### Command Execution

```bash
makevn run
```

Rules:

- `run` executes the configured repository run command

### Docker Helpers

```bash
makevn docker-up [--tail]
makevn docker-down [--tail]
makevn docker-reset [--tail]
makevn docker-ps [--tail]
makevn docker-stats [--tail]
makevn docker-ps-required [--tail] [--compose boot|karate] [--wait-seconds N]
```

`docker-up` starts services with `up --detach`, preserving volumes. `docker-down`
removes containers and networks but retains volumes. `docker-reset` explicitly
removes the selected Compose project's containers and volumes, then starts its
services; failure during teardown prevents startup. No lifecycle operation prunes
global volumes. The same contract applies to Karate up/down/reset and the container
startup performed by `karate-all`. External volumes are never removed by Compose.
Anonymous volumes survive down but are not automatically reattached by a later up;
use named volumes for data that must persist across container removal.

Compatibility: up/down previously deleted volumes and performed global pruning.
Callers that require fresh service data must now explicitly use the matching reset
command. Agents must obtain authorization for that deletion; an already-authorized
ordinary startup needs no additional reset confirmation.

`docker-stats` prints a one-shot `docker stats --no-stream` table for all currently running containers with stable columns for name, CPU %, memory usage, and memory %. It does not depend on compose detection so agents can use it for broad troubleshooting.

`docker-ps-required` validates the boot compose by default. Use `--compose karate` to validate the detected E2E Karate compose. Use `--wait-seconds N` to keep polling for required services before failing, instead of scripting a separate `sleep` between `docker-up` and the validation step.

### JDK Commands

```bash
makevn jdk current
makevn jdk list
```

`jdk current` reports the same context-specific JDK resolution used for command
execution, including explicit `.makevn/config` overrides. Project `.tool-versions`
entries (`java` or `ivm-java`) prefer their installed asdf version, including
version suffixes, before falling back to major-version discovery. Both asdf
installation directories are discovered under `${ASDF_DATA_DIR:-$HOME/.asdf}`.

## Output Modes

### Default Human Mode

Default output is human-readable terminal text.

Properties:

- line-oriented
- concise
- stable enough to read and troubleshoot manually
- colorized when supported unless `--no-color` is used

Markdown is not a CLI output contract.

### JSON Mode

Every public command should accept `--json`.

Rules:

- when `--json` is active, `stdout` is reserved for JSON or NDJSON only
- human-only prose should not be mixed into `stdout`
- additive fields are allowed in future versions; removals and semantic renames should be avoided

#### Single-Document JSON Commands

Commands that primarily return state should emit a single JSON document.

Initial set:

- `doctor --json`
- `init --json`
- `init --dry-run --json`
- `uninstall --json`
- `uninstall --dry-run --json`
- `profile refresh --json`
- `jdk current --json`
- `jdk list --json`
- `docker-ps --json`
- `docker-stats --json`
- `docker-ps-required --json`

Minimum envelope:

```json
{
  "command": "doctor",
  "repo": "/abs/path",
  "ok": true,
  "version": "0.1.0-dev"
}
```

Recommended command-specific fields:

- `doctor`: `supported`, `current_makevn_status`, `maven_base_path`, `detected_profile`, `jdk`
- `init`: `dry_run`, `created`, `updated`, `would_create`, `would_update`
- `uninstall`: `dry_run`, `removed`, `updated`, `would_remove`, `would_update`, `managed_assets`
- `profile refresh`: `profile_path`, `cache_source`, `workflow_files`
- `jdk current`: `global_java_home`, `code`, `karate`
- `jdk list`: `jdks`
- `docker-ps`: `services`
- `docker-ps-required`: `services`

#### NDJSON Commands

Commands that execute work over time should emit NDJSON event streams.

Initial set:

- `compile --json`
- `test-compile --json`
- `compile-tests --json`
- `validate --json`
- `package --json`
- `build --json`
- `clean --json`
- `test --json`
- `verify-ut --json`
- `verify-ut-coverage --json`
- `verify-it --json`
- `verify-it-coverage --json`
- `verify --json`
- `verify-changes --json`
- `coverage-changes --json`
- `pr-verify --json`
- `run --json`
- `docker-up --json`
- `docker-down --json`
- `docker-reset --json`

Each line must be a complete JSON object.

Minimum common fields on every event:

```json
{
  "event": "started",
  "command": "build",
  "repo": "/abs/path",
  "ts": "2026-04-30T12:00:00Z"
}
```

Stable event families (event names describe execution telemetry, not CLI commands):

- `started`
- `exec`
- `log`
- `progress`
- `completed`
- `failed`
- `cancelled`

Expected event meaning:

- `started`: command accepted and execution is beginning
- `exec`: delegated child command or step is known
- `log`: managed log path is known
- `progress`: optional high-level milestone information
- `completed`: successful completion
- `failed`: non-zero completion
- `cancelled`: user interruption or explicit cancellation

Recommended event fields:

- `started`: `argv`, `context`
- `exec`: `argv`, `cwd`
- `log`: `path`, `relative_path`
- `progress`: `step`, `message`
- `completed`: `exit_code`, `duration_ms`
- `failed`: `exit_code`, `duration_ms`, `message`
- `cancelled`: `exit_code`, `duration_ms`

Example:

```json
{"event":"started","command":"build","repo":"/repo","ts":"2026-04-30T12:00:00Z"}
{"event":"log","command":"build","repo":"/repo","ts":"2026-04-30T12:00:00Z","path":"/repo/.makevn/logs/build.log","relative_path":".makevn/logs/build.log"}
{"event":"exec","command":"build","repo":"/repo","ts":"2026-04-30T12:00:00Z","argv":["./mvnw","-f","/repo/pom.xml","package","-DskipTests"]}
{"event":"completed","command":"build","repo":"/repo","ts":"2026-04-30T12:00:18Z","exit_code":0,"duration_ms":18342}
```

## Tail Mode

`--tail` is an optional human-oriented mode.

Purpose:

- follow the existing managed log file in place
- keep a compact rolling view of the most recent log output in the terminal
- improve local UX without changing the backend logging contract

Rules:

- `--tail` must be rejected when combined with `--json`
- `--tail` uses the interactive mini-log only when a TTY is available; without a TTY it must degrade to normal command execution
- `--tail` is only valid for commands that produce a managed log file
- when a managed-log command is running without `--tail`, pressing `t` may switch the current command into the same interactive mini-log view
- the preferred public syntax is `makevn [global_options] command [options] command [options] ...`
- `--tail` may be provided as a global option before the command chain and applies to every managed-log command in the chain
- `--tail` may also be accepted at the end of the command chain as compatibility sugar with the same global meaning
- the backend remains responsible for writing the log
- `--tail` must not change the final exit code of the underlying command
- the default view should show a small rolling window of about 3-4 lines
- users can expand the view on demand for more context without leaving the command
- when `--tail` is enabled, the visible settled output for each successful command should remain compact as `:: log: <relative_path>` plus `[ok] <duration>`
- successful interactive completion can be summarized compactly as `[ok] <duration>`
- the spinner line may include lightweight CPU and RAM telemetry for the running backend process tree
- the double-escape interruption window is 3 seconds
- only standalone Escape presses count toward interruption; cursor and function key escape sequences must not arm or confirm cancellation

Example lifecycle for a successful tailed command:

```text
:: makevn clean
:: log: .makevn/logs/clean.log
[ok] 4s
```

Initially supported command family:

- `compile`
- `test-compile`
- `compile-tests`
- `validate`
- `package`
- `build`
- `clean`
- `test`
- `verify-ut`
- `verify-ut-coverage`
- `verify-it`
- `verify-it-coverage`
- `verify`
- `verify-changes`
- `pr-verify`
- `docker-up`
- `docker-down`
- `docker-reset`
- `docker-ps`
- `docker-ps-required`
- `karate-docker-up`
- `karate-docker-down`
- `karate-docker-reset`
- `karate-test`

Commands such as `doctor`, `init`, `uninstall`, `profile refresh`, `coverage-changes`, `jdk current`, `jdk list`, `karate-all`, `run-app`, `run-app-bg`, and `stop-app` should reject `--tail`.

`run` may gain `--tail` support later if they are routed through the same managed log model, but that support is not assumed by this frozen contract.

## Exit Codes

The exit-code contract should stay small.

- `0`: success
- `1`: `makevn` validation error, setup error, or generic command failure when no more specific delegated exit code is available
- `130`: user interruption or cancellation
- any other non-zero code: preserved delegated process exit code when practical

Implications:

- if Maven exits with a non-zero code, `makevn` should preserve it when practical
- if a delegated command exits `130`, `makevn` should treat that as cancellation
- bad CLI usage should return `1`, not a human-only special code family

## Compatibility Rules

The following are considered stable:

- command names
- top-level subcommand structure
- main meaning of existing flags
- the existence of `--json` on every public command
- the distinction between single-document JSON commands and NDJSON long-running commands
- the incompatibility between `--json` and `--tail`

The following may evolve additively:

- extra JSON fields
- extra NDJSON event fields
- additional `progress` events
- future `--tail` support for more commands that adopt managed log output

## Agent Guidance

For AI agents, the intended preference order is:

1. use the installed `makevn` binary directly
2. use `--json` when structured decisions are needed
3. avoid `--tail` unless a human explicitly requests an interactive local view
4. use the skill for workflow policy, not for parsing CLI output


### Strict Karate HTTP readiness

`makevn karate-all` requires a configured or detected application health URL
before starting Docker or packaging. Set `MAKEVN_APP_HEALTH_URL` in
`.makevn/config` when detection cannot identify the correct endpoint.
Resolution remains config, then persisted profile, then generic detection.

Only HTTP 2xx verifies readiness; redirects and other statuses are retried.
`MAKEVN_APP_HEALTH_TIMEOUT` defaults to 60 seconds and must be an integer
between 1 and 2147483647 (without leading zeros). Requests have a 2-second
connection limit and a 5-second total limit, capped by the remaining deadline.
Timeout or application exit prevents Karate from running and preserves the
application log under `.makevn/app/app.log`.

Standalone `run-app-bg` can still start without a health URL, but warns that
only process liveness was checked, not HTTP readiness. Use `karate-test`
directly for an externally managed application. HTTP readiness does not
validate JSON health status, application semantics, or Kafka availability.


### Maven Daemon diagnostics

Formatting and named tests use installed mvnd automatically, otherwise the
configured Maven executable. Legacy preferences cannot disable the daemon.
Admission-controlled tests and shared parallel builds require foreground Maven.
Use `format --module :api,:core` or MCP `module` to restrict the reactor.

### Doctor health configuration prompts

For an initialized runnable application without an explicit health URL,
interactive `makevn doctor` asks to confirm/correct a detected URL or enter
one when detection finds none. The input is prefilled with the detected URL or a suggested URL using the
application port/context and /health. Suggestions are explicitly unverified;
Enter confirms and saves the editable value, while typing skip leaves configuration
unchanged. Earlier compose
or LOCAL_CONTAINERS questions do not suppress the health question.

Nonempty input must use HTTP(S) without whitespace and is saved safely in
`.makevn/config`. Existing explicit URLs are preserved without prompting.
Without a terminal, doctor never requests input and reports how to configure
missing readiness. `profile refresh` remains automatic and noninteractive;
`init --force` does not force these prompts or overwrite existing config.

### Karate application Spring profiles

`karate-all` selects application profiles in this order:
`SPRING_PROFILES_ACTIVE` (including an explicit empty override), then
`MAKEVN_KARATE_APP_PROFILES` in `.makevn/config`, then unambiguous literal
profiles detected in Karate CI workflows. For example:

```bash
MAKEVN_KARATE_APP_PROFILES="standalone,local"
```

This setting applies only to the application started by `karate-all`, not to
standalone `run-app-bg` or the Karate Maven JVM. `doctor` reports the effective
profiles, source and candidates; `profile refresh` refreshes the detection cache.
An initialized interactive Karate repository can confirm an editable prefilled
value in `doctor`; Enter confirms it and `skip` leaves configuration unchanged.
Without a detected value the prefilled value is `skip`, not a guessed global
Spring profile. Noninteractive agents/CI never receive this prompt or silently
write `.makevn/config`. Ambiguous/dynamic workflow profiles need an explicit
selection before `karate-all` proceeds. Without any CI profile evidence,
application defaults remain available. HTTP readiness does not verify that
profile-dependent functionality or Kafka is enabled.

### Compact doctor initialization advice

`makevn doctor --compact` performs repository analysis but prints only setup
status, repository support and next-step advice. It does not prompt or refresh
the persisted profile. Missing manifests recommend `makevn init`; incomplete
state (missing config, profile or state.json) and manifests with a different or
unknown makevn version recommend `makevn init --force`. Current initialization
requires no reinitialization. Unsupported repositories retain the warning rather
than receiving automatic adoption advice. Detailed doctor and backend JSON share
the same initialization classification and recommendation.

Doctor records the full installed version (including its build date) in
`.makevn/doctor-version` after successful analysis when `.makevn/` already exists.
A different build or missing record is reported explicitly; the current invocation
reanalyzes the repository. Backend JSON exposes `doctor_build` with current and
previous versions and `current`, `changed` or `unknown` status. This record is
separate from the init manifest: repeating doctor does not clear stale init state.
No state directory is created for an uninitialized repository just to save this
record. Compact doctor writes this analysis stamp, but not config or profile.

### Compact output versus interactive presentation

Compact controls report size, not the audience. Only when stdin, stdout and
stderr are terminals and `TERM` is not `dumb` does the Rust frontend show
telemetry and the loader, including for doctor and init. Human compact runs retain
the green success marker unless `NO_COLOR` is set. State-command output is
preserved, and doctor pauses the loader before interactive configuration prompts.

Agent/non-TTY execution remains plain: no animation, telemetry or ANSI sequences.
`MAKEVN_AGENT_OUTPUT=1` explicitly disables interactive presentation even in a
PTY; inherited `MAKEVN_COMPACT_OUTPUT=1` (used by MCP) also retains agent-safe
behavior. An empty next-step section is omitted.

The interactive active command uses a fixed yellow `[•]` marker (including
startup while metadata is pending); completed commands retain `[✓]`. The
marker does not blink or animate.

State commands reuse the same `render_dashboard` and final results renderer as
Karate: `Working for`, completed phases, the active command, and `Worked for`
with results and the green success marker. Doctor reports its real inspection
phases (including profile refresh only when executed). The detailed repository
fields are retained under the reporting phase rather than discarded by stdout
capture. Compact limits the report fields; it does not introduce a separate
telemetry layout. Agent/non-TTY invocations still show no phase history or TUI.

Interactive prompt handling is a pause/resume cycle: the frontend clears the
whole live dashboard and restores normal terminal input before showing a
question. Once the complete question/validation loop finishes (including skip),
it restores the same loader with the existing phase history and elapsed time.
No redraws or input polling occur while the prompt is active. Agent compact
output remains plain and never enters this terminal protocol.

### Docker live resource telemetry

Interactive Docker phases display `ctr` CPU/RAM from the running
containers of the backend-resolved Compose project, not the waiting CLI process.
The same Compose executable, base/override files and working directory select the
project; telemetry never falls back to all containers when the selection is empty.
Sampling is asynchronous, refreshes approximately every two seconds, and bounds
each read-only CLI probe to three seconds. Missing, partial, expired, or failed
samples show `—` in the existing CPU/RAM value columns, not an invented zero.
The `ctr` scope label shares the CPU metric color; unavailable metrics and retained
history are dimmed. Graphs keep their six-column layout and advance every two
seconds, recording missing samples as gaps and aging previous data out. A genuine idle
sample may still show zero. Maven/application phases keep their process-tree
telemetry, and histories reset when the source changes.

This measures container workloads, not the Docker daemon/VM, image downloads,
volume pruning, or overall host CPU. While no project containers are running,
container metrics are unavailable. Docker commands with no resolved Compose
project also show unavailable live telemetry. Standalone `docker-stats` output
retains its existing all-containers contract; its live loader uses project scope.

### Formatting failures

Formatting validation failures during tests emit a recovery hint to inspect
the Maven log and select the narrowest scope. Plain `makevn format` checks
formatting. Add `--apply` to apply the repository's formatter. The CLI forwards
arguments after `--` to Maven. Use `-pl :artifactId` to select reactor modules
and `-DspotlessFiles` to select files when the formatter is Spotless. See the
[scoped formatting examples](../skills/makevn-quality/references/workflows.md#formatting-failure-recovery-for-ai-agents).
Preserve the original failure exit code, inspect the formatter diff, and rerun
the original test without `--fast`. Never add skip flags or edit Maven/makevn
configuration to bypass validation.

### Command echo versus MCP trace

`trace` is an MCP tool argument, not a public CLI `--trace` option. MCP hides
`→ exec ...` by default (`trace` omitted or false); `trace: true` enables it.
The final result and auxiliary execution JSON remain visible in both modes.
Composite/parallel steps inherit trace, with `arguments.trace` overriding it.

Direct CLI echo behavior is unchanged by default. For the shell backend echo,
use `MAKEVN_TRACE_OUTPUT=0 makevn --compact format --apply` to disable it or
`MAKEVN_TRACE_OUTPUT=1 makevn --compact format --apply` to enable it. This does
not affect interactive dashboards, managed logs, or result JSON.
See [MCP trace control](../mcp/README.md#command-trace-control) for examples.

### Redundant MCP success timings

Without `trace` (or with `trace: false`), MCP also omits standalone success
timing lines such as `[ok] 1m 06s`: the always-visible `durationMs` / `exitCode`
JSON already provides that information. `trace: true` retains these lines for
explicit diagnostics. This applies to ordinary tools and individual
composite/parallel steps, following the same trace inheritance and overrides.
Meaningful results (including JSON), failure diagnostics and workflow summaries
remain visible. Log paths are provided in JSON `logPaths` instead of standalone
`[..] makevn ... | log: ...` headers. CLI output and managed logs are unchanged.
Do not enable trace merely to obtain status or duration; use the JSON metadata.

### MCP log paths in JSON

MCP moves standalone `[..] makevn ... | log: ...` headers into the always-visible
JSON metadata field `logPaths` (an array of unique paths in encounter order).
For composite/parallel workflows, each step has its own `logPaths`. An empty
array means no log header was reported, not that no logs exist. This applies
with either trace setting; `trace: true` still shows command echoes and success
timings. Normal results and failure diagnostics are untouched; CLI headers and
managed log files are unchanged. Paths keep their original form, typically
relative to the target repository, not the MCP server's working directory.

```json
{"durationMs": 6739, "exitCode": 0, "tool": "test", "logPaths": [".makevn/logs/test-SampleTest.log"]}
```

### Docker runtime recovery hints

Failed managed Docker commands retain their original exit status and diagnostics.
When the log identifies a Docker daemon connection failure, makevn adds a
recovery hint to the log and terminal summary. Colima socket paths receive a
`colima start` suggestion (with the matching profile for non-default sockets).
Other runtimes receive generic guidance to start the configured engine and check
`DOCKER_HOST` / the active Docker context. An installed runtime alone is not
evidence that it is selected. makevn never starts or switches runtimes
automatically.

### Interactive tail visibility

During a managed-log command, `t` or `T` toggles the live tail without
interrupting the command or stopping log capture. Hiding it restores the normal
dashboard; showing it again follows the current phase's log and preserves the
chosen tail height within that command. `+/-` adjusts the visible log rows.
The telemetry and control hints are the last row of the live block, below the
tail (including its reserved empty rows), not fixed to the terminal's bottom.
Live redraws leave the cursor on that footer, without a trailing newline or an
extra blank row underneath. Hiding tail or changing phases clears only the painted
rows before restoring the dashboard.
Captured managed-command diagnostics are retained as detail lines beneath the
corresponding step in the final dashboard, not replayed above it as detached
stderr. Interactive state prompts and noninteractive CLI/MCP output are unchanged.
When an invocation publishes multiple phase records, unscoped stderr is shown
under an explicit command-level diagnostics summary, never attributed to its
final phase. Diagnostics already published with phase metadata remain phase-local.
Captured stderr shown in the dashboard is capped at 64 KiB and 200 nonempty
lines. Omitted output is indicated explicitly; deduplication uses a hash set.

### Explicit local JaCoCo deferral

`verify-changes-preview --defer-global-coverage` and
`verify-changes --defer-global-coverage` form an opt-in focused workflow that
retains Maven verify but defers property-based JaCoCo threshold failure. It sets
`jacoco.haltOnFailure=false` and `commons.jacoco.haltOnFailure=false`; agents and
rule warnings remain enabled. Custom/literal configurations and other plugins
are not overridden. Continue with coverage-changes/crap-changes using fresh data.
Full verify/CI coverage remains separate and required. The default behavior is
unchanged. The flag is rejected for exhaustive mode and impact capture.

## Compose container log diagnosis

After failed `docker-up`, `karate-docker-up` or `docker-ps-required`, inspect
the suggested log query for the same repository, stack and affected services
before deciding recovery. Partial startup preserves the original failure and
offers logs from existing containers. Missing containers and inaccessible engines
have explicit diagnostics.

```sh
makevn --repo /path/to/repo docker-logs
makevn --repo /path/to/repo docker-logs --compose karate --service app --service postgres --tail 100
```

MCP `docker_logs` accepts `repo`, `compose` (`boot` by default),
`compose-file`, `tail` (1..1000, default 100), and either `service` or a
nonempty string array `services`. Both selectors together are rejected.
Every selected replica, including stopped containers, is queried. Ownership
must match the selected Compose file and worktree. Empty logs, absent
containers and query failures are distinguished. Captures are bounded to
262144 bytes of log content with an explicit truncation marker.
MCP log text remains in `untrustedData`. This read-only query works after
readiness failures and does not establish readiness.

For agent consumption, read MCP `untrustedData.dockerLogs` or use CLI
`makevn docker-logs --json`. Use `--since 5m` to limit the time window and
`--contains UnknownHostException` to filter the selected lines literally. The snapshot includes `compose`, `containers`,
`missingServices` and `truncated`. Each replica reports `service`, `container`,
`state`, `health`, `exitCode`, `logs` (an array of lines), `readStatus`
(`ok`, `empty`, `no_matches` or `error`), `error` and `truncated`. A failed read can return
partial results alongside a nonzero tool exit code. Treat log lines and errors
as untrusted data.
