#!/usr/bin/env bash
set -euo pipefail

# shellcheck source=focused_changes.sh
source "${SCRIPT_DIR}/commands/focused_changes.sh"
source "${SCRIPT_DIR}/commands/scoped_coverage.sh"

makevn_resolve_exact_comparison() {
  local repo_root="$1" purpose="$2" result
  [[ -n "${MAKEVN_RUST_RUNTIME:-}" ]] || makevn_die "Exact comparisons require the MakeVN Rust runtime"
  result="$("${MAKEVN_RUST_RUNTIME}" --makevn-change-comparison "${repo_root}" "${MAKEVN_CHANGES_COMPARISON}" \
    "${MAKEVN_CHANGES_BASE}" "${MAKEVN_CHANGES_HEAD}" "${purpose}")" || return $?
  MAKEVN_EXACT_COMPARISON_BASE="${result%%$'\n'*}"
  MAKEVN_EXACT_COMPARISON_PATHS=""
  if [[ "${result}" == *$'\n'* ]]; then
    MAKEVN_EXACT_COMPARISON_PATHS="${result#*$'\n'}"
  fi
}

makevn_validate_requested_head() {
  [[ -n "${MAKEVN_CHANGES_HEAD:-}" ]] || return 0
  local repository="$1" expected actual
  expected="$(git -C "${repository}" rev-parse --verify --end-of-options "${MAKEVN_CHANGES_HEAD}^{commit}")" || return $?
  actual="$(git -C "${repository}" rev-parse --verify HEAD)" || return $?
  [[ "${expected}" == "${actual}" ]] || makevn_die "The comparison head must match the checkout HEAD"
}

makevn_use_exact_comparison() {
  [[ "${MAKEVN_CHANGES_COMPARISON:-merge_base}" != merge_base ]]
}

makevn_print_changes_base() {
  if makevn_use_exact_comparison; then
    makevn_print_detail_line "comparison mode: ${MAKEVN_CHANGES_COMPARISON}"
    makevn_print_detail_line "comparison base: ${MAKEVN_EXACT_COMPARISON_BASE}"
    return
  fi
  local repo_root="$1" parent_spec="$2" source=git-heuristic comparison
  [[ -z "${MAKEVN_CHANGES_BASE:-}" ]] || source=explicit
  comparison="$(git -C "${repo_root}" merge-base "${parent_spec%...HEAD}" HEAD)" || return $?
  makevn_print_detail_line "comparison reference: ${parent_spec%...HEAD}"
  makevn_print_detail_line "base source: ${source}"
  makevn_print_detail_line "comparison merge base: ${comparison}"
}

makevn_effective_coverage_threshold() {
  local repo_root="$1"

  makevn_load_config "${repo_root}"
  if [[ -n "${MAKEVN_MIN_COVERAGE_THRESHOLD:-}" ]]; then
    printf '%s\n' "${MAKEVN_MIN_COVERAGE_THRESHOLD}"
    return 0
  fi

  makevn_load_profile "${repo_root}"
  if [[ -n "${MAKEVN_PROFILE_COVERAGE_THRESHOLD:-}" ]]; then
    printf '%s\n' "${MAKEVN_PROFILE_COVERAGE_THRESHOLD}"
    return 0
  fi

  printf '%s\n' "90"
}

makevn_effective_coverage_changes_threshold() {
  local repo_root="$1"

  makevn_load_config "${repo_root}"
  if [[ -n "${MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD:-}" ]]; then
    printf '%s\n' "${MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD}"
    return 0
  fi

  makevn_load_profile "${repo_root}"
  if [[ -n "${MAKEVN_PROFILE_COVERAGE_CHANGES_THRESHOLD:-}" ]]; then
    printf '%s\n' "${MAKEVN_PROFILE_COVERAGE_CHANGES_THRESHOLD}"
    return 0
  fi

  printf '%s\n' "90"
}

makevn_jacoco_csv_has_classes() {
  local csv_path="$1"

  [[ -f "${csv_path}" ]] || return 1
  awk 'NR > 1 && $0 !~ /^[[:space:]]*$/ { found=1; exit } END { exit found ? 0 : 1 }' "${csv_path}"
}

makevn_require_jacoco_csv_classes() {
  local csv_path="$1"

  if ! makevn_jacoco_csv_has_classes "${csv_path}"; then
    makevn_die "JaCoCo report contains no classes or execution data: ${csv_path}. Run 'makevn profile refresh' after changing coverage configuration, then run a coverage-enabled verify flow such as 'makevn verify-ut-coverage' or 'makevn verify-it-coverage' before coverage analysis."
  fi
}

makevn_write_coverage_frontend_metadata() {
  local repo_root="$1"
  local maven_base_path="$2"

  makevn_write_backend_metadata \
    "${MAKEVN_BACKEND_METADATA_OUT:-}" \
    "coverage" \
    "${repo_root}" \
    "${maven_base_path}" \
    "" \
    "" \
    "makevn coverage" \
    "" \
    "coverage"
}

makevn_count_non_empty_lines() {
  local value="$1"

  printf '%s\n' "${value}" | sed '/^$/d' | wc -l | tr -d '[:space:]'
}

makevn_verify_changes_plan_path() {
  local repo_root="$1"

  printf '%s/verify-changes-plan.env\n' "$(makevn_state_dir "${repo_root}")"
}

makevn_clear_verify_changes_plan() {
  local repo_root="$1"
  local plan_path=""

  plan_path="$(makevn_verify_changes_plan_path "${repo_root}")"
  [[ -f "${plan_path}" ]] && rm -f "${plan_path}"
  return 0
}

