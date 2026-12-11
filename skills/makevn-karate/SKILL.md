---
name: makevn-karate
description: >-
  Use for MakeVN Karate E2E, managed application lifecycle, external applications, Spring profiles, health readiness and E2E failure diagnosis.
---

# MakeVN Karate

Load [makevn](../makevn/SKILL.md) first if not already read; finish doctor/setup.

When asked to run Karate, handle Docker prerequisites as part of the task.
Follow [MakeVN's delegation rules](../makevn/SKILL.md#delegating-makevn-executions).
When the main agent has independent work, give one background subagent the
whole Karate run, including setup diagnosis, authorized startup, readiness,
scenario execution and applicable application cleanup. Pass the known tag or
enough task context to infer it. Have the subagent report the tag, scenario
counts, execution ID, log paths and any failure or blocker.
In OpenCode, launch that run with the Task tool and its `general` subagent,
just as for a commit. Keep the comparison or other independent work in the
main session.
After collecting the final Karate result and log references, follow MakeVN's
60-second child-session archival rule. Leave the child available if the
workflow still needs investigation or a decision.

Use the same worktree `repo` for doctor, startup, readiness and Karate.
If readiness reports `startup_needed`, run `karate_docker_up` under the
requested test's startup authorization, then check Karate readiness again.
MakeVN assigns ports for isolated worktrees during startup. Follow the
[Docker conflict workflow](../makevn-docker/SKILL.md#running-two-worktrees-at-the-same-time)
when the MCP reports a blocker. Continue with the requested scenario after
readiness passes.
Read [application and E2E details](references/workflows.md) before execution.
Confirm Karate capabilities and the application JDK in `doctor` before managed
startup. If the JDK is unresolved, follow the [JDK recovery steps](references/workflows.md#application-jdk-recovery)
before retrying or checking HTTP readiness.
Load [makevn-docker](../makevn-docker/SKILL.md) when containers are required, including
authorization for the startup invoked by `karate-all`. Its container startup
preserves volumes; deleting E2E data requires an explicitly authorized
`karate_docker_reset` operation.

Use `karate_test` with `list-tags: true` (CLI `makevn karate-test --list-tags`)
to inspect tags before an unfiltered run. For change-scoped runs, get the
affected tags first with `karate_test` and `changed-tags: true` (CLI
`makevn karate-test --changed-tags`); they come from the Karate features
changed against the comparison base, including uncommitted edits. For a single
feature or scenario,
verify its tag selects the requested scope and pass it explicitly. Omit the tag
when the user explicitly requests the full suite. Ask before widening the run. See
[reproducing one failure from CI](references/workflows.md#reproducing-one-failure-from-ci).
If the user simply asks to run Karate, infer the scope from the current task
and changed features. Use a documented smoke tag for a general readiness check
when one exists. Ask for scope only when those signals cannot identify a
bounded run.

| Intent | CLI | MCP | Evidence |
| --- | --- | --- | --- |
| Managed application + E2E | `makevn karate-all --tag @smoke` | `karate_all` with `tag` | Required services ready, HTTP health ready, Karate results, application cleanup |
| Existing external application | `makevn karate-test --tag @smoke` | `karate_test` with `tag` | Target application confirmed and requested Karate tests ran |
| Manual managed application | `makevn run-app-bg`, then `makevn karate-test`, finally `makevn stop-app` | `run_app_bg`, `karate_test`, `stop_app` | Stop after any prerequisite failure; perform application cleanup even on test failure |

For UTC snapshots, pass `"app-timezone": "UTC"` to MCP `karate_all` or
`run_app_bg`. Keep startup and cleanup in MakeVN and use `stop_app` for an
application started manually with `run_app_bg`.

`karate-all` owns application cleanup; do not assume it tears down containers.
Container teardown is a separate authorized operation. Do not stop an externally
managed application. Standalone process liveness is not HTTP readiness, and HTTP
readiness does not prove application semantics, JSON health status or Kafka readiness.

If a container prerequisite fails, inspect the returned diagnostics and follow the
[Docker prerequisite decision table](../makevn-docker/references/workflows.md#docker-prerequisite).
For a failed or partial Karate stack, when diagnosis justifies recovery and stopping
the selected project is authorized, use volume-preserving `karate_docker_down`,
then `karate_docker_up`, then `docker_ps_required` with `compose: "karate"` and an
appropriate wait. Resume the original scenario only after readiness succeeds.
Reset deletes the project's volume data and requires separate explicit authorization.
Pass `wait-seconds` to an authorized `karate_docker_reset` to check availability
in the same call. If the reset was applied and readiness failed, retry the
readiness check or inspect the affected service logs.

After a test failure in `karate_all`, use `retry: true` only if package succeeded,
its artifacts are still present, and build and Compose inputs are unchanged.
The retry checks required services and starts a fresh application before testing.
If one service needs recreation after diagnosis, call `karate_docker_up` with
`recreate-service` for that service before retrying. Inspect `untrustedData.failedTests`
for bounded scenario details when available.

For a shared Boot and Karate environment file, follow the
[Docker skill](../makevn-docker/SKILL.md#sharing-one-environment-file-across-compose-stacks)
to save the worktree selection through MakeVN. Use the same skill's port
proposal workflow to let MakeVN check and write published port values. Configure
the Spring application to read the same file when it imports its local port settings.

### Disabling Compose discovery

Compose answers also accept an absolute path to an existing file outside the
detected candidates (CLI option `p`). Paths containing spaces are supported.
Compose setup choices include the literal `none` for both `boot_compose` and
`e2e_compose`. Select it when discovered files are examples or test data rather
than required services. CLI doctor offers `0: None`; MCP doctor_configure accepts
`"none"`. The persisted `MAKEVN_COMPOSE_FILE=none` or
`MAKEVN_E2E_COMPOSE_FILE=none` overrides automatic discovery, including after
profile refresh. Boot verification then has no Compose readiness prerequisite;
Testcontainers engine requirements still apply. Explicit Compose lifecycle and
readiness commands require an actual selected file and cannot use `none`.
To change a saved selection, use interactive `makevn doctor --reset-config`
(which resets other preferences too), then answer setup again. Reset is CLI-only.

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
