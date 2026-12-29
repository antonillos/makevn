# Testcontainers repositories

MakeVN supports Maven tests that create their own containers through
[Testcontainers for Java](https://java.testcontainers.org/supported_docker_environment/).
An `org.testcontainers` declaration in a repository POM activates a conservative
engine prerequisite for test and verification commands. A Compose file is not
required. Detection uses local POM declarations, not remote effective parents;
custom dependency coordinates and externally inherited dependencies may not be
detected.

## Workflow

Run doctor and complete its recommended initialization and setup first. Use MCP
`doctor`, `init` and `doctor_configure` in MCP sessions. Then run `test`,
`verify_ut`, `verify_it` or `verify` for the requested scope. Testcontainers tests
can run under Surefire with ordinary `*Test`/`*Tests` names; the annotation does
not imply a separate Failsafe integration suite. Report fresh test evidence.

Before executing tests, MakeVN checks Docker engine access inside the managed
test execution. This also covers unit verification in repositories declaring
Testcontainers. Compilation, test compilation and packaging commands are not
guarded by this check. Repository-level detection can require Docker even for a
selected test that does not itself start containers.

Without Compose, do not run `docker_up`: the tests start and clean up their
declared containers. `docker_up` starts Compose services, not Docker Desktop or
another engine runtime. If a repository separately requires Compose services,
perform the normal `docker_ps_required` readiness gate and authorized startup
before tests. `LOCAL_CONTAINERS=TRUE` neither starts nor validates an engine.

## Worktree-scoped Compose ports

When MakeVN manages a worktree-scoped Compose stack, integration selectors in
`test`, `verify`, and `verify-it` flows inject assigned `${SERVICE}_HOST_PORT`
variables into the test JVM environment. TestcontainersSupport-style configs
reading these variables can therefore reach the managed stack instead of fixed
defaults such as `MONGODB_HOST_PORT=31010`. Check the `isolated_ports:` line in
the managed run log to audit the assignments actually loaded.

## Docker endpoint selection

Explicit `DOCKER_HOST` takes precedence for the Java process. MakeVN preserves
TLS settings and all `TESTCONTAINERS_*` environment variables. With no explicit
host, MakeVN resolves `DOCKER_CONTEXT` or the current Docker CLI context and
forwards its local Unix endpoint as `DOCKER_HOST` for the test execution only.
This supports local runtimes whose socket is outside `/var/run/docker.sock`.
The parent environment, Docker configuration and repository configuration are
not changed. The CLI context override is removed from the child so its engine
probe uses the same host as Java.

Remote contexts are not automatically translated: configure explicit
`DOCKER_HOST` and any necessary TLS settings. MakeVN does not extract context
credentials. It does not translate `~/.testcontainers.properties`, custom
provider strategies or cloud configuration into Docker CLI credentials; the
engine prerequisite expects the documented environment/context configuration.
For a local Unix endpoint at `$HOME/.colima/<profile>/docker.sock`, MakeVN sets
`TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE=/var/run/docker.sock` in the test child
only, unless that variable is already present (including an explicitly empty
value). Java still connects using the macOS socket in `DOCKER_HOST`; Ryuk mounts
the socket inside the Colima VM. Named profiles are supported; a context name
alone does not identify Colima. Other endpoint layouts are not inferred.
This follows the [official Colima setup](https://java.testcontainers.org/supported_docker_environment/#colima).

For other runtimes, `TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE` remains an explicit
user choice. `TESTCONTAINERS_HOST_OVERRIDE` is always user configuration; some
Colima networking setups require it separately. MakeVN does not
disable Ryuk, create symlinks, start runtimes or change VM sharing settings.

## Failure diagnosis

Engine/context probes have a 15-second timeout per call. Failed prerequisites
stop before tests start and retain their diagnostics in the test command's
managed log and MCP result. Diagnose endpoint selection, runtime availability,
permissions and TLS before retrying. A passing probe establishes engine access;
image pulls, older Testcontainers client compatibility and application assertions
can still fail later and must be classified separately.

When the engine reports an outdated client API, MakeVN includes the client and
minimum engine API versions in the CLI/MCP failure summary and managed log.
This identifies a reachable engine with an incompatible project client, rather
than an unavailable runtime. Check the project's Testcontainers/Docker client
dependencies and API configuration; starting Compose does not resolve it.

`docker_ps` propagates Docker query failures rather than reporting an empty
successful list. Even a successful empty list does not prove Java can connect to
Docker. Use the test execution's prerequisite result for that evidence. All
container diagnostics and lifecycle operations remain within MakeVN.

## Container listing without Compose

Use `makevn docker-ps --compose-file none` (MCP `docker_ps` with
`"compose-file": "none"`) for read-only diagnostics without Compose. It lists
all containers, including stopped containers, on the selected Docker CLI engine.
An explicit Compose file retains Compose-scoped listing. Engine query failures
remain command failures; an empty successful listing is not a readiness gate.
The listing does not establish repository ownership or attribute containers to
a particular Testcontainers run. Preserve foreign containers; this operation
never starts or removes containers. `docker_ps_required`, lifecycle operations
and `docker_stats` retain their Compose requirements.