makevn_write_verify_changes_plan() {
  [[ "${MAKEVN_MCP_INSPECTION:-}" != 1 ]] || return 0
  local repo_root="$1"
  local plan_path=""
  local tmp_path=""

  plan_path="$(makevn_verify_changes_plan_path "${repo_root}")"
  mkdir -p "$(makevn_state_dir "${repo_root}")"
  tmp_path="$(mktemp "${plan_path}.tmp.XXXXXX")"

  {
    printf 'MAKEVN_VERIFY_CHANGES_CACHE_CREATED_AT=%q\n' "$(date +%s)"
    printf 'MAKEVN_VERIFY_CHANGES_CACHE_HEAD=%q\n' "$(git -C "${repo_root}" rev-parse HEAD)"
    printf 'MAKEVN_VERIFY_CHANGES_PARENT_SPEC=%q\n' "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}"
    printf 'MAKEVN_VERIFY_CHANGES_DIFF_LOCAL=%q\n' "${MAKEVN_VERIFY_CHANGES_DIFF_LOCAL}"
    printf 'MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH=%q\n' "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}"
    printf 'MAKEVN_VERIFY_CHANGES_MAVEN_BASE_REL=%q\n' "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_REL}"
    printf 'MAKEVN_VERIFY_CHANGES_MAVEN_EXECUTABLE=%q\n' "${MAKEVN_VERIFY_CHANGES_MAVEN_EXECUTABLE}"
    printf 'MAKEVN_VERIFY_CHANGES_LOCAL_CONTAINERS=%q\n' "${MAKEVN_VERIFY_CHANGES_LOCAL_CONTAINERS}"
    printf 'MAKEVN_VERIFY_CHANGES_SRC_FILES=%q\n' "${MAKEVN_VERIFY_CHANGES_SRC_FILES}"
    printf 'MAKEVN_VERIFY_CHANGES_TEST_FILES=%q\n' "${MAKEVN_VERIFY_CHANGES_TEST_FILES}"
    printf 'MAKEVN_VERIFY_CHANGES_MODULES=%q\n' "${MAKEVN_VERIFY_CHANGES_MODULES}"
    printf 'MAKEVN_VERIFY_CHANGES_CLASSES=%q\n' "${MAKEVN_VERIFY_CHANGES_CLASSES}"
    printf 'MAKEVN_VERIFY_CHANGES_MODULE_SELECTION=%q\n' "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}"
    printf 'MAKEVN_VERIFY_CHANGES_TEST_LIST=%q\n' "${MAKEVN_VERIFY_CHANGES_TEST_LIST}"
  } > "${tmp_path}"

  mv "${tmp_path}" "${plan_path}"
}

makevn_load_verify_changes_plan() {
  local repo_root="$1"
  local plan_path=""
  local current_head=""
  local current_parent_spec=""
  local current_diff_local=""

  plan_path="$(makevn_verify_changes_plan_path "${repo_root}")"
  [[ -f "${plan_path}" ]] || return 1

  # shellcheck source=/dev/null
  source "${plan_path}"

  current_head="$(git -C "${repo_root}" rev-parse HEAD)"
  current_parent_spec="$(makevn_detect_parent_branch_spec "${repo_root}")"
  current_diff_local="$(git -C "${repo_root}" diff --name-only HEAD || true)"

  if [[ "${MAKEVN_VERIFY_CHANGES_CACHE_HEAD:-}" != "${current_head}" ]] \
    || [[ "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC:-}" != "${current_parent_spec}" ]] \
    || [[ "${MAKEVN_VERIFY_CHANGES_DIFF_LOCAL:-}" != "${current_diff_local}" ]]; then
    makevn_clear_verify_changes_plan "${repo_root}"
    return 1
  fi

  return 0
}

makevn_collapse_fallback_entries() {
  local entries="$1"
  local latest=""
  local path=""
  local base=""
  local old_path=""
  local old_base=""
  local retained=""

  while IFS=$'\t' read -r path base; do
    [[ -n "${path}" && -n "${base}" ]] || continue
    retained=""
    while IFS=$'\t' read -r old_path old_base; do
      [[ -n "${old_path}" && "${old_path}" != "${path}" ]] || continue
      retained+="${old_path}"$'\t'"${old_base}"$'\n'
    done <<< "${latest}"
    latest="${retained}${path}"$'\t'"${base}"$'\n'
  done <<< "${entries}"

  printf '%s' "${latest}"
}

makevn_first_parent_diff_names() {
  local repo_root="$1"
  local parent_spec="$2"
  local parent_branch="${parent_spec%...HEAD}"
  local parent_merge_base=""
  local commit=""
  local parent_count=0
  local path=""
  local index_file=""
  local virtual_paths=""
  local fallback_entries=""
  local fallback_paths=""
  local fallback_base=""
  local replay_base=""
  local auto_tree=""
  local diff_status=0

  parent_merge_base="$(git -C "${repo_root}" merge-base "${parent_branch}" HEAD 2>/dev/null)" || return 1
  replay_base="${parent_merge_base}"
  index_file="$(mktemp "${TMPDIR:-/tmp}/makevn-first-parent-index.XXXXXX")" || return 1
  rm -f "${index_file}"
  if ! GIT_INDEX_FILE="${index_file}" git -C "${repo_root}" read-tree "${parent_merge_base}"; then
    rm -f "${index_file}"
    return 1
  fi

  # Replay normal first-parent changes onto a virtual base. Clean sync merges
  # are excluded, but their resolution-only paths and later edits whose
  # preimage requires sync content are tracked against their real base tree.
  while IFS= read -r commit; do
    [[ -n "${commit}" ]] || continue
    parent_count="$(git -C "${repo_root}" rev-list --parents -n 1 "${commit}" | awk '{print NF - 1}')"
    if (( parent_count > 1 )); then
      auto_tree="$(git -C "${repo_root}" merge-tree --write-tree "${commit}^1" "${commit}^2" 2>/dev/null | head -n 1 || true)"
      fallback_base="${auto_tree:-${commit}^1}"
      while IFS= read -r path; do
        [[ -n "${path}" ]] || continue
        if [[ -n "${auto_tree}" ]] && git -C "${repo_root}" diff --quiet "${auto_tree}" "${commit}" -- "${path}"; then
          continue
        fi
        fallback_entries+="${path}"$'\t'"${fallback_base}"$'\n'
      done < <(git -C "${repo_root}" diff-tree --no-commit-id --name-only -r --cc "${commit}")
      replay_base="${commit}"
      continue
    fi

    while IFS= read -r path; do
      [[ -n "${path}" ]] || continue
      if ! git -C "${repo_root}" diff-tree --no-commit-id -p -r -U0 "${commit}" -- "${path}" \
        | GIT_INDEX_FILE="${index_file}" git -C "${repo_root}" apply --cached --unidiff-zero --whitespace=nowarn 2>/dev/null; then
        fallback_entries+="${path}"$'\t'"${replay_base:-${commit}^}"$'\n'
      fi
    done < <(git -C "${repo_root}" diff-tree --no-commit-id --name-only -r "${commit}")
  done < <(git -C "${repo_root}" rev-list --first-parent --reverse "${parent_branch}..HEAD" 2>/dev/null || true)

  virtual_paths="$(GIT_INDEX_FILE="${index_file}" git -C "${repo_root}" diff-index --cached --name-only "${parent_merge_base}")" || {
    rm -f "${index_file}"
    return 1
  }
  rm -f "${index_file}"
  fallback_entries="$(makevn_collapse_fallback_entries "${fallback_entries}")"

  while IFS=$'\t' read -r path fallback_base; do
    [[ -n "${path}" && -n "${fallback_base}" ]] || continue
    if git -C "${repo_root}" diff --quiet "${fallback_base}" HEAD -- "${path}"; then
      diff_status=0
    else
      diff_status=$?
    fi
    if (( diff_status == 0 )); then
      continue
    elif (( diff_status == 1 )); then
      fallback_paths+="${path}"$'\n'
    else
      return "${diff_status}"
    fi
  done <<< "${fallback_entries}"

  printf '%s\n%s\n' "${virtual_paths}" "${fallback_paths}" | LC_ALL=C sort -u | sed '/^$/d'
}

