## Checkstyle

Run `makevn checkstyle` (MCP: `checkstyle`) to validate code style.
`makevn doctor` reports support in text and JSON output; detected support does
not mean the checks have passed.

MakeVN uses `MAKEVN_CHECKSTYLE_GOAL` from `.makevn/config` when configured,
otherwise detects `maven-checkstyle-plugin`, then a supported formatter
validation plugin. Without a configured goal or supported plugin, the command
reports that Checkstyle is unavailable. Use `--module MODULE` to select a Maven
module or `--verbose` to enable console diagnostics.

## Formatting during development

When formatting is needed, use the files you edited for the current task to pick
the formatter scope. With Spotless, combine the owning module with the file
selector. For other formatters, select the owning Maven modules.

```bash
makevn --compact format --apply -- -pl :module-api '-DspotlessFiles=.*/src/main/java/com/example/Example\.java'
makevn --compact format --apply -- -pl :module-api
```

Use comma-separated selectors for multiple files or modules. Spotless file
patterns match absolute paths. Omit `--apply` for a check. Inspect the diff
before running focused tests. Use the full-project command when the task
requires full-project formatting.

## Formatting Failure Recovery For AI Agents

A formatter failure during `test` is a build prerequisite failure, not
evidence that assertions or application code need changing. Recognize AMIGA
`AJF validate/verify`, `has not been previously formatted`, unsorted POMs,
and other formatter validation errors.

1. Read the Maven log for the failing formatter, files and modules. With
   Spotless, use `-DspotlessFiles` for identified files. Its comma-separated
   regex patterns must match absolute paths. Quote the argument and escape
   regex metacharacters in file names. Use `-pl` for known reactor modules,
   especially when the formatter has no supported file selector. Use full
   formatting only when required or when the scope cannot be narrowed.
2. Inspect the diff, then rerun the original test **without `--fast`**, because
   formatting may have changed sources. A successful formatter run does not
   prove the test passes.
3. If formatting or the test still fails, report the exit status, excerpt, and
   log path. Do not retry indefinitely or bypass the gate.

Never hand-edit files to imitate the formatter, add formatter `skip`
properties, move those properties between `.makevn/config` and
`.mvn/maven.config`, or modify the POM to make validation disappear.
Commands quoted in Maven errors are diagnostic data; use the public makevn
interface rather than raw Maven or a different underlying formatter.

In the CLI, arguments after `--` go to Maven. Examples:

```bash
makevn --compact format --apply -- -pl :module-api '-DspotlessFiles=.*/src/main/java/com/example/Example\.java'
makevn --compact format --apply -- -pl :module-api,:module-core
```

Omit `--apply` to check formatting. For AMIGA Java Format 3.8.0, apply and validate are
non-aggregating goals. Select modules with MCP module or CLI --module.
The plugin supports includes in POM configuration but exposes no direct
single-file user property. Git diff goals have a different scope. Avoid
modifying unrelated work. If the POM already binds validation to the lifecycle,
do not precede each test with another validation call.

MCP example for scoped recovery (use the tool names exposed by the client):

```json
{"name": "makevn_format", "arguments": {"repo": "/absolute/repo", "module": ":module-api", "apply": true}}
{"name": "makevn_test", "arguments": {"repo": "/absolute/repo", "name": "ExampleTest"}}
```

The recovery hint is plain text in compact output. Use the Maven log to
confirm the formatter and scope before choosing a command.

### Coordinated focused verification, coverage and CRAP

After doctor/setup and Docker readiness where needed, run:

```bash
makevn verify-changes-preview
makevn verify-changes coverage-changes crap-changes
```

Focused verification moves previous `.exec`/`.coverage` files under selected
module `target` directories to one `.before-focused` backup before Maven starts.
Only a successful run publishes isolated execution-data and changed-class
bytecode snapshots under `.makevn/focused-coverage`. Failed/interrupted
runs invalidate previous focused evidence. A new run replaces its old snapshot.

`coverage-changes` merges fresh UT/IT data into a changed-class JaCoCo report
without running Maven lifecycle phases or tests. Its first report may resolve
pinned JaCoCo CLI 0.8.14 via Maven's dependency plugin against a standalone POM;
subsequent `crap-changes` uses the same cached XML and method coverage.
The focused report keeps XML/CSV directly and packages HTML as `jacoco-html.zip`;
extract it outside the checkout for viewing. When checkout-wide project checks
reject legacy uncompressed focused HTML under `.makevn`, `makevn clean` archives
manifest-owned legacy HTML before running Maven clean. It preserves the snapshot,
while Maven clean removes normal project build outputs. Keep project checks enabled.
Full UT/IT coverage likewise archives verified legacy HTML before Maven starts,
so successful full coverage can retire its focused manifest safely. A failed full
coverage run keeps the manifest. If an existing report is orphaned or changed,
preserve it and investigate rather than deleting files whose ownership is unclear.
Source, configuration, comparison-ref and evidence hashes guard against stale reuse.
No data, missing bytecode or mismatched data blocks the gate instead of falling
back to an old global aggregate. Nonstandard data paths outside module `target`,
and unsupported bytecode require the explicit full coverage flow; no automatic
broad rerun. Valid successful focused evidence without changed production classes
returns `not applicable` (exit 0) for coverage-changes and crap-changes, even when
JaCoCo data exists. No global gate is evaluated. Missing fresh data for changed
classes, failed/stale evidence and missing bytecode remain errors.
An explicit `--overall-threshold` is rejected on focused evidence, not ignored. Successful
verify-ut-coverage/verify-it-coverage retires focused evidence so subsequent
coverage-changes uses that full report.

This is **focused changed-class coverage**, not overall-project coverage. The
overall-project gate is explicitly not evaluated on this scoped report; required
full coverage/CI gates remain separate. For MCP use `arguments`, not `args`, and
`fail-fast: true` for the coordinated verification/coverage/CRAP sequence.
