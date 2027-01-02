#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "${ROOT_DIR}/libexec/makevn/common.sh"
source "${ROOT_DIR}/libexec/makevn/commands/maven.sh"

# Exercise the public test command's argument parsing without running Maven.
makevn_run_maven_goal() {
  [[ "$#" -eq "$expected_count" ]] || return 1
  [[ "$1" == 'root with spaces' && "$2" == test && "$3" == test && "$4" == test ]] || return 1
  if [[ "$expected_count" -gt 4 ]]; then
    [[ "$5" == '-Dvalue=two words' && "$6" == '' && "$7" == '-Dother=true' ]] || return 1
  fi
  return 0
}

expected_count=4
cmd_test 'root with spaces'
cmd_test 'root with spaces' --
expected_count=7
cmd_test 'root with spaces' -- '-Dvalue=two words' '' '-Dother=true'
# The native planner writes NUL-delimited arguments, including empty values.
MAKEVN_RUST_RUNTIME="${BASH:-bash}"
maven_args=()
makevn_read_maven_plan -c 'printf "%s\\0" mvn "" "-Dmessage=two words"'
[[ ${#maven_args[@]} -eq 3 ]]
[[ "${maven_args[0]}" == mvn && "${maven_args[1]}" == '' && "${maven_args[2]}" == '-Dmessage=two words' ]]

rc=0
makevn_read_maven_plan -c 'printf "%s\\0" partial; exit 17' || rc=$?
[[ "${rc}" -eq 17 && "${maven_args[0]}" == partial ]]
if (makevn_read_maven_plan -c 'true') 2>/dev/null; then
  printf 'Expected an empty planner response to fail\n' >&2
  exit 1
fi
if (makevn_read_maven_plan -c 'printf partial') 2>/dev/null; then
  printf 'Expected a malformed planner response to fail\n' >&2
  exit 1
fi
# Fast selected tests require compiled output, with an additional boot check for ITs.
test_tmp="$(mktemp -d "${TMPDIR:-/tmp}/makevn-fast-test.XXXXXX")"
trap 'rm -rf "${test_tmp}"' EXIT
maven_base_path="${test_tmp}"
module_base_path="${test_tmp}/module"
boot_module=boot
test_name=ExampleTest
fast_mode=false
test_mode=unit
makevn_check_fast_selected_test_classes module
fast_mode=true
if makevn_check_fast_selected_test_classes module 2>/dev/null; then
  printf 'Expected missing test classes to fail\n' >&2
  exit 1
fi
mkdir -p "${module_base_path}/target/test-classes"
makevn_check_fast_selected_test_classes module
test_mode=integration
if makevn_check_fast_selected_test_classes module 2>/dev/null; then
  printf 'Expected missing boot classes to fail\n' >&2
  exit 1
fi
mkdir -p "${maven_base_path}/${boot_module}/target/classes"
makevn_check_fast_selected_test_classes module
printf 'Empty test argument regression tests passed (Bash %s)\n' "$BASH_VERSION"
