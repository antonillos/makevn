#!/usr/bin/env bash

source "${SCRIPT_DIR}/commands/test_impact.sh"
source "${SCRIPT_DIR}/commands/focused_coverage_gate.sh"

makevn_collect_focused_plan() {
  local changed_paths="$1" git_root="$2" comparison_base="$3" purpose="$4" rc=0
  local java_home
  java_home="$(makevn_effective_java_home "${git_root}" code "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}")" || java_home=''
  export MAKEVN_TEST_IMPACT_JAVA="${java_home}/bin/java"
  MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN="$(printf '%s\n' "${changed_paths}" | python3 "${SCRIPT_DIR}/common/changes_scope.py" "${git_root}" "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "${comparison_base}" --focused-plan)" || rc=$?
  if [[ "${rc}" == 3 && "${purpose}" == preview ]]; then
    MAKEVN_VERIFY_CHANGES_SCOPE_REQUIRED=true
    return 0
  fi
  [[ "${rc}" == 0 ]] || makevn_die "Focused planning did not produce a safe plan; inspect diagnostics before verification."
  if [[ -n "${MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN}" ]]; then
    MAKEVN_VERIFY_CHANGES_MODULE_SELECTION="$(printf '%s\n' "${MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN}" | cut -f1 | paste -sd, -)"
  fi
  MAKEVN_VERIFY_CHANGES_SELECTED_PLAN="$(printf '%s\n' "${changed_paths}" | MAKEVN_CHANGES_EXPLAIN=false python3 "${SCRIPT_DIR}/common/changes_scope.py" "${git_root}" "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "${comparison_base}" --selected-plan)" || return $?
}

makevn_read_comparison_option() {
  [[ $# -ge 2 && -n "$2" ]] || makevn_die "$1 requires a value"
  case "$1" in
    --comparison)
      case "$2" in
        merge_base|direct|staged|worktree|merge_result) MAKEVN_CHANGES_COMPARISON="$2" ;;
        *) makevn_die "Unknown change comparison: $2" ;;
      esac
      ;;
    --head) MAKEVN_CHANGES_HEAD="$2" ;;
  esac
}

makevn_changes_mode() {
  local explicit_mode=''
  MAKEVN_CHANGES_BASE=''
  MAKEVN_VERIFY_CHANGES_MODE=focused
  MAKEVN_VERIFY_CHANGES_MODE_ARGS=0
  export MAKEVN_TEST_IMPACT_CAPTURE=false
  export MAKEVN_CHANGES_EXPLAIN=false
  MAKEVN_CHANGES_DIAGRAM=false
  MAKEVN_DEFER_GLOBAL_COVERAGE=false
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --comparison|--head)
        makevn_read_comparison_option "$@" || return $?
        MAKEVN_VERIFY_CHANGES_MODE_ARGS=$((MAKEVN_VERIFY_CHANGES_MODE_ARGS + 2))
        shift 2
        continue
        ;;
      --base)
        [[ $# -ge 2 && -n "$2" ]] || makevn_die "--base requires a commit reference"
        MAKEVN_CHANGES_BASE="$2"
        MAKEVN_VERIFY_CHANGES_MODE_ARGS=$((MAKEVN_VERIFY_CHANGES_MODE_ARGS + 2))
        shift 2
        continue
        ;;
      --explain) MAKEVN_CHANGES_EXPLAIN=true ;;
      --diagram) MAKEVN_CHANGES_DIAGRAM=true ;;
      --record-test-impact) MAKEVN_TEST_IMPACT_CAPTURE=true ;;
      --defer-global-coverage) MAKEVN_DEFER_GLOBAL_COVERAGE=true ;;
      --focused|--exhaustive|--changed-tests)
        if [[ -n "${explicit_mode}" && "${explicit_mode}" != "$1" &&
              "${explicit_mode} $1" == *--changed-tests* ]]; then
          makevn_die "--changed-tests cannot be combined with --focused or --exhaustive"
        fi
        explicit_mode="$1"
        MAKEVN_VERIFY_CHANGES_MODE="${1#--}"
        ;;
      *) break ;;
    esac
    MAKEVN_VERIFY_CHANGES_MODE_ARGS=$((MAKEVN_VERIFY_CHANGES_MODE_ARGS + 1))
    shift
  done
  [[ "${MAKEVN_TEST_IMPACT_CAPTURE}" != true || "${MAKEVN_VERIFY_CHANGES_MODE}" == focused ]] || makevn_die "--record-test-impact requires focused mode"
  makevn_validate_deferred_global_coverage
}

