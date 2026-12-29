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
mkdir -p "${tmp}/src/test/java/example"
printf '<project/>\n' > "${tmp}/pom.xml"
printf 'package example;\n' > "${tmp}/src/test/java/example/OwnersIT.java"
cat > "${tmp}/runtime" <<'EOF'
#!/usr/bin/env bash
printf 'MONGODB_HOST_PORT=53974\nKAFKA_HOST_PORT=53975\n'
EOF
chmod +x "${tmp}/runtime"
touch "${tmp}/compose.yml"
MAKEVN_RUST_RUNTIME="${tmp}/runtime" MAKEVN_COMPOSE_PROJECT_SCOPE=worktree makevn_load_isolated_ports "${tmp}" "${tmp}/compose.yml"
[[ "${MAKEVN_ISOLATED_PORTS_LOADED}" == 'MONGODB_HOST_PORT=53974 KAFKA_HOST_PORT=53975' ]]
[[ "${MONGODB_HOST_PORT}" == 53974 && "${KAFKA_HOST_PORT}" == 53975 ]]
MAKEVN_COMPOSE_PROJECT_SCOPE=compose makevn_load_isolated_ports "${tmp}" "${tmp}/compose.yml"
[[ -z "${MAKEVN_ISOLATED_PORTS_LOADED}" ]]
cat > "${tmp}/mvn" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" > "${TEST_FIXTURE}/args"
printf '%s\n' "${MONGODB_HOST_PORT}" > "${TEST_FIXTURE}/port"
mkdir -p "${TEST_FIXTURE}/target/failsafe-reports"
printf '<testsuite><testcase classname="example.OwnersIT" name="works"/></testsuite>\n' > "${TEST_FIXTURE}/target/failsafe-reports/TEST-example.OwnersIT.xml"
printf '<failsafe-summary result="0"><completed>1</completed><errors>0</errors><failures>0</failures><skipped>0</skipped></failsafe-summary>\n' > "${TEST_FIXTURE}/target/failsafe-reports/failsafe-summary.xml"
EOF
chmod +x "${tmp}/mvn"
makevn_load_isolated_ports() {
  export MONGODB_HOST_PORT=53974
  MAKEVN_ISOLATED_PORTS_LOADED=MONGODB_HOST_PORT=53974
}
makevn_select_daemon() { printf "false\n"; }
makevn_load_profile() { :; }
makevn_effective_local_containers() { :; }
makevn_maven_executable() { printf '%s\n' "${tmp}/mvn"; }
makevn_maven_cli_flags_for_command() { :; }
makevn_maven_prop_flags_for_command() { :; }
makevn_detect_boot_module_name() { :; }
makevn_test_process_preflight() { :; }
makevn_kafka_preflight() { :; }
makevn_effective_java_home() { printf '%s\n' "${tmp}"; }
makevn_check_maven_command() { :; }
makevn_testcontainers_command() { return 1; }
cmd_test "${tmp}" --name OwnersIT > "${tmp}/output"
grep -Fq -- '-Dit.test=example.OwnersIT' "${tmp}/args"
[[ "$(cat "${tmp}/port")" == 53974 ]]
grep -Fxq 'isolated_ports: MONGODB_HOST_PORT=53974' "${tmp}/.makevn/logs/test-OwnersIT.log"
printf 'Port injection regression passed\n'
