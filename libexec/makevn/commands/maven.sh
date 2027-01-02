#!/usr/bin/env bash
set -euo pipefail

makevn_reject_verify_skip_flags() {
  local command_name="$1"
  local arg=""

  shift

  for arg in "$@"; do
    case "${command_name}:${arg}" in
      verify:-DskipUTs|verify:-DskipUTs=*|verify:-DskipITs|verify:-DskipITs=*|verify:-Dskip.unit.tests=true|verify:-Dskip.unit.tests=false)
        makevn_die "verify does not accept UT/IT skip flags; use verify-ut or verify-it instead"
        ;;
      verify-ut:-DskipUTs|verify-ut:-DskipUTs=*|verify-ut:-Dskip.unit.tests=true|verify-ut:-Dskip.unit.tests=false)
        makevn_die "verify-ut must not skip unit tests"
        ;;
      verify-it:-DskipIT|verify-it:-DskipIT=*|verify-it:-DskipITs|verify-it:-DskipITs=*|verify-it:-DskipITests|verify-it:-DskipITests=*|verify-it:-DskipIntegrationTests|verify-it:-DskipIntegrationTests=*|verify-it:-DskipFailsafeTests|verify-it:-DskipFailsafeTests=*|verify-it:-Dmaven.failsafe.skip|verify-it:-Dmaven.failsafe.skip=*)
        makevn_die "verify-it must not skip integration tests"
        ;;
    esac
  done
}

cmd_build() {
  local repo_root="$1"
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_run_maven_goal "${repo_root}" package build build -DskipTests "$@"
}

cmd_compile() {
  local repo_root="$1"
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_run_maven_goal "${repo_root}" compile compile compile "$@"
}

cmd_test_compile() {
  local repo_root="$1"
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_run_maven_goal "${repo_root}" test-compile test-compile "" "$@"
}

cmd_compile_tests() {
  local repo_root="$1"
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_run_maven_goal "${repo_root}" test-compile compile-tests "" "$@"
}

cmd_validate() {
  local repo_root="$1"
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_run_maven_goal "${repo_root}" validate validate "" "$@"
}

cmd_release_prepare_dry_run() {
  local repo_root="$1" maven_base checkout preview_base maven_executable
  local -a maven_flags=()
  shift
  [[ $# -eq 0 ]] || makevn_die "Usage: makevn release-prepare-dry-run"
  maven_base="$(makevn_detect_maven_base_path_fresh "${repo_root}")" || makevn_die "No Maven project detected in ${repo_root}"
  checkout="$(python3 "${MAKEVN_LIBEXEC_DIR}/common/release_dry_run.py" "${repo_root}" "${maven_base}")" || return $?
  printf 'Isolated release preview and logs: %s\n' "${checkout}"
  printf '%s\n' 'Using the standard Maven release strategy and local Git. Custom strategy phases are excluded.'
  preview_base="$(makevn_detect_maven_base_path_fresh "${checkout}")" || return $?
  maven_executable="$(makevn_maven_executable "${checkout}" "${preview_base}")" || return $?
  read -r -a maven_flags <<< "$(makevn_maven_cli_flags_for_command "${checkout}" "") $(makevn_maven_prop_flags_for_command "${checkout}" "")"
  MAKEVN_LOCAL_RELEASE_DRY_RUN=1 makevn_run_logged_in_context "${checkout}" code "${preview_base}" \
    release-prepare-dry-run release-prepare-dry-run release-prepare-dry-run \
    "${maven_executable}" ${maven_flags[@]+"${maven_flags[@]}"} -f "${preview_base}/pom.xml" release:prepare \
    --batch-mode -Dresume=false -DdryRun=true -DpushChanges=false || return $?
  python3 "${MAKEVN_LIBEXEC_DIR}/common/release_dry_run.py" summary "${checkout}" "${preview_base}"
}

cmd_package() {
  local repo_root="$1"
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_run_maven_goal "${repo_root}" package package build -DskipTests -Dmaven.build.cache.enabled=false "$@"
}

makevn_archive_focused_html_if_needed() {
  local repo_root="$1"
  if [[ -d "$(makevn_state_dir "${repo_root}")/focused-coverage" ]]; then
    python3 "${MAKEVN_LIBEXEC_DIR}/common/scoped_coverage.py" archive-html "${repo_root}" "$(makevn_state_dir "${repo_root}")/focused-coverage" || return $?
  fi
}

cmd_clean() {
  local repo_root="$1"
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_archive_focused_html_if_needed "${repo_root}" || return $?
  makevn_run_maven_goal "${repo_root}" clean clean "" "$@"
  makevn_clean_generated_contract_if_needed "${repo_root}"
}

# Uses the owning command's local option/argument state (Bash dynamic scope).
makevn_parse_test_options() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --name)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --name"
        name_args+=("$2")
        shift 2
        ;;
      --mvnd)
        use_mvnd=true
        shift
        ;;
      --fast)
        fast_mode=true
        shift
        ;;
      --)
        shift
        extra_args=("$@")
        break
        ;;
      *)
        makevn_die "Unknown test option: $1"
        ;;
    esac
  done

  return 0
}