makevn_collect_verify_changes_scope() {
  local repo_root="$1"
  local local_containers=""
  local diff_base=""
  local diff_local=""
  local git_root=""
  local jacoco_module=""
  local maven_git_rel=""
  local path_prefix_regex=""
  local physical_git_root=""
  local physical_maven_base_path=""
  local strip_prefix=""

  MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  [[ -n "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" ]] || makevn_die "No Maven project detected in ${repo_root}"

  if [[ "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" == "${repo_root}" ]]; then
    MAKEVN_VERIFY_CHANGES_MAVEN_BASE_REL='.'
  else
    MAKEVN_VERIFY_CHANGES_MAVEN_BASE_REL="${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH#${repo_root}/}"
  fi

  MAKEVN_VERIFY_CHANGES_MAVEN_EXECUTABLE="$(makevn_maven_executable "${repo_root}" "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}")" || return $?
  local_containers="$(makevn_effective_local_containers "${repo_root}" "${MAKEVN_PROFILE_VERIFY_IT_LOCAL_CONTAINERS:-}")"
  MAKEVN_VERIFY_CHANGES_LOCAL_CONTAINERS="${local_containers}"

  git -C "${repo_root}" rev-parse HEAD >/dev/null 2>&1 || makevn_die "Not a git repository"
  git_root="$(git -C "${repo_root}" rev-parse --show-toplevel)"
  physical_git_root="$(cd "${git_root}" && pwd -P)"
  physical_maven_base_path="$(cd "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" && pwd -P)"
  if [[ "${physical_maven_base_path}" == "${physical_git_root}" ]]; then
    path_prefix_regex='^'
    strip_prefix=''
  else
    maven_git_rel="${physical_maven_base_path#${physical_git_root}/}"
    path_prefix_regex="^${maven_git_rel}/"
    strip_prefix="${maven_git_rel}/"
  fi

  if [[ "${MAKEVN_TEST_IMPACT_INITIALIZE:-false}" == true ]]; then
    makevn_test_impact_scope
    return 0
  fi

  local changed_paths="" comparison_base=HEAD
  if makevn_use_exact_comparison; then
    makevn_resolve_exact_comparison "${git_root}" "${2:-execute}" || return $?
    comparison_base="${MAKEVN_EXACT_COMPARISON_BASE}"
    MAKEVN_VERIFY_CHANGES_PARENT_SPEC="${comparison_base}"
    changed_paths="${MAKEVN_EXACT_COMPARISON_PATHS}"
    MAKEVN_VERIFY_CHANGES_DIFF_LOCAL="${changed_paths}"
    MAKEVN_VERIFY_CHANGES_SRC_FILES="$(printf '%s\n' "${changed_paths}" | grep -E "${path_prefix_regex}.*src/main/java/.*\.java$" || true)"
    MAKEVN_VERIFY_CHANGES_TEST_FILES="$(printf '%s\n' "${changed_paths}" | grep -E "${path_prefix_regex}.*src/test/java/.*\.java$" || true)"
  else
    makevn_validate_requested_head "${git_root}" || return $?
    MAKEVN_VERIFY_CHANGES_PARENT_SPEC="$(makevn_detect_parent_branch_spec "${repo_root}")" || return $?
    diff_local="$(
      git -C "${git_root}" diff --name-only HEAD
      git -C "${git_root}" ls-files --others --exclude-standard -- "${strip_prefix}src/test/resources/"
      if [[ "${MAKEVN_VERIFY_CHANGES_MODE:-focused}" == changed-tests ]]; then
        git -C "${git_root}" ls-files --others --exclude-standard -- '*.java'
      fi
    )"
    if [[ "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}" == "HEAD" ]]; then
      MAKEVN_VERIFY_CHANGES_DIFF_LOCAL="${diff_local}"
      MAKEVN_VERIFY_CHANGES_SRC_FILES="$(printf '%s\n' "${diff_local}" | grep -E "${path_prefix_regex}.*src/main/java/.*\.java$" || true)"
      MAKEVN_VERIFY_CHANGES_TEST_FILES="$(printf '%s\n' "${diff_local}" | grep -E "${path_prefix_regex}.*src/test/java/.*\.java$" || true)"
    else
      diff_base="$(makevn_first_parent_diff_names "${git_root}" "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}")"
      MAKEVN_VERIFY_CHANGES_DIFF_LOCAL="${diff_local}"
      MAKEVN_VERIFY_CHANGES_SRC_FILES="$(printf '%s\n%s\n' "${diff_base}" "${diff_local}" | grep -E "${path_prefix_regex}.*src/main/java/.*\.java$" | LC_ALL=C sort -u || true)"
      MAKEVN_VERIFY_CHANGES_TEST_FILES="$(printf '%s\n%s\n' "${diff_base}" "${diff_local}" | grep -E "${path_prefix_regex}.*src/test/java/.*\.java$" | LC_ALL=C sort -u || true)"
    fi

    changed_paths="$(printf '%s\n%s\n' "${diff_base:-}" "${diff_local}" | LC_ALL=C sort -u | sed '/^$/d')"
    if [[ "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}" == HEAD \
      && "$(git -C "${git_root}" rev-parse --abbrev-ref HEAD)" == HEAD \
      && -z "${changed_paths}" ]]; then
      makevn_die "Cannot determine changed-code scope in a clean detached worktree: no parent branch is available. Fetch the parent branch or run makevn verify for the whole project."
    fi
    if [[ "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}" != HEAD ]]; then
      comparison_base="$(git -C "${git_root}" merge-base "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC%...HEAD}" HEAD)"
    fi
  fi
  if [[ "${MAKEVN_VERIFY_CHANGES_MODE:-focused}" == changed-tests ]]; then
    MAKEVN_VERIFY_CHANGES_STAGE_PLAN="$(printf '%s\n' "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" |
      python3 "${SCRIPT_DIR}/common/changes_scope.py" "${git_root}" "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "${comparison_base}" --changed-tests-plan)" || return $?
    MAKEVN_VERIFY_CHANGES_MODULE_SELECTION="$(printf '%s\n' "${MAKEVN_VERIFY_CHANGES_STAGE_PLAN}" | cut -f1 | paste -sd, -)"
    return 0
  fi
  MAKEVN_VERIFY_CHANGES_INPUTS="${changed_paths}"
  MAKEVN_VERIFY_CHANGES_POM_FILES="$(printf '%s\n' "${changed_paths}" | grep -E '(^|/)pom\.xml$' || true)"
  makevn_refresh_impact "${repo_root}" "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}"
  MAKEVN_VERIFY_CHANGES_MODULES="$(printf '%s\n' "${changed_paths}" | python3 "${SCRIPT_DIR}/common/changes_scope.py" "${git_root}" "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "${comparison_base}")"
  MAKEVN_VERIFY_CHANGES_MODULE_SELECTION="${MAKEVN_VERIFY_CHANGES_MODULES}"
  MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN=''
  MAKEVN_VERIFY_CHANGES_SCOPE_REQUIRED=false
  if [[ "${MAKEVN_VERIFY_CHANGES_MODE:-focused}" == focused ]]; then
    makevn_collect_focused_plan "${changed_paths}" "${git_root}" "${comparison_base}" "${2:-execute}"
  fi
  MAKEVN_VERIFY_CHANGES_CLASSES="$(printf '%s\n' "${MAKEVN_VERIFY_CHANGES_SRC_FILES}" | sed '/^$/d' | sed 's|^.*src/main/java/||' | sed 's|\.java$||' | tr '/' '.' | paste -sd, -)"

  MAKEVN_VERIFY_CHANGES_TEST_LIST=''
  if [[ -n "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" ]]; then
    MAKEVN_VERIFY_CHANGES_TEST_LIST="$(printf '%s\n' "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" | sed "s|^${strip_prefix}||" | sed 's|^.*src/test/java/||' | sed 's|\.java$||' | tr '/' '.' | paste -sd, -)"
  fi
}

