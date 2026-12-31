#!/usr/bin/env bash
set -euo pipefail

ROOT="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT_DIR="${ROOT}/libexec/makevn"
source "${SCRIPT_DIR}/common.sh"
source "${SCRIPT_DIR}/commands/changes.sh"
source "${SCRIPT_DIR}/commands/maven.sh"
source "${SCRIPT_DIR}/commands/mutation.sh"

tmp="$(mktemp -d)"
trap 'rm -rf "${tmp}"' EXIT
repo="${tmp}/project"
test_dir="${repo}/src/test/java/example"
mkdir -p "${test_dir}" "${repo}/.makevn"
printf '<project/>\n' > "${repo}/pom.xml"
printf 'package example;\nclass OwnersTest {}\n' > "${test_dir}/OwnersTest.java"
printf 'package example;\nclass OwnersIT {}\n' > "${test_dir}/OwnersIT.java"

assert_no_it() {
  if "$@"; then
    printf 'Unexpected integration-test selection for %s\n' "$*" >&2
    exit 1
  fi
}

makevn_selected_tests_include_it "${repo}" MissingTest 'OwnersIT$Nested#works'
assert_no_it makevn_selected_tests_include_it "${repo}" 'OwnersTest#works' MissingTest
mkdir "${tmp}/empty"
assert_no_it makevn_selected_tests_include_it "${tmp}/empty" OwnersIT

makevn_changes_mode --comparison direct --head candidate --base parent --focused -- -DskipTests
[[ "${MAKEVN_CHANGES_COMPARISON}:${MAKEVN_CHANGES_HEAD}:${MAKEVN_CHANGES_BASE}" == direct:candidate:parent ]]
[[ "${MAKEVN_VERIFY_CHANGES_MODE_ARGS}" == 7 ]]
if (makevn_changes_mode --comparison unknown) 2>"${tmp}/error"; then exit 1; fi
grep -Fq 'Unknown change comparison: unknown' "${tmp}/error"
if (makevn_changes_mode --head) 2>"${tmp}/error"; then exit 1; fi
grep -Fq -- '--head requires a value' "${tmp}/error"
if (makevn_changes_mode --base '') 2>"${tmp}/error"; then exit 1; fi
grep -Fq -- '--base requires a commit reference' "${tmp}/error"
if (makevn_changes_mode --focused --changed-tests) 2>"${tmp}/error"; then exit 1; fi
grep -Fq -- '--changed-tests cannot be combined' "${tmp}/error"
if (makevn_changes_mode --changed-tests --exhaustive) 2>"${tmp}/error"; then exit 1; fi
grep -Fq -- '--changed-tests cannot be combined' "${tmp}/error"

MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH="${repo}"
MAKEVN_VERIFY_CHANGES_MODULE_SELECTION=.
MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN=$'.\tOwnersTest'
assert_no_it makevn_changes_include_it "${repo}"
MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN=$'.\t*'
makevn_changes_include_it "${repo}"

makevn_changes_mode --changed-tests
MAKEVN_VERIFY_CHANGES_STAGE_PLAN=$'.\tOwnersIT'
makevn_changes_include_it "${repo}"
MAKEVN_VERIFY_CHANGES_STAGE_PLAN=$'.\tOwnersTest'
assert_no_it makevn_changes_include_it "${repo}"

makevn_changes_mode --exhaustive
MAKEVN_VERIFY_CHANGES_SRC_FILES=''
MAKEVN_VERIFY_CHANGES_TEST_FILES="${test_dir}/OwnersTest.java"
makevn_changes_include_it "${repo}"

unset MAKEVN_MUTATION_GOAL
[[ "$(makevn_mutation_goal_for_project "${repo}" "${repo}")" == pitest:mutationCoverage ]]
cat > "${repo}/pom.xml" <<'EOF'
<project><build><plugins><plugin>
  <artifactId>pitest-maven</artifactId>
  <executions><execution><goals><goal>run</goal></goals></execution></executions>
</plugin></plugins></build></project>
EOF
[[ "$(makevn_mutation_goal_for_project "${repo}" "${repo}")" == pitest:run ]]
printf 'MAKEVN_MUTATION_GOAL=pitest:pit\n' > "${repo}/.makevn/config"
[[ "$(makevn_mutation_goal_for_project "${repo}" "${repo}")" == pitest:pit ]]

printf 'Change mode, integration selection, and mutation goal regressions passed\n'