# Uses the owning command's local option/argument state (Bash dynamic scope).
makevn_collect_test_names() {
  local identifier='[[:alpha:]_][[:alnum:]_]*'
  local method_selector="^(${identifier}\.)*${identifier}(\\\$${identifier})*#[[:alpha:]_\$][[:alnum:]_\$]*$"
  for name_arg in "${name_args[@]-}"; do
    IFS=',' read -r -a split_names <<< "${name_arg}"
    for test_name in "${split_names[@]-}"; do
      test_name="$(makevn_trim "${test_name}")"
      [[ -n "${test_name}" ]] || continue
      if [[ "${test_name}" == *'#'* && ! "${test_name}" =~ ${method_selector} ]]; then
        makevn_die 'Invalid test selector. Use Class, package.Class#method, or package.Class$Nested#method.'
      fi
      test_names+=("${test_name}")
    done
  done

  return 0
}

# Uses the owning command's local option/argument state (Bash dynamic scope).
makevn_run_all_tests() {
  local repo_root="$1"
  local rc=0
  local started logs_dir_hint
  started="$(python3 -c 'import time; print(time.time_ns())')"
  logs_dir_hint="$(makevn_logs_dir "${repo_root}")"
  # Bash 3.2 treats empty arrays as unset under nounset; preserve zero args.
  if makevn_run_maven_goal "${repo_root}" test test test ${extra_args[@]+"${extra_args[@]}"}; then
    rc=0
  else
    rc=$?
  fi
  python3 "${MAKEVN_LIBEXEC_DIR}/common/test_run_evidence.py" "${repo_root}" '' \
    "${started}" '' "${logs_dir_hint}/test.log"
  if [[ ${rc} -ne 0 ]]; then
    makevn_hint_stale_generated_sources_if_needed "${logs_dir_hint}/test.log"
    makevn_hint_format_failure "${repo_root}" "${logs_dir_hint}/test.log"
  fi
  return ${rc}
}

# Uses the owning command's local option/argument state (Bash dynamic scope).
makevn_group_test_classes() {
  local maven_base_path module_path module_base_path package_name test_mode test_name
  local key previous="" last=-1 rc
  maven_base_path="$(makevn_detect_maven_base_path "$1" || true)"
  for test_name in "${test_names[@]}"; do
    key=""
    if [[ -n "${maven_base_path}" && "${test_name}" =~ ^[[:alpha:]_][[:alnum:]_]*$ ]]; then
      # Missing selectors remain individual phases; ambiguity stops the sequence.
      if makevn_resolve_test_class 2>/dev/null; then
        key="${module_path}:${test_mode}"
      else
        rc=$?
        if (( rc == 2 )); then
          makevn_resolve_test_class || return $?
        fi
      fi
    fi
    if [[ -n "${key}" && "${key}" == "${previous}" ]]; then
      groups[last]+=",${test_name}"
      filters[last]+=",${package_name}.${test_name}"
    else
      last=$((last + 1))
      groups[last]="${test_name}"
      filters[last]="${package_name:-}.${test_name}"
    fi
    previous="${key}"
  done
}