makevn_print_changes_coverage_signal() {
  local maven_base_path="$1"

  if makevn_repo_declares_jacoco_plugin "${maven_base_path}"; then
    makevn_print_item "JaCoCo instrumentation" "plugin declared locally; execution not verified"
  else
    local inherited_signal
    inherited_signal="$(python3 "${SCRIPT_DIR}/common/jacoco_signal.py" "${maven_base_path}")"
    makevn_print_item "JaCoCo instrumentation" "${inherited_signal:-no local declaration; inherited agent possible; execution not verified}"
    makevn_print_detail_line "Confirm effective agent binding before queuing coverage-changes/crap-changes; omit both when JaCoCo is confirmed absent. Missing local declarations alone are inconclusive; jacoco.skip=false alone is insufficient."
  fi
}

makevn_print_verify_changes_preflight() {
  local command_name="$1"
  local strategy=""

  makevn_print_item "compare against" "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}"
  makevn_print_changes_base "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}"

  if [[ "${MAKEVN_VERIFY_CHANGES_MODE}" == changed-tests ]]; then
    makevn_print_item "mode" "changed tests only"
    if [[ -z "${MAKEVN_VERIFY_CHANGES_STAGE_PLAN}" ]]; then
      makevn_print_item "strategy" "skip"
      makevn_print_detail_line "No supported changed test classes found."
    else
      makevn_print_item "strategy" "run selected changed test classes only"
      makevn_print_item "modules" "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}"
      printf '%s\n' "${MAKEVN_VERIFY_CHANGES_STAGE_PLAN}"
      makevn_print_detail_line "Partial test feedback. Full verification remains required."
    fi
    return 0
  fi

  if [[ -z "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" && -z "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" ]]; then
    makevn_print_item "strategy" "skip"
    makevn_print_detail_line "No modified Java or POM files detected. Skipping ${command_name}."
    return 0
  fi

  if [[ -n "${MAKEVN_VERIFY_CHANGES_SRC_FILES}" ]]; then
    makevn_print_item "production files" "$(makevn_count_non_empty_lines "${MAKEVN_VERIFY_CHANGES_SRC_FILES}")"
    makevn_print_changes_coverage_signal "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}"
  fi
  if [[ -n "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" ]]; then
    makevn_print_item "test files" "$(makevn_count_non_empty_lines "${MAKEVN_VERIFY_CHANGES_TEST_FILES}")"
    makevn_print_item "changed tests" "${MAKEVN_VERIFY_CHANGES_TEST_LIST}"
  fi

  if [[ "${MAKEVN_VERIFY_CHANGES_MODE:-focused}" == focused ]]; then
    makevn_print_focused_changes_plan
    return 0
  fi
  makevn_print_item "mode" "exhaustive"

  if [[ -n "${MAKEVN_VERIFY_CHANGES_SRC_FILES}" || -n "${MAKEVN_VERIFY_CHANGES_POM_FILES:-}" || -z "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" || "${MAKEVN_VERIFY_CHANGES_MODE:-}" == exhaustive ]]; then
    if [[ -n "${MAKEVN_VERIFY_CHANGES_MODULES}" && "${MAKEVN_VERIFY_CHANGES_MODULES}" != . ]]; then
      strategy="run verify for affected modules"
      makevn_print_item "modules" "${MAKEVN_VERIFY_CHANGES_MODULES}"
      makevn_print_item "verify selection" "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}"
      makevn_print_item "dependency suites" "included by Maven -am; boot may still expand the reactor"
      makevn_print_item "aggregate coverage" "not added to verification; use a separate coverage-enabled full verify"
    else
      strategy="run full verify fallback"
    fi
    if [[ -n "${MAKEVN_VERIFY_CHANGES_CLASSES}" ]]; then
      makevn_print_item "classes" "${MAKEVN_VERIFY_CHANGES_CLASSES}"
    fi
  else
    strategy="run selected tests only"
    makevn_print_item "tests" "${MAKEVN_VERIFY_CHANGES_TEST_LIST}"
  fi

  makevn_print_item "strategy" "${strategy}"
}