makevn_run_changed_tests_stage() (
  local repo_root="$1" owner tests stamp selected='' rc=0
  local base="${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}"
  local -a reactor=(-pl "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" -am)
  makevn_validate_focused_flags ${cli_flags[@]+"${cli_flags[@]}"} ${prop_flags[@]+"${prop_flags[@]}"}
  if [[ "${MAKEVN_RUN_MANAGED_IT:-}" != true && -z "${MAKEVN_EXECUTION_COMPOSE_FILE:-}" ]] &&
    makevn_verify_requires_boot_docker "${repo_root}"; then
    cmd_docker_ps_required "${repo_root}" || return $?
  fi
  while IFS=$'\t' read -r owner tests; do
    selected="${selected:+${selected},}${tests}"
  done <<< "${MAKEVN_VERIFY_CHANGES_STAGE_PLAN}"
  makevn_focused_test_selection "${base}" "${selected}" || return $?
  stamp="$(mktemp "${TMPDIR:-/tmp}/makevn-changed-tests.XXXXXX")" || return $?
  trap 'rm -f "${stamp}"' EXIT
  MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" code "${base}" verify-changes verify-changes changed-tests \
    "${verify_args[@]}" ${cli_flags[@]+"${cli_flags[@]}"} -f "${base}/pom.xml" "${reactor[@]}" post-integration-test \
    ${prop_flags[@]+"${prop_flags[@]}"} -DskipTests=false -DskipUTs=false -DskipITs=false -Dmaven.test.failure.ignore=false \
    -Dmaven.build.cache.enabled=false "${MAKEVN_FOCUSED_SELECTION[@]}" || return $?
  while IFS=$'\t' read -r owner tests; do
    python3 "${SCRIPT_DIR}/common/selected_test_reports.py" "${base}/${owner}" "${tests}" "${stamp}" || rc=$?
  done <<< "${MAKEVN_VERIFY_CHANGES_STAGE_PLAN}"
  return "${rc}"
)

makevn_print_focused_changes_plan() {
  local owner tests
  makevn_print_item "mode" "focused (not a full integration or global coverage gate)"
  makevn_print_deferred_global_coverage
  if [[ "${MAKEVN_TEST_IMPACT_CAPTURE:-false}" == true ]]; then
    makevn_print_item "test impact capture" "complete suite followed by isolated per-test-class verification; JDK 17+ and standard single-module Java layout required"
  fi
  makevn_print_item "prepare" "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION} plus dependencies: package without UT/IT"
  if [[ "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" != . ]]; then
    makevn_print_item "selection" "static affected modules and their upstream dependencies; complete suites"
    makevn_print_item "reactor verification" "complete suites in selected modules and dependencies together with -am; consumes reactor artifacts"
    return 0
  fi
  makevn_print_item "selection" "static dependencies enriched by real executions; complete owner suites when impact is uncertain"
  while IFS=$'\t' read -r owner tests; do
    [[ -n "${owner}" ]] || continue
    makevn_print_item "verify ${owner}" "${tests/\*/entire module suite}; without -am"
  done <<< "${MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN}"
}