makevn_run_test_sequence() {
  local repo_root="$1"
  local passed=0 failed=0
  local -a groups=() filters=()
  local batch_filter=""
  makevn_group_test_classes "${repo_root}" || return $?
  total=${#groups[@]}
  printf '%s\n' "$(makevn_accent "Running ${#test_names[@]} tests in ${total} Maven groups.")"
  for test_name in "${groups[@]}"; do
    batch_filter=""
    if [[ "${test_name}" == *,* ]]; then
      batch_filter="${filters[index]}"
    fi
    index=$((index + 1))
    printf '%s\n' "$(makevn_dim "[${index}/${total}] ${test_name}")"
    if makevn_run_selected_test_phase "${repo_root}" "${test_name}" "${fast_mode}" ${extra_args[@]+"${extra_args[@]}"}; then
      passed=$((passed + 1))
    else
      failed=$((failed + 1))
      failed_names="$(makevn_append_word "${failed_names}" "${test_name}")"
    fi
  done

  makevn_test_sequence_summary "${repo_root}" "${total}" "${passed}" "${failed}"
  if [[ -n "${failed_names}" ]]; then
    printf '%s\n' "$(makevn_warn "fail some selected tests failed: ${failed_names}")" >&2
    return 1
  fi

  printf '%s\n' "$(makevn_accent "ok selected tests completed")"
}

# MCP owns daemon process groups. Direct CLI calls follow availability.
makevn_select_daemon() {
  if [[ -n "${MAKEVN_MCP_PHASE_OUT:-}" ]]; then
    printf '%s\n' "$1"
  elif type -P mvnd >/dev/null; then
    printf 'true\n'
  else
    printf 'false\n'
  fi
}

makevn_selected_tests_include_it() {
  local maven_base_path module_path module_base_path package_name test_name test_mode selector
  maven_base_path="$(makevn_detect_maven_base_path "$1")" || return 1
  shift
  for selector in "$@"; do
    test_name="${selector%%#*}"
    test_name="${test_name%%\$*}"
    if makevn_resolve_test_class 2>/dev/null && [[ "${test_mode}" == integration ]]; then
      return 0
    fi
  done
  return 1
}

cmd_test() {
  local repo_root="$1"
  local fast_mode=false
  local use_mvnd=false batch_filter="" compose_file=""
  local -a original_args=("${@:2}")
  local name_arg=""
  local test_name=""
  local failed_names=""
  local index=0
  local total=0
  local -a name_args
  local -a split_names
  local -a test_names
  local -a extra_args

  shift
  name_args=()
  split_names=()
  test_names=()
  extra_args=()

  makevn_parse_test_options "$@"
  makevn_collect_test_names
  if [[ "${fast_mode}" == true && ${#test_names[@]} -eq 0 ]]; then
    makevn_die "test --fast requires at least one --name"
  fi

  if [[ "${use_mvnd}" == true && ${#test_names[@]} -eq 0 ]]; then
    makevn_die "test --mvnd requires at least one --name"
  fi

  if [[ ${#test_names[@]} -eq 0 ]]; then
    makevn_run_all_tests "${repo_root}"
    return $?
  fi

  if makevn_managed_it_requested && makevn_selected_tests_include_it "${repo_root}" "${test_names[@]}"; then
    makevn_load_config "${repo_root}"
    compose_file="$(makevn_boot_compose_file_path "${repo_root}" || true)"
    if [[ -f "${compose_file}" ]]; then
      makevn_run_managed_it "${repo_root}" test "${compose_file}" "${original_args[@]}"
      return $?
    fi
  fi

  use_mvnd="$(makevn_select_daemon "$use_mvnd")"
  if [[ ${#test_names[@]} -eq 1 ]]; then
    if [[ ${#extra_args[@]} -gt 0 ]]; then
      makevn_run_selected_test "${repo_root}" "${test_names[0]}" "${fast_mode}" "${extra_args[@]}"
    else
      makevn_run_selected_test "${repo_root}" "${test_names[0]}" "${fast_mode}"
    fi
    return $?
  fi

  makevn_run_test_sequence "${repo_root}"
}

cmd_verify_ut() {
  local repo_root="$1"
  local cli_flags_value=""
  local coverage_prop_flags_value=""
  local -a cli_flags=()
  local -a coverage_prop_flags=()

  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_reject_verify_skip_flags verify-ut "$@"
  cli_flags_value="$(makevn_coverage_cli_flags "${repo_root}")"
  if [[ -n "${cli_flags_value}" ]]; then
    read -r -a cli_flags <<< "${cli_flags_value}"
  fi
  coverage_prop_flags_value="$(makevn_coverage_prop_flags "${repo_root}")"
  if [[ -n "${coverage_prop_flags_value}" ]]; then
    read -r -a coverage_prop_flags <<< "${coverage_prop_flags_value}"
  fi
  if [[ ${#cli_flags[@]} -gt 0 ]]; then
    makevn_run_maven_goal "${repo_root}" verify verify-ut verify-ut \
      "${cli_flags[@]}" \
      "${coverage_prop_flags[@]}" \
      -DskipITs \
      -DfailIfNoTests=false \
      -Dmaven.test.failure.ignore=false \
      "$@"
  else
    makevn_run_maven_goal "${repo_root}" verify verify-ut verify-ut \
      "${coverage_prop_flags[@]}" \
      -DskipITs \
      -DfailIfNoTests=false \
      -Dmaven.test.failure.ignore=false \
      "$@"
  fi
}

makevn_require_jacoco_xml_report() {
  local maven_base_path="$1"
  local jacoco_xml_count=""

  jacoco_xml_count="$(find "${maven_base_path}" -path '*/target/*' -name 'jacoco.xml' -type f -print 2>/dev/null | wc -l | tr -d '[:space:]')"
  if [[ ! "${jacoco_xml_count}" =~ ^[1-9][0-9]*$ ]]; then
    makevn_die "coverage verification completed without finding a JaCoCo XML report under target. Ensure jacoco:report runs during or before verify (for example, bind it to the verify phase); -Djacoco.skip=false enables instrumentation but does not generate the XML report."
  fi
}

makevn_remove_jacoco_xml_reports() {
  local maven_base_path="$1"
  local xml_path=""

  while IFS= read -r xml_path; do
    [[ -n "${xml_path}" ]] || continue
    rm -f "${xml_path}"
  done < <(find "${maven_base_path}" -path '*/target/*' -name 'jacoco.xml' -type f -print 2>/dev/null)
}

cmd_verify_ut_coverage() {
  local repo_root="$1"
  local maven_base_path=""
  local rc=0

  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  [[ -n "${maven_base_path}" ]] || makevn_die "No Maven project detected in ${repo_root}"
  makevn_archive_focused_html_if_needed "${repo_root}" || return $?
  makevn_remove_jacoco_xml_reports "${maven_base_path}"
  if cmd_verify_ut "${repo_root}" "${@:2}"; then
    rc=0
  else
    rc=$?
  fi
  [[ ${rc} -eq 0 ]] || return ${rc}
  makevn_require_jacoco_xml_report "${maven_base_path}"
  rm -f "$(makevn_state_dir "${repo_root}")/focused-coverage/run.json"
  makevn_print_jacoco_report_hint "${maven_base_path}"
  return ${rc}
}

cmd_verify_it() {
  local repo_root="$1"
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_reject_verify_skip_flags verify-it "$@"
  local compose_file=""
  if makevn_managed_it_requested; then
    makevn_load_config "${repo_root}"
    compose_file="$(makevn_boot_compose_file_path "${repo_root}" || true)"
    if [[ -f "${compose_file}" ]]; then
      makevn_run_managed_it "${repo_root}" verify-it "${compose_file}" -- "$@"
      return $?
    fi
  fi
  makevn_export_local_containers "${repo_root}" || return $?
  if [[ "${MAKEVN_MANAGED_IT_ACTIVE:-}" != true ]] && makevn_verify_requires_boot_docker "${repo_root}"; then
    cmd_docker_ps_required "${repo_root}" || return $?
  fi
  makevn_run_verify_it_goal "${repo_root}" verify-it "$@"
}

cmd_verify_it_coverage() {
  local repo_root="$1"
  local maven_base_path=""
  local rc=0

  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  [[ -n "${maven_base_path}" ]] || makevn_die "No Maven project detected in ${repo_root}"
  makevn_archive_focused_html_if_needed "${repo_root}" || return $?
  makevn_remove_jacoco_xml_reports "${maven_base_path}"
  if cmd_verify_it "${repo_root}" "${@:2}"; then
    rc=0
  else
    rc=$?
  fi
  [[ ${rc} -eq 0 ]] || return ${rc}
  makevn_require_jacoco_xml_report "${maven_base_path}"
  rm -f "$(makevn_state_dir "${repo_root}")/focused-coverage/run.json"
  makevn_print_jacoco_report_hint "${maven_base_path}"
  return ${rc}
}

cmd_verify() {
  local repo_root="$1"
  local local_containers=""
  shift
  [[ "${1:-}" == "--" ]] && shift
  makevn_reject_verify_skip_flags verify "$@"
  local compose_file=""
  if makevn_managed_it_requested; then
    makevn_load_config "${repo_root}"
    compose_file="$(makevn_boot_compose_file_path "${repo_root}" || true)"
    if [[ -f "${compose_file}" ]]; then
      makevn_run_managed_it "${repo_root}" verify "${compose_file}" -- "$@"
      return $?
    fi
  fi
  makevn_export_local_containers "${repo_root}" || return $?
  if [[ "${MAKEVN_MANAGED_IT_ACTIVE:-}" != true ]] && makevn_verify_requires_boot_docker "${repo_root}"; then
    cmd_docker_ps_required "${repo_root}" || return $?
  fi
  makevn_load_profile "${repo_root}"
  local_containers="$(makevn_effective_local_containers "${repo_root}" "${MAKEVN_PROFILE_VERIFY_IT_LOCAL_CONTAINERS:-}")" || return $?
  # Propagate isolated worktree ports into the IT JVM environment so Spring
  # contexts resolve ${<SERVICE>_HOST_PORT}-style settings against this stack.
  makevn_load_isolated_ports "${repo_root}" "$(makevn_boot_compose_file_path "${repo_root}" || true)" || return $?
  if [[ -n "${local_containers}" ]]; then
    LOCAL_CONTAINERS="${local_containers}" makevn_run_maven_goal "${repo_root}" verify verify verify -Dmaven.build.cache.enabled=false "$@"
  else
    makevn_run_maven_goal "${repo_root}" verify verify verify -Dmaven.build.cache.enabled=false "$@"
  fi
}

cmd_pr_verify() {
  local repo_root="$1"
  local maven_base_path=""
  local maven_executable=""
  local cli_flags_value=""
  local rc=0
  local -a cli_flags=()
  local -a coverage_prop_flags=()
  local -a extra_args
  local -a maven_args=()

  shift
  extra_args=()
  if [[ "${1:-}" == "--" ]]; then
    shift
    extra_args=("$@")
  elif [[ $# -gt 0 ]]; then
    makevn_die "pr-verify only accepts extra Maven args after '--'"
  fi

  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  [[ -n "${maven_base_path}" ]] || makevn_die "No Maven project detected in ${repo_root}"
  maven_executable="$(makevn_maven_executable "${repo_root}" "${maven_base_path}")" || return $?
  cli_flags_value="$(makevn_maven_cli_flags_for_command "${repo_root}" verify)"
  cli_flags_value="$(makevn_append_word "${cli_flags_value}" "-B")"
  cli_flags_value="$(makevn_append_word "${cli_flags_value}" "-nsu")"
  if [[ -n "${cli_flags_value}" ]]; then
    read -r -a cli_flags <<< "${cli_flags_value}"
  fi

  maven_args=("${maven_executable}")
  if [[ ${#cli_flags[@]} -gt 0 ]]; then
    maven_args+=("${cli_flags[@]}")
  fi
  maven_args+=(-f "${maven_base_path}/pom.xml" clean verify)
  read -r -a coverage_prop_flags <<< "$(makevn_coverage_prop_flags "${repo_root}")"
  if [[ ${#coverage_prop_flags[@]} -gt 0 ]]; then
    maven_args+=("${coverage_prop_flags[@]}")
  fi
  maven_args+=(-DskipITs -DfailIfNoTests=false -Dmaven.test.failure.ignore=false -Dmaven.build.cache.enabled=false)
  if [[ ${#extra_args[@]} -gt 0 ]]; then
    maven_args+=("${extra_args[@]}")
  fi

  MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" code "${maven_base_path}" pr-verify pr-verify pr-verify "${maven_args[@]}"
  rc=$?
  [[ ${rc} -eq 0 ]] && makevn_print_jacoco_report_hint "${maven_base_path}"
  return ${rc}
}

cmd_format() {
  local repo_root="$1"
  local apply=false
  local use_daemon=false module=""
  local maven_base_path=""
  local goal=""
  local scope=""
  local -a files=() extra_args

  shift
  extra_args=()
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --apply)
        apply=true
        shift
        ;;
      --module)
        module="${2:-}"
        [[ "${module}" =~ ^[[:alnum:]_.:/][[:alnum:]_.:/-]*(,[[:alnum:]_.:/][[:alnum:]_.:/-]*)*$ ]] ||
          makevn_die "format --module requires comma-separated Maven modules"
        shift 2
        ;;
      --files)
        [[ $# -ge 2 && -n "$2" ]] || makevn_die "--files requires a checkout-relative path"
        files+=("$2")
        shift 2
        ;;
      --scope)
        [[ "${2:-}" == changed ]] || makevn_die "format --scope requires changed"
        scope=changed
        shift 2
        ;;
      --mvnd)
        use_daemon=true
        shift
        ;;
      --)
        shift
        extra_args=("$@")
        break
        ;;
      *)
        makevn_die "Unknown format option: $1"
        ;;
    esac
  done

  if [[ -n "${scope}" || ${#files[@]} -gt 0 ]]; then
    [[ -n "${MAKEVN_RUST_RUNTIME:-}" ]] || makevn_die "Scoped formatting requires the MakeVN Rust runtime"
    "${MAKEVN_RUST_RUNTIME}" --makevn-scoped-format "${repo_root}" "${apply}" "${scope}" "${module}" "${use_daemon}" \
      ${files[@]+"${files[@]}"} -- ${extra_args[@]+"${extra_args[@]}"}
    return $?
  fi

  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  [[ -n "${maven_base_path}" ]] || makevn_die "No Maven project detected in ${repo_root}"
  goal="$(makevn_format_goal_for_project "${repo_root}" "${maven_base_path}" "${apply}")"

  use_daemon="$(makevn_select_daemon "$use_daemon")"
  if [[ -n "${module}" ]]; then
    extra_args+=(-pl "${module}")
  fi
  makevn_run_maven_goal_with_daemon "${use_daemon}" "${repo_root}" "${goal}" format format \
    ${extra_args[@]+"${extra_args[@]}"}
}

makevn_format_goal_for_project() {
  local repo_root="$1"
  local maven_base_path="$2"
  local apply="$3"
  local detected_goal=""

  makevn_load_config "${repo_root}"
  if [[ "${apply}" == true && -n "${MAKEVN_FORMAT_APPLY_GOAL:-}" ]]; then
    printf '%s\n' "${MAKEVN_FORMAT_APPLY_GOAL}"
    return 0
  fi
  if [[ "${apply}" != true && -n "${MAKEVN_FORMAT_CHECK_GOAL:-}" ]]; then
    printf '%s\n' "${MAKEVN_FORMAT_CHECK_GOAL}"
    return 0
  fi

  detected_goal="$(makevn_detect_format_plugin_goal "${maven_base_path}" "${apply}" || true)"
  if [[ -n "${detected_goal}" ]]; then
    printf '%s\n' "${detected_goal}"
    return 0
  fi

  makevn_die "No formatting plugin configured for this Maven project. Add MAKEVN_FORMAT_CHECK_GOAL and MAKEVN_FORMAT_APPLY_GOAL to .makevn/config, or declare a supported formatter plugin in pom.xml."
}

makevn_detect_format_plugin_goal() {
  local maven_base_path="$1"
  local apply="$2"
  local pom_path=""
  local detected_goal=""

  while IFS= read -r pom_path; do
    [[ -f "${pom_path}" ]] || continue
    detected_goal="$(MAKEVN_FORMAT_APPLY="${apply}" perl -0ne '
      my $apply = $ENV{"MAKEVN_FORMAT_APPLY"} || "false";

      sub tag_value {
        my ($xml, $tag) = @_;
        return $1 if $xml =~ m{<$tag(?:\s[^>]*)?>\s*([^<]+?)\s*</$tag>}s;
        return "";
      }

      sub has_goal {
        my ($xml, $goal) = @_;
        return $xml =~ m{<goal(?:\s[^>]*)?>\s*\Q$goal\E\s*</goal>}s;
      }

      while (m{<plugin(?:\s[^>]*)?>.*?</plugin>}sg) {
        my $plugin = $&;
        my $group_id = tag_value($plugin, "groupId");
        my $artifact_id = tag_value($plugin, "artifactId");
        next unless $artifact_id;

        if ($artifact_id eq "spotless-maven-plugin") {
          print $apply eq "true" ? "spotless:apply\n" : "spotless:check\n";
          exit 0;
        }
        if ($artifact_id eq "fmt-maven-plugin") {
          print $apply eq "true" ? "fmt:format\n" : "fmt:check\n";
          exit 0;
        }
        if ($artifact_id eq "formatter-maven-plugin") {
          print $apply eq "true" ? "formatter:format\n" : "formatter:validate\n";
          exit 0;
        }

        my $looks_like_formatter =
          $artifact_id =~ /(?:^|[-_.])(?:java)?format(?:ter)?(?:[-_.]|$)/i ||
          $plugin =~ m{<googleJavaFormat(?:\s|/|>)}s;
        next unless $looks_like_formatter && $group_id;

        my $goal = "";
        if ($apply eq "true") {
          $goal = has_goal($plugin, "apply") ? "apply" : has_goal($plugin, "format") ? "format" : "apply";
        } else {
          $goal = has_goal($plugin, "validate") ? "validate" : has_goal($plugin, "check") ? "check" : "validate";
        }

        print "$group_id:$artifact_id:$goal\n";
        exit 0;
      }
    ' "${pom_path}")"
    if [[ -n "${detected_goal}" ]]; then
      printf '%s\n' "${detected_goal}"
      return 0
    fi
  done < <(
    if [[ -f "${maven_base_path}/pom.xml" ]]; then
      printf '%s\n' "${maven_base_path}/pom.xml"
    fi
    find "${maven_base_path}" \
      \( -path '*/target/*' -o -path '*/node_modules/*' -o -path "${maven_base_path}/pom.xml" \) -prune \
      -o -name pom.xml -type f -print 2>/dev/null | LC_ALL=C sort
  )
}

# Uses the owning command's local option/argument state (Bash dynamic scope).
makevn_parse_checkstyle_options() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --module)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --module"
        module="$2"
        shift 2
        ;;
      --verbose)
        verbose=true
        shift
        ;;
      --)
        shift
        extra_args=("$@")
        break
        ;;
      *)
        makevn_die "Unknown checkstyle option: $1"
        ;;
    esac
  done

  return 0
}

# Uses the owning command's local option/argument state (Bash dynamic scope).
makevn_normalize_checkstyle_module() {
  local repo_root="$1" maven_base_path="$2"
  if [[ -n "${module}" && ! -f "${repo_root}/pom.xml" ]]; then
    maven_base_rel="${maven_base_path#${repo_root}/}"
    if [[ "${module}" == "${maven_base_rel}" || "${module}" == "$(basename "${maven_base_path}")" ]]; then
      module=""
    fi
  fi
  return 0
}

# Uses the owning command's local option/argument state (Bash dynamic scope).
makevn_build_checkstyle_args() {
  maven_args=("${maven_executable}")
  if [[ ${#maven_cli_flags[@]} -gt 0 ]]; then
    maven_args+=("${maven_cli_flags[@]}")
  fi
  if [[ "${verbose}" != true ]]; then
    maven_args+=("-q")
  fi
  maven_args+=(-f "${maven_base_path}/pom.xml")
  if [[ -n "${module}" ]]; then
    maven_args+=(-pl "${module}")
  fi
  maven_args+=("${checkstyle_goal}")
  if [[ "${verbose}" == true ]]; then
    maven_args+=(-Dcheckstyle.consoleOutput=true)
  fi
  if [[ ${#extra_args[@]} -gt 0 ]]; then
    maven_args+=("${extra_args[@]}")
  fi

  return 0
}

cmd_checkstyle() {
  local repo_root="$1"
  local module=""
  local verbose=false
  local maven_base_path=""
  local maven_base_rel=""
  local maven_executable=""
  local checkstyle_goal=""
  local maven_cli_flags_value=""
  local -a maven_cli_flags
  local -a maven_args
  local -a extra_args

  shift
  maven_cli_flags=()
  maven_args=()
  extra_args=()
  makevn_parse_checkstyle_options "$@"
  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  [[ -n "${maven_base_path}" ]] || makevn_die "No Maven project detected in ${repo_root}"
  makevn_normalize_checkstyle_module "${repo_root}" "${maven_base_path}"
  checkstyle_goal="$(makevn_checkstyle_goal_for_project "${repo_root}" "${maven_base_path}")"
  maven_executable="$(makevn_maven_executable "${repo_root}" "${maven_base_path}")" || return $?
  maven_cli_flags_value="$(makevn_maven_cli_flags_for_command "${repo_root}" checkstyle)"
  if [[ -n "${maven_cli_flags_value}" ]]; then
    read -r -a maven_cli_flags <<< "${maven_cli_flags_value}"
  fi

  makevn_build_checkstyle_args
  MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" code "${maven_base_path}" checkstyle checkstyle checkstyle "${maven_args[@]}"
}

makevn_checkstyle_goal_for_project() {
  local repo_root="$1"
  local maven_base_path="$2"
  local detected_goal=""

  makevn_load_config "${repo_root}"
  if [[ -n "${MAKEVN_CHECKSTYLE_GOAL:-}" ]]; then
    printf '%s\n' "${MAKEVN_CHECKSTYLE_GOAL}"
    return 0
  fi

  detected_goal="$(makevn_detect_checkstyle_plugin_goal "${maven_base_path}" || true)"
  if [[ -n "${detected_goal}" ]]; then
    printf '%s\n' "${detected_goal}"
    return 0
  fi
  detected_goal="$(makevn_detect_format_plugin_goal "${maven_base_path}" false || true)"
  if [[ -n "${detected_goal}" ]]; then
    printf '%s\n' "${detected_goal}"
    return 0
  fi

  makevn_die "No Checkstyle plugin configured for this Maven project. Add MAKEVN_CHECKSTYLE_GOAL to .makevn/config, or declare maven-checkstyle-plugin or a formatter validation plugin in pom.xml."
}

makevn_detect_checkstyle_plugin_goal() {
  local maven_base_path="$1"
  local pom_path=""
  local detected_goal=""

  while IFS= read -r pom_path; do
    [[ -f "${pom_path}" ]] || continue
    detected_goal="$(perl -0ne '
      sub tag_value {
        my ($xml, $tag) = @_;
        return $1 if $xml =~ m{<$tag(?:\s[^>]*)?>\s*([^<]+?)\s*</$tag>}s;
        return "";
      }

      while (m{<plugin(?:\s[^>]*)?>.*?</plugin>}sg) {
        my $plugin = $&;
        my $group_id = tag_value($plugin, "groupId");
        my $artifact_id = tag_value($plugin, "artifactId");
        next unless $artifact_id eq "maven-checkstyle-plugin";

        if ($group_id && $group_id ne "org.apache.maven.plugins") {
          print "$group_id:$artifact_id:check\n";
        } else {
          print "org.apache.maven.plugins:maven-checkstyle-plugin:check\n";
        }
        exit 0;
      }
    ' "${pom_path}")"
    if [[ -n "${detected_goal}" ]]; then
      printf '%s\n' "${detected_goal}"
      return 0
    fi
  done < <(
    if [[ -f "${maven_base_path}/pom.xml" ]]; then
      printf '%s\n' "${maven_base_path}/pom.xml"
    fi
    find "${maven_base_path}" \
      \( -path '*/target/*' -o -path '*/node_modules/*' -o -path "${maven_base_path}/pom.xml" \) -prune \
      -o -name pom.xml -type f -print 2>/dev/null | LC_ALL=C sort
  )
}

# Each selected test owns an immutable completion record, including failures.
makevn_run_selected_test_phase() (
  local repo_root="$1" test_name="$2" started="${SECONDS}" rc=0
  if [[ -n "${MAKEVN_BACKEND_METADATA_OUT:-}" ]]; then
    : > "${MAKEVN_BACKEND_METADATA_OUT}"
  fi
  [[ -z "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]] || : > "${MAKEVN_BACKEND_DETAIL_OUT}"
  if makevn_run_selected_test "$@"; then rc=0; else rc=$?; fi
  makevn_archive_selected_test "${repo_root}" "${test_name}" "${rc}" "$((SECONDS - started))"
  exit "${rc}"
)

makevn_archive_selected_test() {
  local repo_root="$1" test_name="$2" rc="$3" duration="$4"
  local command_key="${5:-test}" phase_title="${test_name}"
  [[ "${command_key}" != test ]] || phase_title="test ${test_name}"
  [[ -n "${MAKEVN_BACKEND_PHASE_DIR:-}" ]] || return 0
  local record="${MAKEVN_BACKEND_PHASE_DIR}/${index}" tmp
  tmp="$(mktemp "${record}.tmp.XXXXXX")"
  if [[ -s "${MAKEVN_BACKEND_METADATA_OUT:-}" ]]; then
    cp "${MAKEVN_BACKEND_METADATA_OUT}" "${tmp}"
  else
    printf 'command=%s\nrepo=%s\ncwd=%s\nlog_path=\nrelative_log_path=\ncommand_display=makevn %s\ntitle=%s\n' "${command_key}" "${repo_root}" "${repo_root}" "${command_key}" "${phase_title}" > "${tmp}"
  fi
  printf '\nduration_seconds=%s\nexit_code=%s\n' "${duration}" "${rc}" >> "${tmp}"
  [[ -z "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]] || cp "${MAKEVN_BACKEND_DETAIL_OUT}" "${record}.detail"
  mv "${tmp}" "${record}"
}

makevn_test_sequence_summary() {
  local repo_root="$1" total="$2" passed="$3" failed="$4"
  local summary="Test selections: ${total} attempted, ${passed} succeeded, ${failed} failed"
  if [[ ${#test_names[@]} -gt ${total} ]]; then
    summary="Test groups: ${total} attempted, ${passed} succeeded, ${failed} failed"
  fi
  printf '%s\n' "${summary}"
  [[ -n "${MAKEVN_BACKEND_PHASE_DIR:-}" ]] || return 0
  local rc=0
  [[ "${failed}" == 0 ]] || rc=1
  local test_name="${summary}" index="$((index + 1))"
  local MAKEVN_BACKEND_METADATA_OUT='' MAKEVN_BACKEND_DETAIL_OUT=''
  makevn_archive_selected_test "${repo_root}" "${test_name}" "${rc}" 0
}
