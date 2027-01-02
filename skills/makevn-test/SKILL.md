---
name: makevn-test
description: >-
  Expertise in Java tests, UT/IT, changed-code verification and test failure diagnosis. Load the makevn skill first, then this skill before using test tools such as verify_changes_preview or verify_changes. Also load the makevn-docker skill for container prerequisites.
---

# MakeVN tests

Load [makevn](../makevn/SKILL.md) first if not already read; finish doctor/setup.
Read [workflow details](references/workflows.md) before selecting scope.
Load [makevn-docker](../makevn-docker/SKILL.md) when doctor/config/profile/test
signals establish a Docker prerequisite. A root compose file alone does not.
Testcontainers dependencies also establish an engine prerequisite: load
makevn-docker for that workflow even without Compose. Tests may use Surefire;
do not infer Failsafe ownership from `@Testcontainers` or Spring annotations.
MakeVN checks the engine and forwards a local Docker context before test execution;
without Compose the tests own container startup, so no `docker_up` is needed.

| Goal | CLI | MCP | Evidence |
| --- | --- | --- | --- |
| Selected UT or IT classes | `makevn test --name ExampleTest,ExampleIT` | `test` with `name` | Selected classes actually ran; fresh reports |
| One test method | `makevn test --name 'ExampleTest#method'` | `test` with `name: "ExampleTest#method"` | Fresh non-skipped evidence for the method |
| Complete UT suite | `makevn verify-ut` | `verify_ut` | UT results for requested scope |
| Complete IT suite | `makevn verify-it` | `verify_it` | IT results after required readiness |
| Whole project | `makevn verify` | `verify` | Full requested verification results |
| Worktree Compose ports | IT `test`, `verify`, `verify-it` | `test`, `verify`, `verify_it` | Check `isolated_ports:` in the managed log |
| Changed code | preview then `makevn verify-changes` | `verify_changes_preview`, `verify_changes` | Reviewed scope and fresh Surefire/Failsafe evidence |

Without `--name` (`name` in MCP), `makevn test` runs Maven's `test` phase.
Use `makevn verify-it` or `makevn verify` for the complete integration suite.

Submit all requested selectors in a single comma-separated name. Adjacent
classes in the same module and test engine share one Maven invocation.
Methods and nested selectors run separately. Check fresh evidence per class.
Formatting and named tests automatically use installed mvnd, otherwise project
Maven. Omit mvnd and redundant cache flags. Keep build steps in the same
worktree sequential. Admission-controlled tests require foreground Maven.

MCP `test` accepts explicit Maven user properties through `properties`, for example
`{"name":"ExampleTest","properties":{"skipEnforceSnapshots":"false"}}`.
Values must be strings. Use repository intent or user answers to choose values;
do not infer skip flags from another workflow. This forwards the same properties
as CLI `test --name ExampleTest -- -DskipEnforceSnapshots=false` and lets the
Maven preflight inspect them. An unresolved property still blocks execution.

Read the `Test evidence` summary in CLI output or MCP `untrustedData.output`
(for composite runs, inspect each step output). It counts fresh XML testcases
for each Maven invocation, with skipped cases counted separately. Selected runs
also list observed executed and skipped classes. XML summary discrepancies compare
suite headers with all reported cases, independently of any selector; investigate
a discrepancy before relying on the counts. If evidence is
unavailable, report that limitation and consult `execution_logs` for diagnosis.
An exit code of zero alone does not establish that tests ran. For a particular
JUnit nested class use `ExampleTest$Nested#method` (single-quote it on the CLI).
An unqualified method can match multiple nested classes. Use an exact nested
selector when needed. If a simple class name is ambiguous, MakeVN lists every
candidate and stops, including in a multi-selector run. Re-run with a
package-qualified selector such as `com.example.ExampleTest#method` or
`com.example.ExampleTest$Nested#method` (single-quote selectors containing `$`).
The same fully qualified class in multiple modules remains ambiguous. When the
Maven build-cache warning is present, use fresh evidence to assess execution.

