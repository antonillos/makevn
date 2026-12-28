#!/usr/bin/env bash
set -euo pipefail
ROOT="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "${ROOT}/libexec/makevn/common.sh"
source "${ROOT}/libexec/makevn/commands/maven.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "${tmp}"' EXIT
export MAKEVN_BACKEND_PHASE_DIR="${tmp}/phases"
export MAKEVN_BACKEND_METADATA_OUT="${tmp}/active"
export MAKEVN_BACKEND_DETAIL_OUT="${tmp}/detail"
mkdir "${MAKEVN_BACKEND_PHASE_DIR}"
makevn_run_selected_test() {
  local name="$2"
  printf '%s\n' "${name}" >> "${tmp}/executed"
  printf 'command=test\nrepo=%s\ncwd=%s\nlog_path=/log/%s\nrelative_log_path=%s.log\ncommand_display=makevn test\ntitle=test %s\n' "$1" "$1" "${name}" "${name}" "${name}" > "${MAKEVN_BACKEND_METADATA_OUT}"
  printf 'Details %s\n' "${name}" > "${MAKEVN_BACKEND_DETAIL_OUT}"
  [[ "${name}" != Fail ]]
}
if cmd_test "${tmp}" --name First,Fail,Last > "${tmp}/out"; then exit 1; fi
[[ "$(cat "${tmp}/executed")" == $'First\nFail\nLast' ]]
for i in 1 2 3; do [[ -f "${MAKEVN_BACKEND_PHASE_DIR}/${i}" ]]; done
grep -q 'title=test First' "${MAKEVN_BACKEND_PHASE_DIR}/1"
grep -q 'relative_log_path=First.log' "${MAKEVN_BACKEND_PHASE_DIR}/1"
grep -q 'exit_code=1' "${MAKEVN_BACKEND_PHASE_DIR}/2"
grep -q 'exit_code=0' "${MAKEVN_BACKEND_PHASE_DIR}/3"
grep -q 'Details First' "${MAKEVN_BACKEND_PHASE_DIR}/1.detail"
grep -q '3 attempted, 2 succeeded, 1 failed' "${MAKEVN_BACKEND_PHASE_DIR}/4"
rm -f "${tmp}/executed"
cmd_test "${tmp}" --name First,Last > "${tmp}/success"
grep -q '2 attempted, 2 succeeded, 0 failed' "${tmp}/success"
# Exercise the real selection and evidence path with a recording backend.
source "${ROOT}/libexec/makevn/common/java_maven.sh"
printf '<project/>\n' > "${tmp}/pom.xml"
for file in a/First a/Last a/OneIT a/TwoIT b/Other; do
  dir="${tmp}/${file%/*}/src/test/java/example"
  mkdir -p "${dir}"
  printf 'package example;\n' > "${dir}/${file#*/}.java"
done
makevn_load_profile() { :; }
makevn_effective_local_containers() { :; }
makevn_maven_executable() { echo mock; }
makevn_maven_daemon() { echo mock; }
makevn_append_mvnd_args() { :; }
makevn_maven_cli_flags_for_command() { :; }
makevn_maven_prop_flags_for_command() { :; }
makevn_detect_boot_module_name() { echo a; }
makevn_run_logged_in_context() {
  printf '%s\n' "$*" >> "${tmp}/calls"
  local reports="${module_base_path}/target/${reports_dir}" name
  mkdir -p "${reports}"
  for name in ${maven_selector//,/ }; do
    if [[ "${omit:-}" == "${name}" ]]; then continue; fi
    printf '<testsuite><testcase classname="%s" name="works"/></testsuite>\n' "${name}" > "${reports}/TEST-${name}.xml"
  done
  printf '<failsafe-summary result="0">\n<completed>2</completed>\n<errors>0</errors>\n<failures>0</failures>\n<skipped>0</skipped>\n</failsafe-summary>\n' > "${reports}/failsafe-summary.xml"
}
cmd_test "${tmp}" --name First,Last,OneIT,TwoIT,Other > "${tmp}/batch"
[[ "$(wc -l < "${tmp}/calls")" -eq 3 ]]
grep -q -- '-Dtest=example.First,example.Last' "${tmp}/calls"
grep -q -- '-Dit.test=example.OneIT,example.TwoIT' "${tmp}/calls"
if omit=example.Last cmd_test "${tmp}" --name First,Last > "${tmp}/missing" 2>&1; then exit 1; fi
grep -q 'Missing batch evidence: example.Last' "${tmp}/missing"
printf 'Multi-test history regression passed\n'
