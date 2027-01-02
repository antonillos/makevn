#!/usr/bin/env bash
set -euo pipefail
ROOT="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "${ROOT}/libexec/makevn/common.sh"
source "${ROOT}/libexec/makevn/commands/maven.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "${tmp}"' EXIT
export MAKEVN_LIBEXEC_DIR="${ROOT}/libexec/makevn"
export MAKEVN_TEST_IMPACT_CAPTURE=true
export TEST_FIXTURE="${tmp}"
unset LOCAL_CONTAINERS MAKEVN_COMPOSE_PROJECT_SCOPE MAKEVN_INHERITED_COMPOSE_SCOPE
mkdir -p "${tmp}/src/test/java/example" "${tmp}/.makevn"
printf 'MAKEVN_COMPOSE_PROJECT_SCOPE=worktree\nMAKEVN_COMPOSE_FILE=%q\nMAKEVN_LOCAL_CONTAINERS=TRUE\n' \
  "${tmp}/compose.yml" > "${tmp}/.makevn/config"
printf '<project/>\n' > "${tmp}/pom.xml"
printf '<settings/>\n' > "${tmp}/settings.xml"
export MAVEN_ARGS="--settings '${tmp}/settings.xml' --global-settings '${tmp}/settings.xml'"
printf 'package example;\n' > "${tmp}/src/test/java/example/OwnersIT.java"
cat > "${tmp}/runtime" <<'EOF'
#!/usr/bin/env bash
case "$1" in
  --makevn-runtime-config)
    source "$3/.makevn/config"
    value="${MAKEVN_RUN_LOCAL_CONTAINERS-${LOCAL_CONTAINERS-${MAKEVN_LOCAL_CONTAINERS-}}}"
    if [[ "$2" == local-containers-env ]]; then
      printf 'LOCAL_CONTAINERS=%s\n' "${value}"
    else
      printf '%s\n' "${value}"
    fi
    ;;
  --makevn-maven-run-options)
    shift
    printf '%s\0' "$@"
    ;;
  *) printf 'MONGODB_HOST_PORT=53974\nKAFKA_HOST_PORT=53975\n' ;;
esac
EOF
chmod +x "${tmp}/runtime"
touch "${tmp}/compose.yml"
MAKEVN_RUST_RUNTIME="${tmp}/runtime" MAKEVN_COMPOSE_PROJECT_SCOPE=worktree makevn_load_isolated_ports "${tmp}" "${tmp}/compose.yml"
[[ "${MAKEVN_ISOLATED_PORTS_LOADED}" == 'MONGODB_HOST_PORT=53974 KAFKA_HOST_PORT=53975' ]]
[[ "${MONGODB_HOST_PORT}" == 53974 && "${KAFKA_HOST_PORT}" == 53975 ]]
MAKEVN_COMPOSE_PROJECT_SCOPE=compose makevn_load_isolated_ports "${tmp}" "${tmp}/compose.yml"
[[ -z "${MAKEVN_ISOLATED_PORTS_LOADED}" ]]
export MAKEVN_RUST_RUNTIME="${tmp}/runtime"
export MONGODB_HOST_PORT=31010
cat > "${tmp}/mvn" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" > "${TEST_FIXTURE}/args"
printf '%s\n' "${MONGODB_HOST_PORT}" > "${TEST_FIXTURE}/port"
printf '%s\n' "${LOCAL_CONTAINERS-unset}" > "${TEST_FIXTURE}/local-containers"
mkdir -p "${TEST_FIXTURE}/target/failsafe-reports"
printf '<testsuite><testcase classname="example.OwnersIT" name="works"/></testsuite>\n' > "${TEST_FIXTURE}/target/failsafe-reports/TEST-example.OwnersIT.xml"
printf '<failsafe-summary result="0"><completed>1</completed><errors>0</errors><failures>0</failures><skipped>0</skipped></failsafe-summary>\n' > "${TEST_FIXTURE}/target/failsafe-reports/failsafe-summary.xml"
EOF
chmod +x "${tmp}/mvn"
makevn_select_daemon() { printf "false\n"; }
makevn_verify_requires_boot_docker() { return 1; }
makevn_maven_executable() { printf '%s\n' "${tmp}/mvn"; }
makevn_maven_cli_flags_for_command() { :; }
makevn_maven_prop_flags_for_command() { :; }
makevn_detect_boot_module_name() { :; }
makevn_test_process_preflight() { :; }
makevn_kafka_preflight() { :; }
makevn_effective_java_home() { printf '%s\n' "${tmp}"; }
makevn_check_maven_command() { :; }
makevn_testcontainers_command() { return 1; }
(cmd_test "${tmp}" --name OwnersIT -- -DMONGODB_HOST_PORT=private-value -DUNRELATED_HOST_PORT=secret-value) > "${tmp}/output"
grep -Fxq 'local_containers: true' "${tmp}/.makevn/logs/test-OwnersIT.log"
grep -Fxq 'port_override: MONGODB_HOST_PORT' "${tmp}/.makevn/logs/test-OwnersIT.log"
! grep -Fq 'private-value' "${tmp}/.makevn/logs/test-OwnersIT.log"
! grep -Fq 'UNRELATED_HOST_PORT' "${tmp}/.makevn/logs/test-OwnersIT.log"
grep -Fq -- '-Dit.test=example.OwnersIT' "${tmp}/args"
[[ "$(cat "${tmp}/port")" == 53974 ]]
[[ "$(cat "${tmp}/local-containers")" == TRUE ]]
grep -Fxq 'isolated_ports: MONGODB_HOST_PORT=53974 KAFKA_HOST_PORT=53975' "${tmp}/.makevn/logs/test-OwnersIT.log"

(LOCAL_CONTAINERS=FALSE cmd_test "${tmp}" --name OwnersIT) > "${tmp}/output"
[[ "$(cat "${tmp}/port")" == 53974 ]]
[[ "$(cat "${tmp}/local-containers")" == FALSE ]]
grep -Fxq 'local_containers: false' "${tmp}/.makevn/logs/test-OwnersIT.log"

(LOCAL_CONTAINERS=FALSE MAKEVN_RUN_LOCAL_CONTAINERS=true cmd_test "${tmp}" --name OwnersIT) > "${tmp}/output"
[[ "$(cat "${tmp}/local-containers")" == true ]]
(LOCAL_CONTAINERS=FALSE MAKEVN_RUN_LOCAL_CONTAINERS= cmd_test "${tmp}" --name OwnersIT) > "${tmp}/output"
[[ -z "$(cat "${tmp}/local-containers")" ]]

(makevn_load_config "${tmp}"; cmd_verify_it "${tmp}") > "${tmp}/output"
[[ "$(cat "${tmp}/port")" == 53974 ]]
[[ "$(cat "${tmp}/local-containers")" == TRUE ]]
grep -Fxq 'local_containers: true' "${tmp}/.makevn/logs/verify-it.log"

mkdir -p "${tmp}/src/test/java/other"
printf 'package other;\n' > "${tmp}/src/test/java/other/OwnersIT.java"
rm "${tmp}/args"
if (cmd_test "${tmp}" --name OwnersIT) > "${tmp}/output" 2>&1; then
  printf 'Ambiguous simple selector unexpectedly succeeded\n' >&2
  exit 1
fi
[[ ! -e "${tmp}/args" ]]

(cmd_test "${tmp}" --name example.OwnersIT) > "${tmp}/output"
grep -Fq -- '-Dit.test=example.OwnersIT' "${tmp}/args"
[[ "$(cat "${tmp}/port")" == 53974 ]]
printf 'Port injection regression passed\n'