Preview and execution must use the same repository and mode. Focused is the
default; `--exhaustive` / `focused: false` selects complete owner/dependency suites.
Exhaustive selected suites still differ from whole-project `verify`. Unknown impact
requires another exhaustive preview and explanation; never silently broaden.
A successful preview runs no tests. Preserve existing authorization when broadening.
If focused planning requires exhaustive scope and changed Java test classes are
available, use `changed-tests: true` in both MCP preview and execution
(`--changed-tests` in CLI) for early feedback. Review the selected tests and
keep the exhaustive verification requirement.
For a PR-embeddable scope summary, use preview `--diagram` / MCP `diagram: true`
with the explicit local PR base. CLI writes `.makevn/reports/verify-changes/impact.md`;
MCP returns the same Markdown in `untrustedData.diagram.markdown` without writing it.
Copy it only when PR editing is authorized. It summarizes plan groups, not dependency
paths or executed-test evidence; re-export after edits and retain full CI gates.

If preparation adds shared fixtures and verification reports missing complete
consumer suites, inspect the named files, preserve applicable prepared fixtures
and repeat the preview in the same worktree and mode. Review and explain its new
scope before retrying under existing authorization. Do not delete or stage the
fixtures to bypass this check or repeat the unchanged plan. Preparation's Maven
`BUILD SUCCESS` does not establish that any tests ran.

Production changes start with conservative static dependency selection. Standard
single-module and literal local reactor Java projects on JDK 17+ are supported; unknown impact retains complete
owner suites. Static selection does not require a prior test run or compiled code.
Reactor plans include transitive module consumers. Class identities and fresh
runtime evidence are scoped to each module; explicit isolated capture remains
single-module only. Profile-dependent membership and unresolved models retain
complete suites or require exhaustive verification.
Inspect selected classes and fallback reasons; focused does not promise few tests.
Literal conventional test filters can be supported; profile filters, external files
and ambiguous configuration merging retain full suites with POM/profile/plugin
locations in the diagnostic. Inspect the summary's `selection` against fresh
executed and skipped-only classes; no finite class comparison is claimed for an
unknown complete-suite inventory.

After doctor/setup, `test-impact-preview` is read-only and `test-impact-init` writes
a static map without Maven/tests/containers. Normal selected tests and complete
verification runs add dependencies observed in successful fresh reports and JVM
traces without reruns. Shared executions contribute conservative loaded-class
supersets, not precise per-test attribution. Observations only add edges; missing
observations never remove static dependencies. Changed context, declarations,
resources or dependencies invalidate observations. Maps are managed state.

Use `test-impact-init --isolated` (MCP `isolated: true`) only when explicitly asked
for expensive isolated evidence. It runs a complete suite, then missing active
classes. Unit replays use `test` to avoid repeated packaging; integration replays
retain `verify`. Compatible sealed checkpoints resume. Changed-code recording
still uses `--record-test-impact` in BOTH preview and verification. Failed/skipped
cases supply no edges. Optional classes remain selected with fresh reports required;
activation must pass. Full/CI coverage and CRAP gates remain separate.

Repository-wide Maven coverage rules remain enforced by default and during
impact capture. They can reject a partial verification despite passing tests.
For explicitly authorized local changed-code feedback, inspect another preview
with `defer-global-coverage: true`, then use the same flag in `verify_changes`.
CLI uses `--defer-global-coverage` in both commands. This defers failure through
JaCoCo's standard/Apache Commons halt-on-failure properties, preserving agents,
rule warnings and other Maven gates. Custom literal/plugin configurations may
still fail. Never enable it automatically, combine it with exhaustive/capture, or
claim global coverage passed. After success, run coverage_changes and crap_changes
only when effective JaCoCo instrumentation is configured. If JaCoCo is confirmed
absent after inspecting inherited parents and active profiles, omit both calls and
report metrics unavailable; missing/stale data from a configured agent still fails.
Full verify/CI coverage remains required.

