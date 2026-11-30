### Reproducing one failure from CI

For a single feature or a failing CI scenario, read the target `.feature` and check where its tags are used across the Karate suite. Select a tag that covers exactly the requested feature or scenario, accounting for inherited feature tags. Pass it explicitly to `karate_all` for managed startup and cleanup, or `karate_test` when the intended application is already running and ready. If no tag selects the requested scope, explain what the closest tag would run and ask before widening the run. Never fall back to an unfiltered suite or retry a zero-match result without the filter.

For example, if `@orderLookup` selects the target, call `karate_all` with `{"tag":"@orderLookup"}`. This single call owns readiness and cleanup. With an already running target, use `karate_test` with the same arguments. Check the report for the requested feature and scenario before reporting the reproduction result.

### Managed E2E lifecycle

Prefer `karate_all` for the managed application/test lifecycle after doctor/setup
and authorization for its Docker startup, which preserves volumes. Resetting E2E
data is a separate explicitly authorized `karate_docker_reset` operation.
It owns application cleanup. Do not
use `fail-fast: false` to arrange cleanup around dependent startup/test steps:
that also permits tests after failed prerequisites. For a necessary manual flow,
stop on prerequisite failure and perform authorized cleanup separately. Container
teardown is a separate operation; do not assume `karate_all` performs it.

Before retrying an interrupted/timed-out MCP command, inspect `execution_list`
and `execution_status`. Cancel only matching executions owned by this session,
confirm terminal status, and retry the affected operation. Never reset Docker
merely because a call timed out. See the [common execution rules](../../makevn/SKILL.md#common-policy).

### Application JDK recovery

If MakeVN reports `Could not resolve code JDK`, application startup failed.
Use the MCP `doctor` result for the same repository and inspect its JDK
diagnostics even when the tool call succeeds. An asdf shim on PATH only
identifies a launcher. If it reports that no version is set, use the project
Java requirements and Doctor's compatible JDK candidates to resolve the setup.

When Doctor asks for a JDK choice, obtain the user's selection and submit it
through `doctor_configure` with the current setup token. If no compatible JDK
is available, report the missing prerequisite. Retry through MakeVN once the
diagnosis shows a resolved application JDK. Skip HTTP probes and Karate tests
after a failed startup. Let MakeVN wait for readiness after a successful launch.

### Application JVM time zone

When the project requires UTC snapshots, set `"app-timezone": "UTC"` on MCP
`karate_all` or use `makevn karate-all --app-timezone UTC`. For the manual
managed flow, pass the same option to `run_app_bg` or `makevn run-app-bg`,
then use `karate_test` and `stop_app`. The option applies to the application
JVM for that invocation. Keep the application under MakeVN management for
readiness and cleanup.

### Strict Karate HTTP readiness

`makevn karate-all` requires a configured or detected application health URL
before starting Docker or packaging. Set `MAKEVN_APP_HEALTH_URL` in
`.makevn/config` by confirming the locally started application's health URL in
doctor when detection cannot identify the endpoint. In MCP, ask the user for
the `app_health_url` answer from `doctor` and submit it via `doctor_configure`
with the current token. Confirm the local port and path with the user before
using a suggested URL.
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

For `karate-all`, inspect `makevn doctor` for effective application Spring
profiles and their CI source. Selection precedence is `SPRING_PROFILES_ACTIVE`
(explicit empty is respected), `.makevn/config` `MAKEVN_KARATE_APP_PROFILES`,
then unambiguous literal Karate CI detection. No global `standalone,local`
default exists. Noninteractive execution does not prompt or write user config;
resolve ambiguous/dynamic candidates explicitly. The setting affects only the
managed Karate application, not the test JVM or standalone application commands.