makevn_focused_changes_phase() (
  local repo_root="$1" phase="$2" started="${SECONDS}" rc=0
  shift 2
  local index="${MAKEVN_FOCUSED_PHASE_INDEX}"
  [[ -z "${MAKEVN_BACKEND_METADATA_OUT:-}" ]] || : > "${MAKEVN_BACKEND_METADATA_OUT}"
  [[ -z "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]] || : > "${MAKEVN_BACKEND_DETAIL_OUT}"
  if MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" code "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "verify-changes-${index}" verify-changes "${phase}" "$@"; then rc=0; else rc=$?; fi
  if [[ "${rc}" == 0 ]]; then
    makevn_require_focused_test_reports || rc=$?
  fi
  makevn_archive_selected_test "${repo_root}" "${phase}" "${rc}" "$((SECONDS - started))" verify-changes
  exit "${rc}"
)

makevn_run_focused_changes() (
  local repo_root="$1" owner tests compose_file
  compose_file="$(makevn_boot_compose_file_path "${repo_root}" || true)"
  makevn_load_isolated_ports "${repo_root}" "${compose_file}" || return $?
  local MAKEVN_FOCUSED_PHASE_INDEX=1
  makevn_focused_coverage_gate_flags
  local -a base_args=("${verify_args[@]}" ${cli_flags[@]+"${cli_flags[@]}"} -f "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}/pom.xml" ${prop_flags[@]+"${prop_flags[@]}"} -Dmaven.build.cache.enabled=false -Dmaven.test.failure.ignore=false ${MAKEVN_FOCUSED_COVERAGE_GATE_FLAGS[@]+"${MAKEVN_FOCUSED_COVERAGE_GATE_FLAGS[@]}"})
  makevn_focused_changes_phase "${repo_root}" "prepare dependencies (no tests)" "${base_args[@]}" -pl "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" -am package -DskipTests=true -DskipUTs=true -DskipITs=true || return $?
  makevn_scoped_coverage_checkpoint "${repo_root}" || return $?
  makevn_validate_prepared_impact "${repo_root}" || return $?
  if [[ "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" != . ]]; then
    MAKEVN_FOCUSED_PHASE_INDEX=$((MAKEVN_FOCUSED_PHASE_INDEX + 1))
    makevn_verify_changes_reactor "${repo_root}" "${base_args[@]}"
    return $?
  fi
  local capture_stamp
  capture_stamp="$(mktemp "$(makevn_state_dir "${repo_root}")/impact-suite.XXXXXX")"
  trap 'rm -f "${capture_stamp}"' EXIT
  while IFS=$'\t' read -r owner tests; do
    [[ -n "${owner}" ]] || continue
    MAKEVN_FOCUSED_PHASE_INDEX=$((MAKEVN_FOCUSED_PHASE_INDEX + 1))
    makevn_verify_focused_owner "${repo_root}" "${owner}" "${tests}" "${base_args[@]}" || return $?
  done <<< "${MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN}"
  makevn_finish_test_impact_capture "${repo_root}" "${capture_stamp}" "${base_args[@]}"
)

makevn_verify_changes_reactor() { (
  local repo_root="$1" owner tests stamp
  shift
  stamp="$(mktemp "$(makevn_state_dir "${repo_root}")/reactor-tests.XXXXXX")"
  trap 'rm -f "${stamp}"' EXIT
  makevn_focused_changes_phase "${repo_root}" "verify reactor suites" "$@" -pl "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" -am verify -DskipTests=false -DskipUTs=false -DskipITs=false || return $?
  while IFS=$'\t' read -r owner tests; do
    [[ -n "${owner}" && "${tests}" != '*' ]] || continue
    local MAKEVN_FOCUSED_SELECTED_TESTS="${tests}" MAKEVN_FOCUSED_REPORT_STAMP="${stamp}" MAKEVN_FOCUSED_REPORT_MODULE="${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}/${owner}"
    makevn_require_focused_test_reports || return $?
  done <<< "${MAKEVN_VERIFY_CHANGES_SELECTED_PLAN:-}"
)
}

makevn_verify_focused_owner() {
  local repo_root="$1" owner="$2" tests="$3"
  shift 3
  makevn_focused_test_selection "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}/${owner}" "${tests}" || return $?
  local stamp rc=0
  stamp="$(mktemp "$(makevn_state_dir "${repo_root}")/verify-changes-tests.XXXXXX")"
  local MAKEVN_FOCUSED_SELECTED_TESTS='' MAKEVN_FOCUSED_REPORT_STAMP="${stamp}" MAKEVN_FOCUSED_REPORT_MODULE="${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}/${owner}"
  if [[ "${tests}" != '*' ]]; then
    MAKEVN_FOCUSED_SELECTED_TESTS="${tests}"
  fi
  if makevn_focused_changes_phase "${repo_root}" "verify ${owner} (${tests})" "$@" -pl "${owner}" "${MAKEVN_TEST_IMPACT_REPLAY_GOAL:-verify}" -DskipTests=false -DskipUTs=false -DskipITs=false ${MAKEVN_FOCUSED_SELECTION[@]+"${MAKEVN_FOCUSED_SELECTION[@]}"}; then rc=0; else rc=$?; fi
  rm -f "${stamp}"
  return "${rc}"
}

makevn_focused_test_selection() {
  MAKEVN_FOCUSED_SELECTION=()
  [[ "$2" != '*' ]] || return 0
  local flags flag
  flags="$(python3 "${SCRIPT_DIR}/common/selected_test_reports.py" --flags "$1" "$2")" || return $?
  while IFS= read -r flag; do MAKEVN_FOCUSED_SELECTION+=("${flag}"); done <<< "${flags}"
}

makevn_require_focused_test_reports() {
  [[ -n "${MAKEVN_FOCUSED_SELECTED_TESTS:-}" ]] || return 0
  python3 "${SCRIPT_DIR}/common/selected_test_reports.py" "${MAKEVN_FOCUSED_REPORT_MODULE}" "${MAKEVN_FOCUSED_SELECTED_TESTS}" "${MAKEVN_FOCUSED_REPORT_STAMP}" "${repo_root}"
}

makevn_validate_focused_flags() {
  local arg
  for arg in "$@"; do
    case "${arg}" in
      -am|--also-make|-amd|--also-make-dependents|-pl*|--projects*|-f|--file*|-rf*|--resume-from*|-N|--non-recursive|-Dtest*|-Dit.test*|-Dmaven.test.skip*)
        makevn_die "Focused verification cannot honor scope-changing configured flag ${arg}; use --exhaustive."
        ;;
    esac
  done
}

makevn_print_pr_impact_diagram() {
  [[ "${MAKEVN_CHANGES_DIAGRAM:-false}" == true ]] || return 0
  local output='' diagram plan=''
  if [[ "${MAKEVN_MCP_INSPECTION:-}" != 1 ]]; then
    output="$(makevn_state_dir "$1")/reports/verify-changes/impact.md"
  fi
  [[ "${MAKEVN_VERIFY_CHANGES_MODE}" != focused ]] || plan="${MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN:-}"
  diagram="$(printf '%s\0%s\0%s' "${MAKEVN_VERIFY_CHANGES_INPUTS:-}" "${plan}" "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION:-}" |
    python3 "${SCRIPT_DIR}/common/pr_impact_diagram.py" "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}" \
      "${MAKEVN_VERIFY_CHANGES_MODE}" "${MAKEVN_VERIFY_CHANGES_SCOPE_REQUIRED:-false}" "${output}")" || return $?
  if [[ "${MAKEVN_MCP_INSPECTION:-}" == 1 ]]; then
    printf 'MAKEVN_PR_DIAGRAM_JSON=%s\n' "${diagram}"
  else
    makevn_print_detail_line "PR diagram: ${output} (copy the Markdown into the PR description)"
  fi
}