Preparation uses `-am package` with UT/IT execution disabled and retains test
compilation/test jars. Multimodule verification then runs complete selected
module/dependency suites together with `-am verify`, consuming reactor artifacts
without installing them. Single-module verification retains focused selectors.
Inspect the preview before execution and report the actual scope and fresh
non-skipped XML evidence. Maven exit zero alone is insufficient. Full CI,
coverage and CRAP gates remain separate.

If a project-wide check scans older focused JaCoCo HTML under `.makevn` and
blocks a test, follow makevn-quality recovery: `clean` archives manifest-owned
legacy HTML before Maven clean while preserving the focused snapshot. Maven clean
also removes normal build outputs; preserve campaign evidence and project gates.

Omit `fast` on first runs or after source/test edits. For stale generated-source
compilation failures, call MCP `clean` with `clean-generated-contract-targets: true`
and the same `repo`; for direct CLI use, run
`makevn clean --clean-generated-contract-targets`. After cleanup succeeds, retry
the original test or verification with the same scope and Maven properties, without
fast mode. The cleanup flag belongs only to `clean`, never `test` or verification
tools. If cleanup fails, inspect its `untrustedData` and `logPaths` and correct the
cause before retrying; do not switch to CLI help or another command to bypass an
MCP failure. Do not prepend clean without evidence. Cleanup success does not prove
that any tests ran.
Formatter prerequisite failures use [quality recovery](../makevn-quality/SKILL.md).
Missing tools are environment issues; failures after reaching Maven are repository
failures; documented-command parser failures can be MakeVN product bugs. Report
exit code, a short failure excerpt and log paths before deciding what to change.

For changed-code coverage/CRAP, load [makevn-quality](../makevn-quality/SKILL.md)
and reuse the same successful evidence instead of repeating tests.

For a single verification, `makevn verify --compose-file /absolute/compose.yaml`
(or `--compose-file none`) overrides the saved boot Compose without changing
configuration or starting services. `verify-it` and `verify-it-coverage` also
support this option. MCP uses the string argument `"compose-file"`; composite
steps pass it inside `arguments`. Keep it before `--` (Maven arguments).
An explicit file requires its services to pass readiness before Maven runs.

The same `--compose-file /absolute/compose.yaml` override is available on all
`docker-*` and `karate-docker-*` CLI commands and their MCP tools. Pass the same
file to startup, readiness, verification and cleanup; selection alone does not
start services or authorize a destructive reset. `--compose boot|karate` still
selects the readiness kind; `--compose-file` supplies its file. A per-execution
override wins over saved `none` and is never persisted.

### Explicit comparison base

For changed-code workflows with a known destination, use `--base REF` (MCP
`base`) consistently in preview, verification, coverage and CRAP. This overrides
offline ancestry inference, including detached worktrees. MakeVN does not fetch or
query PR metadata. Ambiguous inference requires an explicit local reference.
The base does not enable exhaustive mode or relax safety rules. Metric commands
reuse only compatible successful evidence; changed merge bases require new
verification. Equivalent references sharing the merge base remain compatible.

Use the same `comparison`, `base` and optional `head` between preview,
verification and changed-code metrics. CLI options use `--comparison`, `--base`
and `--head`. `merge_base` is the default. Exact `direct` requires a local base
commit. `worktree` compares tracked worktree contents to `HEAD`. `staged`
compares the index to the supplied base or `HEAD`, and execution requires the
tracked worktree to match the index. `merge_result` uses `MERGE_HEAD` for a
merge in progress or an explicit verified merge parent. Exact modes reject
unresolved conflicts and a supplied `head` must match checkout `HEAD`. Exact
coverage and CRAP use matching focused evidence.