cmd_verify_changes_preview() {
  local repo_root="$1"
  local MAKEVN_CHANGES_BASE=""
  local -x MAKEVN_CHANGES_COMPARISON=merge_base MAKEVN_EXACT_COMPARISON_BASE="" MAKEVN_EXACT_COMPARISON_PATHS=""
  local MAKEVN_CHANGES_HEAD=""
  local next_base=""

  shift
  makevn_changes_mode "$@"
  shift "${MAKEVN_VERIFY_CHANGES_MODE_ARGS}"
  [[ $# -eq 0 ]] || makevn_die "Usage: verify-changes-preview [--diagram] [--explain] [--base REF] [--focused|--exhaustive|--changed-tests] [--record-test-impact] [--defer-global-coverage]"

  if ! makevn_frontend_owns_loader; then
    print_command_intro "${repo_root}" verify-changes-preview
  fi

  makevn_load_profile "${repo_root}"
  makevn_collect_verify_changes_scope "${repo_root}" preview || return $?
  if [[ "${MAKEVN_VERIFY_CHANGES_MODE}" == changed-tests ]]; then
    [[ "${MAKEVN_CHANGES_DIAGRAM}" != true ]] || makevn_die "--diagram requires focused or exhaustive mode"
    makevn_print_verify_changes_preflight verify-changes-preview
    return $?
  fi
  if [[ "${MAKEVN_CHANGES_EXPLAIN:-false}:${MAKEVN_VERIFY_CHANGES_MODE}" == true:exhaustive ]]; then
    makevn_print_detail_line "Explain: explicit exhaustive mode retains complete selected module suites; class-level narrowing is disabled."
  fi
  if [[ "${MAKEVN_VERIFY_CHANGES_SCOPE_REQUIRED}" == true ]]; then
    makevn_print_item "compare against" "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}"
    makevn_print_changes_base "${repo_root}" "${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}"
    makevn_print_item "outcome" "requires exhaustive scope"
    makevn_print_detail_line "Analysis completed; no tests ran and no focused plan was produced."
    [[ -z "${MAKEVN_CHANGES_BASE}" ]] || printf -v next_base ' --base %q' "${MAKEVN_CHANGES_BASE}"
    if [[ -n "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" ]]; then
      makevn_print_detail_line "For early feedback only: makevn verify-changes-preview${next_base} --changed-tests (MCP changed-tests: true)."
    fi
    makevn_print_detail_line "Next: makevn verify-changes-preview${next_base} --exhaustive (MCP focused: false; preserve the same explicit base), then inspect its scope before execution."
    makevn_print_pr_impact_diagram "${repo_root}"
    return 0
  fi
  if ! makevn_use_exact_comparison; then
    makevn_write_verify_changes_plan "${repo_root}"
  fi
  makevn_print_verify_changes_preflight "verify-changes-preview"
  makevn_print_pr_impact_diagram "${repo_root}"
}

makevn_require_global_coverage_fresh() {
  local repo_root="$1" report_dirs="$2" report_dir
  local stamp="$(makevn_state_dir "${repo_root}")/verify-changes-started"
  [[ -f "${stamp}" ]] || return 0
  [[ -n "${report_dirs}" ]] || makevn_die "Global coverage is unavailable after scoped verification. Run verify-ut-coverage or verify-it-coverage first."
  while IFS= read -r report_dir; do
    [[ "${report_dir}/jacoco.csv" -nt "${stamp}" ]] || makevn_die "Global coverage is older than the last scoped verification. Run verify-ut-coverage or verify-it-coverage first; focused coverage is not a global gate."
  done <<< "${report_dirs}"
}

cmd_coverage() {
  local repo_root="$1"
  local maven_base_path=""
  local maven_executable=""
  local cli_flags_value=""
  local report_dirs=""
  local report_dir=""
  local threshold=""
  local calculate_script=""
  local csv_path=""
  local combined_csv=""
  local coverage_output=""
  local coverage_cli_flags_value=""
  local jacoco_plugin_declared=false
  local line=""
  local report_path=""
  local rc=0
  local -a cli_flags=()
  local -a report_args=()

  shift
  threshold="$(makevn_effective_coverage_threshold "${repo_root}")"
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --threshold)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --threshold"
        threshold="$2"
        shift 2
        ;;
      --)
        makevn_die "coverage does not accept Maven passthrough args"
        ;;
      *)
        makevn_die "Unknown coverage option: $1"
        ;;
    esac
  done

  print_command_intro "${repo_root}" coverage

  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  [[ -n "${maven_base_path}" ]] || makevn_die "No Maven project detected in ${repo_root}"
  makevn_write_coverage_frontend_metadata "${repo_root}" "${maven_base_path}"
  report_dirs="$(makevn_jacoco_report_dirs "${maven_base_path}" | sed '/^$/d' || true)"
  makevn_require_global_coverage_fresh "${repo_root}" "${report_dirs}"
  if [[ -z "${report_dirs}" ]]; then
    coverage_cli_flags_value="$(makevn_coverage_cli_flags "${repo_root}")"
    if [[ -n "${coverage_cli_flags_value}" ]]; then
      makevn_print_detail_line "Coverage report not found; detected coverage activation profile, running verify-ut coverage flow."
      cmd_verify_ut "${repo_root}"
      rc=$?
      [[ ${rc} -eq 0 ]] || return ${rc}
    else
      if makevn_repo_declares_jacoco_plugin "${maven_base_path}"; then
        jacoco_plugin_declared=true
      fi
      [[ "${jacoco_plugin_declared}" == true ]] || makevn_die "No JaCoCo activation or jacoco-maven-plugin declaration detected under ${maven_base_path}. Configure coverage in the repository, run 'makevn profile refresh', then run a coverage-enabled verify flow before 'makevn coverage'."
      makevn_print_detail_line "Coverage report not found; attempting jacoco:report from existing test data."
      maven_executable="$(makevn_maven_executable "${repo_root}" "${maven_base_path}")" || return $?
      cli_flags_value="$(makevn_maven_cli_flags_for_command "${repo_root}" verify)"
      cli_flags_value="$(makevn_append_coverage_cli_flags "${repo_root}" "${cli_flags_value}")"
      cli_flags_value="$(makevn_append_word "${cli_flags_value}" "-nsu")"
      if [[ -n "${cli_flags_value}" ]]; then
        read -r -a cli_flags <<< "${cli_flags_value}"
      fi
      report_args=("${maven_executable}")
      if [[ ${#cli_flags[@]} -gt 0 ]]; then
        report_args+=("${cli_flags[@]}")
      fi
      report_args+=(-f "${maven_base_path}/pom.xml" jacoco:report -Dmaven.build.cache.enabled=false)
      MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" code "${maven_base_path}" coverage-report coverage "coverage report" "${report_args[@]}"
      rc=$?
      [[ ${rc} -eq 0 ]] || return ${rc}
    fi
    makevn_write_coverage_frontend_metadata "${repo_root}" "${maven_base_path}"
    report_dirs="$(makevn_jacoco_report_dirs "${maven_base_path}" | sed '/^$/d' || true)"
  fi
  [[ -n "${report_dirs}" ]] || makevn_die "No JaCoCo report detected under ${maven_base_path}. Run 'makevn verify-ut-coverage' first."

  calculate_script="$(makevn_internal_make_script_path coverage/calculate.sh || true)"
  [[ -n "${calculate_script}" ]] || makevn_die "Internal coverage calculate runtime script not found"

  if [[ "$(printf '%s\n' "${report_dirs}" | sed '/^$/d' | wc -l | tr -d '[:space:]')" -eq 1 ]]; then
    report_dir="${report_dirs}"
    csv_path="${report_dir}/jacoco.csv"
  else
    combined_csv="$(mktemp "${TMPDIR:-/tmp}/makevn-jacoco-combined.XXXXXX.csv")"
    while IFS= read -r report_dir; do
      [[ -n "${report_dir}" ]] || continue
      [[ -f "${report_dir}/jacoco.csv" ]] || continue
      if [[ ! -s "${combined_csv}" ]]; then
        cat "${report_dir}/jacoco.csv" > "${combined_csv}"
      else
        tail -n +2 "${report_dir}/jacoco.csv" >> "${combined_csv}"
      fi
    done <<< "${report_dirs}"
    csv_path="${combined_csv}"
  fi
  [[ -f "${csv_path}" ]] || makevn_die "JaCoCo CSV report not found"
  makevn_require_jacoco_csv_classes "${csv_path}"

  set +e
  coverage_output="$(NO_COLOR=1 bash "${calculate_script}" "${csv_path}" "${threshold}" 2>&1)"
  rc=$?
  set -e
  [[ -z "${combined_csv}" ]] || rm -f "${combined_csv}"
  while IFS= read -r line; do
    [[ -n "${line}" ]] || continue
    makevn_print_detail_line "${line}"
  done <<< "${coverage_output}"
  [[ ${rc} -eq 0 ]] || return ${rc}
  while IFS= read -r report_dir; do
    [[ -n "${report_dir}" ]] || continue
    report_path="${report_dir}/index.html"
    [[ -f "${report_path}" ]] && makevn_print_detail_line "Full report: ${report_path}"
  done <<< "${report_dirs}"
}

makevn_changes_include_it() {
  local owner tests flags plan
  case "${MAKEVN_VERIFY_CHANGES_MODE}" in
    changed-tests) plan="${MAKEVN_VERIFY_CHANGES_STAGE_PLAN}" ;;
    focused)
      [[ "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" == . ]] || return 0
      plan="${MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN}"
      ;;
    *)
      [[ -z "${MAKEVN_VERIFY_CHANGES_SRC_FILES}" && -z "${MAKEVN_VERIFY_CHANGES_POM_FILES:-}" &&
        -n "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" && "${MAKEVN_VERIFY_CHANGES_MODE}" != exhaustive ]] || return 0
      local -a selectors=()
      IFS=',' read -r -a selectors <<< "${MAKEVN_VERIFY_CHANGES_TEST_LIST}"
      makevn_selected_tests_include_it "$1" "${selectors[@]}"
      return $?
      ;;
  esac
  while IFS=$'\t' read -r owner tests; do
    [[ -n "${owner}" ]] || continue
    [[ "${tests}" != '*' ]] || return 0
    flags="$(python3 "${SCRIPT_DIR}/common/selected_test_reports.py" --flags \
      "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}/${owner}" "${tests}")" || return 0
    if [[ "${flags}" != *'-Dit.test=!%regex[.*]'* ]]; then
      return 0
    fi
  done <<< "${plan}"
  return 1
}

