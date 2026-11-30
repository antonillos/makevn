#!/usr/bin/env bash
set -euo pipefail
ROOT="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT_DIR="${ROOT}/libexec/makevn"
source "${SCRIPT_DIR}/common.sh"
source "${SCRIPT_DIR}/commands/changes.sh"

repo="$(mktemp -d)"
trap 'rm -rf "${repo}"' EXIT
tests="${repo}/app/src/test/java/example"
mkdir -p "${tests}"
printf '<project><modules><module>app</module></modules></project>\n' > "${repo}/pom.xml"
printf '<project><artifactId>app</artifactId></project>\n' > "${repo}/app/pom.xml"
printf 'class AlphaTest {}\n' > "${tests}/AlphaTest.java"
git -C "${repo}" init -q
git -C "${repo}" add .
git -C "${repo}" -c user.name=Test -c user.email=test@example.test commit --no-gpg-sign -qm fixture

makevn_maven_executable() { printf '/fixture/maven\n'; }
makevn_effective_java_home() { printf '/fixture/jdk\n'; }
makevn_effective_local_containers() { :; }
makevn_maven_cli_flags_for_command() { printf '%s\n' '-B -Pfixture'; }
makevn_maven_prop_flags_for_command() { :; }
makevn_append_coverage_cli_flags() { printf '%s\n' "$2"; }
makevn_append_coverage_prop_flags() { printf '%s\n' "$2"; }
makevn_frontend_owns_loader() { return 0; }
makevn_verify_requires_boot_docker() { [[ "${docker_required:-false}" == true ]]; }
cmd_docker_ps_required() { return 23; }
makevn_run_logged_in_context() {
  printf '%s\n' "$@" > "${repo}/maven-args"
  [[ "${maven_status:-0}" == 0 ]] || return "${maven_status}"
  [[ "${skip_reports:-false}" != true ]] || return 0
  local expected target
  for expected in surefire-reports:AlphaTest failsafe-reports:BetaIT; do
    target="${repo}/app/target/${expected%:*}"
    mkdir -p "${target}"
    printf '<testsuite><testcase classname="example.%s"/></testsuite>\n' "${expected#*:}" > "${target}/TEST-example.${expected#*:}.xml"
  done
}

cmd_verify_changes_preview "${repo}" --base HEAD --changed-tests > "${repo}/preview"
grep -Fq 'No supported changed test classes found' "${repo}/preview"
[[ ! -f "${repo}/maven-args" ]]
printf '\n<!-- edited root POM -->\n' >> "${repo}/pom.xml"
printf '\n// edited test\n' >> "${tests}/AlphaTest.java"
printf 'class BetaIT {}\n' > "${tests}/BetaIT.java"
printf 'class Support {}\n' > "${tests}/Support.java"
cmd_verify_changes_preview "${repo}" --base HEAD > "${repo}/preview"
grep -Fq 'requires exhaustive scope' "${repo}/preview"
grep -Fq -- '--changed-tests' "${repo}/preview"
cmd_verify_changes_preview "${repo}" --base HEAD --changed-tests > "${repo}/preview"
grep -Fq $'app\texample.AlphaTest,example.BetaIT' "${repo}/preview"

if (cmd_verify_changes "${repo}" --changed-tests --exhaustive) >/dev/null 2>&1; then exit 1; fi
rc=0
docker_required=true cmd_verify_changes "${repo}" --base HEAD --changed-tests || rc=$?
[[ "${rc}" == 23 && ! -f "${repo}/maven-args" ]]
cmd_verify_changes "${repo}" --base HEAD --changed-tests
grep -Fxq -- '-Pfixture' "${repo}/maven-args"
grep -Fxq -- '-am' "${repo}/maven-args"
grep -Fxq -- 'post-integration-test' "${repo}/maven-args"
grep -Fxq -- '-Dtest=example.AlphaTest' "${repo}/maven-args"
grep -Fxq -- '-Dit.test=example.BetaIT' "${repo}/maven-args"
[[ ! -e "$(makevn_scoped_coverage_state "${repo}")/run.json" ]]
rc=0
maven_status=17 cmd_verify_changes "${repo}" --base HEAD --changed-tests || rc=$?
[[ "${rc}" == 17 ]]
rm -rf "${repo}/app/target"
rc=0
skip_reports=true cmd_verify_changes "${repo}" --base HEAD --changed-tests > "${repo}/missing" 2>&1 || rc=$?
[[ "${rc}" == 1 ]]
grep -Fq 'No fresh executed-test evidence for: example.AlphaTest,example.BetaIT' "${repo}/missing"

printf '<project><profiles><profile><id>extra</id><modules><module>app</module></modules></profile></profiles></project>\n' > "${repo}/pom.xml"
for command in cmd_verify_changes_preview cmd_verify_changes; do
  rc=0
  "${command}" "${repo}" --base HEAD --changed-tests > "${repo}/unresolved" 2>&1 || rc=$?
  [[ "${rc}" == 3 ]]
  grep -Fq 'Changed tests require a statically declared Maven reactor' "${repo}/unresolved"
done