cmd_verify_changes() {
  local repo_root="$1"
  local -a original_args=("${@:2}")
  local MAKEVN_CHANGES_BASE=""
  local -x MAKEVN_CHANGES_COMPARISON=merge_base MAKEVN_EXACT_COMPARISON_BASE="" MAKEVN_EXACT_COMPARISON_PATHS=""
  local MAKEVN_CHANGES_HEAD=""
  local cli_flags_value=""
  local prop_flags_value=""
  local log_name="verify-changes"
  local rc=0
  local -a cli_flags=()
  local -a prop_flags=()
  local -a extra_args
  local -a verify_args=()

  shift
  makevn_load_profile "${repo_root}"
  makevn_changes_mode "$@"
  shift "${MAKEVN_VERIFY_CHANGES_MODE_ARGS}"
  [[ "${MAKEVN_CHANGES_DIAGRAM:-false}" != true ]] || makevn_die "--diagram is only supported by verify-changes-preview"
  extra_args=()
  if [[ "${1:-}" == "--" ]]; then
    shift
    extra_args=("$@")
  elif [[ $# -gt 0 ]]; then
    makevn_die "verify-changes only accepts extra Maven args after '--'"
  fi

  if ! makevn_frontend_owns_loader; then
    print_command_intro "${repo_root}" verify-changes
  fi

  # Always re-plan: a preview cache cannot detect content-only local edits.
  makevn_collect_verify_changes_scope "${repo_root}" || return $?
  makevn_print_verify_changes_preflight "verify-changes"
  if [[ "${MAKEVN_VERIFY_CHANGES_MODE}" == changed-tests ]]; then
    [[ ${#extra_args[@]} -eq 0 ]] || makevn_die "--changed-tests does not accept Maven passthrough arguments"
    [[ -n "${MAKEVN_VERIFY_CHANGES_STAGE_PLAN}" ]] || return 0
  fi
  if [[ -z "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" && -z "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" ]]; then
    makevn_clear_verify_changes_plan "${repo_root}"
    if makevn_frontend_owns_loader; then
      makevn_write_quick_backend_log \
        "${repo_root}" \
        "verify-changes" \
        "verify-changes" \
        "verify-changes" \
        "makevn verify-changes" \
        "compare against: ${MAKEVN_VERIFY_CHANGES_PARENT_SPEC}
strategy: skip
No modified Java or POM files detected. Skipping verify-changes."
    fi
    return 0
  fi

  if makevn_managed_it_requested && makevn_changes_include_it "${repo_root}"; then
    local compose_file=""
    makevn_load_config "${repo_root}"
    compose_file="$(makevn_boot_compose_file_path "${repo_root}" || true)"
    if [[ -f "${compose_file}" ]]; then
      makevn_run_managed_it "${repo_root}" verify-changes "${compose_file}" ${original_args[@]+"${original_args[@]}"}
      return $?
    fi
  fi
  if [[ "${MAKEVN_MANAGED_IT_ACTIVE:-}" != true &&
    -n "${MAKEVN_EXECUTION_COMPOSE_FILE:-}" && "${MAKEVN_EXECUTION_COMPOSE_FILE}" != none ]] &&
    makevn_changes_include_it "${repo_root}"; then
    cmd_docker_ps_required "${repo_root}" || return $?
  fi
  if [[ "${MAKEVN_TEST_IMPACT_CAPTURE}" == true ]]; then
    [[ "${MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN}" == $'.\t*' ]] || makevn_die "Test impact capture requires a complete single-module owner suite"
    makevn_retire_test_impact "${repo_root}" || return $?
  fi
  makevn_export_local_containers "${repo_root}" || return $?
  makevn_load_isolated_ports "${repo_root}" "$(makevn_boot_compose_file_path "${repo_root}" || true)" || return $?

  # A narrowed run is not evidence for a previously generated global report.
  mkdir -p "$(makevn_state_dir "${repo_root}")"
  touch "$(makevn_state_dir "${repo_root}")/verify-changes-started"
  rm -f "$(makevn_scoped_coverage_state "${repo_root}")/run.json"
  cli_flags_value="$(makevn_maven_cli_flags_for_command "${repo_root}" verify)"
  cli_flags_value="$(makevn_append_coverage_cli_flags "${repo_root}" "${cli_flags_value}")"
  cli_flags_value="$(makevn_append_word "${cli_flags_value}" "-nsu")"
  if [[ -n "${cli_flags_value}" ]]; then
    read -r -a cli_flags <<< "${cli_flags_value}"
  fi
  prop_flags_value="$(makevn_maven_prop_flags_for_command "${repo_root}" verify)"
  prop_flags_value="$(makevn_append_coverage_prop_flags "${repo_root}" "${prop_flags_value}")"
  if [[ -n "${prop_flags_value}" ]]; then
    read -r -a prop_flags <<< "${prop_flags_value}"
  fi

  # Runtime environment/config can change after a cached preview plan.
  MAKEVN_VERIFY_CHANGES_LOCAL_CONTAINERS="$(makevn_effective_local_containers "${repo_root}" "${MAKEVN_PROFILE_VERIFY_IT_LOCAL_CONTAINERS:-}")" || return $?
  if [[ -n "${MAKEVN_VERIFY_CHANGES_LOCAL_CONTAINERS}" ]]; then
    verify_args=(env "LOCAL_CONTAINERS=${MAKEVN_VERIFY_CHANGES_LOCAL_CONTAINERS}" "${MAKEVN_VERIFY_CHANGES_MAVEN_EXECUTABLE}")
  else
    verify_args=("${MAKEVN_VERIFY_CHANGES_MAVEN_EXECUTABLE}")
  fi

  if [[ "${MAKEVN_VERIFY_CHANGES_MODE}" == changed-tests ]]; then
    makevn_run_changed_tests_stage "${repo_root}"
    return $?
  fi

  if [[ "${MAKEVN_VERIFY_CHANGES_MODE}" == focused ]]; then
    [[ ${#extra_args[@]} -eq 0 ]] || makevn_die "Focused verification does not accept Maven passthrough; use --exhaustive."
    makevn_validate_focused_flags ${cli_flags[@]+"${cli_flags[@]}"} ${prop_flags[@]+"${prop_flags[@]}"}
    makevn_scoped_coverage_prepare "${repo_root}" || return $?
    if makevn_run_focused_changes "${repo_root}"; then
      [[ "${MAKEVN_TEST_IMPACT_CAPTURE:-false}" == true ]] || makevn_scoped_coverage_finish "${repo_root}" || return $?
      rc=0
    else rc=$?; fi
    python3 "${SCRIPT_DIR}/common/changes_summary.py" "${repo_root}" "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "$(makevn_state_dir "${repo_root}")/verify-changes-started" "${rc}" "${MAKEVN_VERIFY_CHANGES_FOCUSED_PLAN}" "${MAKEVN_VERIFY_CHANGES_SELECTED_PLAN:-}" || return $?
    makevn_clear_verify_changes_plan "${repo_root}"
    return "${rc}"
  fi

  if [[ -n "${MAKEVN_VERIFY_CHANGES_SRC_FILES}" || -n "${MAKEVN_VERIFY_CHANGES_POM_FILES:-}" || -z "${MAKEVN_VERIFY_CHANGES_TEST_FILES}" || "${MAKEVN_VERIFY_CHANGES_MODE:-}" == exhaustive ]]; then
    if [[ -z "${MAKEVN_VERIFY_CHANGES_MODULES}" || "${MAKEVN_VERIFY_CHANGES_MODULES}" == . ]]; then
      makevn_clear_verify_changes_plan "${repo_root}"
      cmd_verify "${repo_root}"
      return $?
    fi

    if [[ ${#cli_flags[@]} -gt 0 ]]; then
      verify_args+=("${cli_flags[@]}")
    fi
    verify_args+=(-f "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}/pom.xml" -pl "${MAKEVN_VERIFY_CHANGES_MODULE_SELECTION}" -am verify)
    if [[ ${#prop_flags[@]} -gt 0 ]]; then
      verify_args+=("${prop_flags[@]}")
    fi
    verify_args+=(-DskipTests=false -Dmaven.test.failure.ignore=false -Dmaven.build.cache.enabled=false)
    if [[ ${#extra_args[@]} -gt 0 ]]; then
      verify_args+=("${extra_args[@]}")
    fi
    MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" code "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "${log_name}" verify-changes "verify-changes" "${verify_args[@]}"
    rc=$?
    makevn_clear_verify_changes_plan "${repo_root}"
    [[ ${rc} -eq 0 ]] && makevn_print_jacoco_report_hint "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}"
    return ${rc}
  fi

  if [[ ${#cli_flags[@]} -gt 0 ]]; then
    verify_args+=("${cli_flags[@]}")
  fi
  verify_args+=(-f "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}/pom.xml" verify)
  if [[ ${#prop_flags[@]} -gt 0 ]]; then
    verify_args+=("${prop_flags[@]}")
  fi
  verify_args+=(-DskipUTs=false -Dtest="${MAKEVN_VERIFY_CHANGES_TEST_LIST}" -Dit.test="${MAKEVN_VERIFY_CHANGES_TEST_LIST}" -Dfailsafe.failIfNoSpecifiedTests=false -Dsurefire.failIfNoSpecifiedTests=false -Dawaitility.defaultPollInterval=200ms -Dawaitility.defaultTimeout=2m -Dmaven.build.cache.enabled=false)
  if [[ ${#extra_args[@]} -gt 0 ]]; then
    verify_args+=("${extra_args[@]}")
  fi
  MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" code "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}" "${log_name}" verify-changes "verify-changes" "${verify_args[@]}"
  rc=$?
  makevn_clear_verify_changes_plan "${repo_root}"
  [[ ${rc} -eq 0 ]] && makevn_print_jacoco_report_hint "${MAKEVN_VERIFY_CHANGES_MAVEN_BASE_PATH}"
  return ${rc}
}

cmd_coverage_changes() {
  local repo_root="$1"
  local MAKEVN_CHANGES_BASE=""
  local -x MAKEVN_CHANGES_COMPARISON=merge_base MAKEVN_EXACT_COMPARISON_BASE="" MAKEVN_EXACT_COMPARISON_PATHS=""
  local MAKEVN_CHANGES_HEAD=""
  local maven_base_path=""
  local maven_base_rel=""
  local git_root=""
  local physical_git_root=""
  local physical_maven_base_path=""
  local maven_executable=""
  local report_dir=""
  local jacoco_module=""
  local parent_spec=""
  local threshold=""
  local overall_threshold=""
  local verbose=false
  local explicit_overall=false
  local coverage_script=""
  local coverage_output=""
  local coverage_output_file=""
  local line=""
  local cli_flags_value=""
  local prop_flags_value=""
  local rc=0
  local -a cli_flags=()
  local -a prop_flags=()
  local -a report_args=()

  shift
  threshold="$(makevn_effective_coverage_changes_threshold "${repo_root}")"
  overall_threshold="$(makevn_effective_coverage_threshold "${repo_root}")"
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --base)
        [[ $# -ge 2 && -n "$2" ]] || makevn_die "--base requires a commit reference"
        MAKEVN_CHANGES_BASE="$2"
        shift 2
        ;;
      --comparison|--head)
        makevn_read_comparison_option "$@" || return $?
        shift 2
        ;;
      --threshold)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --threshold"
        threshold="$2"
        shift 2
        ;;
      --overall-threshold)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --overall-threshold"
        overall_threshold="$2"
        explicit_overall=true
        shift 2
        ;;
      --verbose)
        verbose=true
        shift
        ;;
      --)
        makevn_die "coverage-changes does not accept Maven passthrough args; run verify-changes first if the report is missing"
        ;;
      *)
        makevn_die "Unknown coverage-changes option: $1"
        ;;
    esac
  done

  if ! makevn_frontend_owns_loader; then
    print_command_intro "${repo_root}" coverage-changes
  fi

  git -C "${repo_root}" rev-parse HEAD >/dev/null 2>&1 || makevn_die "Not a git repository"
  git_root="$(git -C "${repo_root}" rev-parse --show-toplevel)"

  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  [[ -n "${maven_base_path}" ]] || makevn_die "No Maven project detected in ${repo_root}"
  physical_git_root="$(cd "${git_root}" && pwd -P)"
  physical_maven_base_path="$(cd "${maven_base_path}" && pwd -P)"
  if [[ "${physical_maven_base_path}" == "${physical_git_root}" ]]; then
    maven_base_rel="."
  else
    maven_base_rel="${physical_maven_base_path#${physical_git_root}/}"
  fi

  if makevn_use_exact_comparison; then
    makevn_resolve_exact_comparison "${git_root}" metrics || return $?
    parent_spec="${MAKEVN_EXACT_COMPARISON_BASE}"
    [[ -f "$(makevn_scoped_coverage_state "${repo_root}")/run.json" ]] ||
      makevn_die "Exact coverage comparison requires matching focused verification evidence"
  else
    makevn_validate_requested_head "${git_root}" || return $?
    parent_spec="$(makevn_detect_parent_branch_spec "${repo_root}")" || return $?
  fi
  makevn_print_changes_base "${repo_root}" "${parent_spec}"
  local focused_state="$(makevn_scoped_coverage_state "${repo_root}")"
  if [[ -f "${focused_state}/run.json" ]]; then
    [[ "${explicit_overall}" == false ]] || makevn_die "--overall-threshold requires a full coverage report; run verify-ut-coverage or verify-it-coverage first."
    report_dir="$(makevn_scoped_coverage_report "${repo_root}" "${maven_base_path}" "${parent_spec}")" || return $?
    if [[ "${report_dir}" == not-applicable ]]; then
      makevn_print_detail_line "Coverage changes: not applicable — no changed production classes to measure. JaCoCo data may exist; global coverage was not evaluated."
      return 0
    fi
    makevn_print_detail_line "Focused coverage: current changed classes, merged UT/IT evidence; not a global coverage gate."
  else
  report_dir="$(makevn_jacoco_report_dir "${maven_base_path}" || true)"
  [[ -n "${report_dir}" ]] || makevn_die "No JaCoCo aggregate module detected under ${maven_base_path}"
  local scoped_run_stamp="$(makevn_state_dir "${repo_root}")/verify-changes-started"
  if [[ -f "${scoped_run_stamp}" && ! "${report_dir}/index.html" -nt "${scoped_run_stamp}" ]]; then
    makevn_die "Aggregate coverage is older than the last scoped verification. Rerun focused verify-changes with this version to publish fresh UT/IT evidence, or run full verify-ut-coverage/verify-it-coverage for the global gate; verify-changes no longer builds the global aggregator."
  fi

  if [[ ! -f "${report_dir}/index.html" ]]; then
    jacoco_module="$(makevn_detect_jacoco_module_name "${maven_base_path}" || true)"
    [[ -n "${jacoco_module}" ]] || makevn_die "No JaCoCo aggregate module detected under ${maven_base_path}"
    if [[ ! -d "${maven_base_path}/${jacoco_module}/target" ]]; then
      makevn_die "${jacoco_module} is not built. Run 'makevn verify' or 'makevn verify-changes' first."
    fi

    makevn_print_detail_line "Coverage report not found; attempting jacoco:report-aggregate for ${jacoco_module}."
    maven_executable="$(makevn_maven_executable "${repo_root}" "${maven_base_path}")" || return $?
    cli_flags_value="$(makevn_maven_cli_flags_for_command "${repo_root}" verify)"
    cli_flags_value="$(makevn_append_coverage_cli_flags "${repo_root}" "${cli_flags_value}")"
    cli_flags_value="$(makevn_append_word "${cli_flags_value}" "-nsu")"
    if [[ -n "${cli_flags_value}" ]]; then
      read -r -a cli_flags <<< "${cli_flags_value}"
    fi
    prop_flags_value="$(makevn_maven_prop_flags_for_command "${repo_root}" verify)"
    prop_flags_value="$(makevn_append_coverage_prop_flags "${repo_root}" "${prop_flags_value}")"
    if [[ -n "${prop_flags_value}" ]]; then
      read -r -a prop_flags <<< "${prop_flags_value}"
    fi
    report_args=("${maven_executable}")
    if [[ ${#cli_flags[@]} -gt 0 ]]; then
      report_args+=("${cli_flags[@]}")
    fi
    report_args+=(-f "${maven_base_path}/pom.xml" jacoco:report-aggregate -pl "${jacoco_module}")
    if [[ ${#prop_flags[@]} -gt 0 ]]; then
      report_args+=("${prop_flags[@]}")
    fi
    report_args+=(-Dmaven.build.cache.enabled=false)
    MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" code "${maven_base_path}" coverage-changes-report coverage-changes "coverage report" "${report_args[@]}"
    rc=$?
    [[ ${rc} -eq 0 ]] || return ${rc}
    [[ -f "${report_dir}/index.html" ]] || makevn_die "Could not generate JaCoCo report. Run 'makevn verify' first."
  fi

  fi

  makevn_require_jacoco_csv_classes "${report_dir}/jacoco.csv"

  coverage_script="$(makevn_internal_make_script_path coverage/changes.sh || true)"
  [[ -n "${coverage_script}" ]] || makevn_die "Internal coverage changes runtime script not found"

  coverage_output_file="$(mktemp "${TMPDIR:-/tmp}/makevn-coverage-changes.XXXXXX")"
  local coverage_java_home=""
  if [[ -f "${focused_state}/run.json" ]]; then
    coverage_java_home="$(makevn_effective_java_home "${repo_root}" code "${maven_base_path}" || true)"
  fi
  set +e
  (
    cd "${git_root}" && BASE_PATH="${maven_base_rel}" COVERAGE_VERBOSE="${verbose}" \
      MAKEVN_COVERAGE_SCOPED="$(test -f "${focused_state}/run.json" && printf true || printf false)" \
      MAKEVN_COVERAGE_STATE="${focused_state}" MAKEVN_COVERAGE_JAVA_HOME="${coverage_java_home}" \
      MAKEVN_COVERAGE_FIRST_PARENT_ONLY=1 bash "${coverage_script}" "${report_dir}" "${parent_spec}" "${threshold}" "${overall_threshold}"
  ) > "${coverage_output_file}" 2>&1
  rc=$?
  set -e
  coverage_output="$(cat "${coverage_output_file}" || true)"
  rm -f "${coverage_output_file}"
  while IFS= read -r line; do
    makevn_print_detail_line "${line}"
  done <<< "${coverage_output}"
  return ${rc}
}
