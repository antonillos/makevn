#!/usr/bin/env bash
set -euo pipefail

# Stop terminal animation before a human prompt; never consume the user's input.
makevn_frontend_prompt_sync() {
  [[ -n "${MAKEVN_FRONTEND_PROMPT_SYNC:-}" ]] || return 0
  printf '%s\n' "$1" > "${MAKEVN_FRONTEND_PROMPT_SYNC}"
  local attempt
  for attempt in {1..100}; do
    [[ "$(cat "${MAKEVN_FRONTEND_PROMPT_SYNC}")" != "$2" ]] || return 0
    sleep 0.02
  done
  printf 'Unable to %s terminal telemetry safely.\n' "$1" >&2
  return 1
}

makevn_pause_frontend_for_prompt() {
  makevn_frontend_prompt_sync pause paused
}

makevn_resume_frontend_after_prompt() {
  makevn_frontend_prompt_sync resume running
}

makevn_read_editable_default() {
  local prompt="$1"
  local default_value="$2"
  local value=""

  if command -v zsh >/dev/null 2>&1 && [[ -r /dev/tty && -w /dev/tty ]]; then
    if value="$(MAKEVN_READ_PROMPT="${prompt}" MAKEVN_READ_DEFAULT="${default_value}" zsh -fc '
      # Without rc files zsh starts vared with an empty keymap where editing
      # keys insert literally; emulate emacs bindings explicitly.
      autoload -Uz zle 2>/dev/null
      bindkey -e 2>/dev/null
      value="${MAKEVN_READ_DEFAULT}"
      vared -p "${MAKEVN_READ_PROMPT}" value < /dev/tty > /dev/tty
      print -r -- "${value}"
    ')"; then
      value="$(makevn_trim "${value}")"
      [[ -n "${value}" ]] || value="${default_value}"
      printf '%s\n' "${value}"
      return 0
    fi
  fi

  if [[ -t 0 ]] && (( BASH_VERSINFO[0] >= 4 )); then
    read -r -e -i "${default_value}" -p "${prompt}" value || return 1
  else
    printf '%s' "${prompt}" >&2
    if [[ -t 0 ]]; then
      read -r value || return 1
    else
      read -r value </dev/tty || return 1
    fi
  fi
  value="$(makevn_trim "${value}")"
  [[ -n "${value}" ]] || value="${default_value}"
  printf '%s\n' "${value}"
}

makevn_read_choice() {
  local value=""

  if [[ -t 0 ]]; then
    read -r value
  else
    read -r value </dev/tty
  fi

  value="$(makevn_trim "${value//$'\r'/}")"
  printf '%s\n' "${value}"
}

makevn_read_choice_into() {
  local variable_name="$1"
  local value=""

  if [[ -r /dev/tty ]]; then
    IFS= read -r value </dev/tty
  else
    IFS= read -r value
  fi

  value="$(makevn_trim "${value//$'\r'/}")"
  printf -v "${variable_name}" '%s' "${value}"
}

makevn_doctor_progress() {
  local message="$1"
  if [[ -n "${MAKEVN_MCP_PHASE_OUT:-}" ]]; then
    printf '%s\n' "${message}" > "${MAKEVN_MCP_PHASE_OUT}" || true
  fi
  makevn_start_state_phase "${message}"
  [[ "${MAKEVN_COMPACT_OUTPUT:-}" != "1" ]] || return 0
  [[ -t 2 ]] || return 0
  [[ -z "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]] || return 0
  printf '%s %s\n' "$(makevn_dim '…')" "${message}" >&2
}

# Updates the caller-local detected_app_health_url without affecting other prompts.
makevn_resolve_doctor_app_health_url() {
  local repo_root="$1"
  local app_http="$2"

  makevn_load_config "${repo_root}"
  if [[ -n "${MAKEVN_APP_HEALTH_URL:-}" ]]; then
    detected_app_health_url="${MAKEVN_APP_HEALTH_URL} (from config)"
    return 0
  fi
  [[ "${app_http}" == "yes" ]] || return 0
  [[ -f "$(makevn_config_path "${repo_root}")" && -t 0 && -t 2 && "${MAKEVN_COMPACT_OUTPUT:-}" != "1" ]] || return 0
  makevn_prompt_doctor_app_health_url "${repo_root}"
}

makevn_doctor_suggest_app_health_url() {
  local maven_base_path="$1"
  local port=""
  local context_path=""

  port="$(makevn_detect_app_port "${maven_base_path}")"
  context_path="$(makevn_detect_app_context_path "${maven_base_path}")"
  context_path="/${context_path#/}"
  printf 'http://localhost:%s%s/health\n' "${port}" "${context_path%/}"
}

# Updates the caller-local detected_app_health_url only after a confirmed input.
makevn_prompt_doctor_app_health_url() {
  makevn_pause_frontend_for_prompt
  local rc=0
  makevn_prompt_doctor_app_health_url_paused "$@" || rc=$?
  makevn_resume_frontend_after_prompt
  return "${rc}"
}

makevn_prompt_doctor_app_health_url_paused() {
  local repo_root="$1"
  local health_input=""
  local default_health_url="${detected_app_health_url}"
  if [[ -n "${default_health_url}" ]]; then
    makevn_print_question "Detected app health URL: ${default_health_url}"
  else
    default_health_url="$(makevn_doctor_suggest_app_health_url "${maven_base_path}")"
    makevn_print_question "No application health URL detected. Suggested URL (not verified): ${default_health_url}"
  fi
  printf '%s\n' "$(makevn_dim 'Edit the URL or press Enter to confirm it; type skip to leave configuration unchanged.')" >&2
  while true; do
    health_input="$(makevn_read_editable_default "Health URL [${default_health_url}]: " "${default_health_url}")" || return 0
    [[ "${health_input}" != "skip" ]] || return 0
    if makevn_validate_doctor_setting app_health_url "${health_input}"; then
      makevn_update_config_app_health_url "${repo_root}" "${health_input}" || return $?
      detected_app_health_url="${health_input}"
      printf '%s\n' "$(makevn_dim "Saved to .makevn/config (MAKEVN_APP_HEALTH_URL).")" >&2
      return 0
    fi
    printf '%s\n' 'Invalid health URL. Use http:// or https:// without whitespace.' >&2
  done
}

# Record successful analysis without creating initialization state in new repos.
makevn_doctor_record_build() {
  local repo_root="$1"
  local state_dir
  state_dir="$(makevn_state_dir "${repo_root}")"
  MAKEVN_DOCTOR_PREVIOUS_VERSION="unknown"
  MAKEVN_DOCTOR_BUILD_STATUS="unknown"
  if [[ -f "${state_dir}/doctor-version" ]]; then
    IFS= read -r MAKEVN_DOCTOR_PREVIOUS_VERSION < "${state_dir}/doctor-version" || true
    MAKEVN_DOCTOR_BUILD_STATUS="changed"
    if [[ "${MAKEVN_DOCTOR_PREVIOUS_VERSION}" == "${MAKEVN_VERSION}" ]]; then
      MAKEVN_DOCTOR_BUILD_STATUS="current"
    fi
  fi
  [[ -d "${state_dir}" ]] || return 0
  local stamp
  stamp="$(mktemp "${state_dir}/doctor-version.XXXXXX")"
  printf '%s\n' "${MAKEVN_VERSION}" > "${stamp}"
  mv -f "${stamp}" "${state_dir}/doctor-version"
}

# Classify persisted initialization before doctor refreshes detected metadata.
makevn_doctor_initialization_status() {
  local repo_root="$1"
  if [[ ! -f "$(makevn_manifest_path "${repo_root}")" ]]; then
    printf 'not initialized\n'
  elif [[ ! -f "$(makevn_config_path "${repo_root}")" || ! -f "$(makevn_profile_path "${repo_root}")" || ! -f "$(makevn_state_json_path "${repo_root}")" ]]; then
    printf 'incomplete\n'
  elif [[ "$(makevn_manifest_value "${repo_root}" makevn_version || true)" != "${MAKEVN_VERSION}" ]]; then
    printf 'stale\n'
  else
    printf 'initialized\n'
  fi
}

makevn_collect_doctor_snapshot() {
  local repo_root="$1"
  makevn_require_unambiguous_maven_project "${repo_root}"
  local maven_base_path=""
  local code_tool_versions=""
  local karate_tool_versions=""
  local code_java_version=""
  local code_tool_versions_java_version=""
  local app_runnable="no"
  local app_http="no"
  local code_java_home=""
  local code_exact_java_home=""
  local code_java_home_recommendation=""
  local compatible_code_java_homes=""
  local karate_java_home=""
  local code_java_version_line=""
  local karate_java_version_line=""
  local run_configured="no"
  local current_status="not initialized"
  local repo_support_status=""
  local checkstyle_available="no"
  local profile_path=""
  local profile_status="not generated"
  local detected_workflow_files=""
  local detected_maven_cli_flags=""
  local detected_maven_prop_flags=""
  local detected_maven_cache_source="unresolved"
  local detected_app_health_url=""
  local detected_coverage_activation=""
  local detected_coverage_threshold=""
  local detected_coverage_changes_threshold=""
  local detected_jacoco_report_layout=""
  local detected_jacoco_report_dir=""
  local detected_jacoco_xml_count=0
  local crap_analyzer="not installed"
  local external_crap_analyzer="${MAKEVN_CRAP4JAVA_JAR:-}"
  local compile_profile=""
  local build_profile=""
  local test_profile=""
  local verify_profile=""
  local compose_file=""
  local e2e_compose_file=""
  local local_containers_preference=""
  local verify_it_local_containers_default=""
  local local_containers_configured="no"
  local prompted_interactively="no"

  current_status="$(makevn_doctor_initialization_status "${repo_root}")"
  makevn_doctor_progress "Inspecting repository layout"
  if [[ -d "$(makevn_state_dir "${repo_root}")" && "${MAKEVN_COMPACT_OUTPUT:-}" != "1" ]]; then
    makevn_doctor_progress "Refreshing persisted profile"
    makevn_refresh_profile "${repo_root}"
  fi

  makevn_doctor_progress "Scanning workflow and Maven signals"
  makevn_detect_repo_profile "${repo_root}"
  detected_workflow_files="${MAKEVN_DETECTED_WORKFLOW_FILES:-}"
  detected_maven_cli_flags="${MAKEVN_DETECTED_MAVEN_CLI_FLAGS:-}"
  detected_maven_prop_flags="${MAKEVN_DETECTED_MAVEN_PROP_FLAGS:-}"
  detected_maven_cache_source="${MAKEVN_DETECTED_MAVEN_CACHE_SOURCE:-unresolved}"
  detected_app_health_url="${MAKEVN_DETECTED_APP_HEALTH_URL:-}"
  detected_coverage_activation="$(makevn_detected_coverage_activation_summary)"
  detected_coverage_threshold="${MAKEVN_DETECTED_COVERAGE_THRESHOLD:-}"
  detected_coverage_changes_threshold="${MAKEVN_DETECTED_COVERAGE_CHANGES_THRESHOLD:-}"
  compile_profile="$(makevn_detected_command_profile_summary compile)"
  build_profile="$(makevn_detected_command_profile_summary build)"
  test_profile="$(makevn_detected_command_profile_summary test)"
  verify_profile="$(makevn_detected_command_profile_summary verify)"
  app_runnable="${MAKEVN_DETECTED_APP_RUNNABLE:-no}"

  # Resolve compose file: config > profile > auto-detect > interactive prompt
  makevn_doctor_progress "Resolving Docker compose files"
  makevn_load_config "${repo_root}"
  if [[ "${MAKEVN_COMPOSE_FILE:-}" == none ]]; then
    compose_file="none"
  elif [[ -n "${MAKEVN_COMPOSE_FILE:-}" && -f "${MAKEVN_COMPOSE_FILE}" ]]; then
    compose_file="${MAKEVN_COMPOSE_FILE}"
  elif [[ -n "${MAKEVN_DETECTED_COMPOSE_FILE:-}" ]]; then
    compose_file="${MAKEVN_DETECTED_COMPOSE_FILE}"
  else
    # Multiple or zero compose files found - try to enumerate and ask
    local -a _found=()
    local _f
    while IFS= read -r _f; do
      [[ -n "${_f}" ]] && _found+=("${_f}")
    done < <(makevn_find_compose_files "${repo_root}")

    if [[ ${#_found[@]} -eq 0 ]]; then
      compose_file="not found"
    elif [[ ${#_found[@]} -eq 1 ]]; then
      compose_file="${_found[0]}"
    else
      # Multiple: ask interactively if we have a TTY
      if [[ -t 0 && -t 2 && "${MAKEVN_COMPACT_OUTPUT:-}" != "1" ]]; then
        makevn_pause_frontend_for_prompt
        makevn_print_question "Multiple docker-compose.yml files found. Select one:"
        local _i=1
        for _f in "${_found[@]}"; do
          printf '  [%d] %s\n' "${_i}" "${_f}" >&2
          _i=$((_i + 1))
        done
        local _choice=""
        while true; do
          printf '  [0] None\n  [p] Specify an absolute Compose file path\nEnter number [0-%d] or p: ' "${#_found[@]}" >&2
          makevn_read_choice_into _choice
          if [[ "${_choice}" == p ]]; then
            printf 'Absolute Compose file path: ' >&2
            makevn_read_choice_into _choice
            [[ "${_choice}" == /* && -f "${_choice}" ]] && break
          fi
          if [[ "${_choice}" =~ ^[0-9]+$ ]] && (( _choice >= 0 && _choice <= ${#_found[@]} )); then
            break
          fi
          printf '%s\n' "$(makevn_warn "Invalid selection. Try again.")" >&2
        done
        if [[ "${_choice}" == /* ]]; then
          compose_file="${_choice}"
        elif [[ "${_choice}" == 0 ]]; then
          compose_file=none
        else
          compose_file="${_found[$((_choice - 1))]}"
        fi
        prompted_interactively="yes"
        # Ensure config exists before persisting
        if [[ ! -f "$(makevn_config_path "${repo_root}")" ]]; then
          mkdir -p "$(makevn_state_dir "${repo_root}")"
          makevn_write_config "${repo_root}"
        fi
        makevn_update_config_compose_file "${repo_root}" "${compose_file}"
        printf '%s\n' "$(makevn_dim "Saved to .makevn/config (MAKEVN_COMPOSE_FILE).")" >&2
        makevn_resume_frontend_after_prompt
      else
        compose_file="ambiguous (${#_found[@]} files found; set MAKEVN_COMPOSE_FILE in .makevn/config)"
      fi
    fi
  fi

  # Resolve e2e compose file: config > profile > auto-detect > interactive prompt
  if [[ "${MAKEVN_E2E_COMPOSE_FILE:-}" == none ]]; then
    e2e_compose_file="none"
  elif [[ -n "${MAKEVN_E2E_COMPOSE_FILE:-}" && -f "${MAKEVN_E2E_COMPOSE_FILE}" ]]; then
    e2e_compose_file="${MAKEVN_E2E_COMPOSE_FILE}"
  elif [[ -n "${MAKEVN_DETECTED_E2E_COMPOSE_FILE:-}" ]]; then
    e2e_compose_file="${MAKEVN_DETECTED_E2E_COMPOSE_FILE}"
  else
    local -a _e2e_found=()
    local _ef
    while IFS= read -r _ef; do
      [[ -n "${_ef}" ]] && _e2e_found+=("${_ef}")
    done < <(makevn_find_e2e_compose_files "${repo_root}")

    if [[ ${#_e2e_found[@]} -eq 0 ]]; then
      e2e_compose_file="not found"
    elif [[ ${#_e2e_found[@]} -eq 1 ]]; then
      e2e_compose_file="${_e2e_found[0]}"
    else
      if [[ -t 0 && -t 2 && "${MAKEVN_COMPACT_OUTPUT:-}" != "1" ]]; then
        makevn_pause_frontend_for_prompt
        makevn_print_question "Multiple e2e docker-compose.yml files found. Select one:"
        local _i=1
        for _ef in "${_e2e_found[@]}"; do
          printf '  [%d] %s\n' "${_i}" "${_ef}" >&2
          _i=$((_i + 1))
        done
        local _echoice=""
        while true; do
          printf '  [0] None\n  [p] Specify an absolute Compose file path\nEnter number [0-%d] or p: ' "${#_e2e_found[@]}" >&2
          makevn_read_choice_into _echoice
          if [[ "${_echoice}" == p ]]; then
            printf 'Absolute Compose file path: ' >&2
            makevn_read_choice_into _echoice
            [[ "${_echoice}" == /* && -f "${_echoice}" ]] && break
          fi
          if [[ "${_echoice}" =~ ^[0-9]+$ ]] && (( _echoice >= 0 && _echoice <= ${#_e2e_found[@]} )); then
            break
          fi
          printf '%s\n' "$(makevn_warn "Invalid selection. Try again.")" >&2
        done
        if [[ "${_echoice}" == /* ]]; then
          e2e_compose_file="${_echoice}"
        elif [[ "${_echoice}" == 0 ]]; then
          e2e_compose_file=none
        else
          e2e_compose_file="${_e2e_found[$((_echoice - 1))]}"
        fi
        prompted_interactively="yes"
        if [[ ! -f "$(makevn_config_path "${repo_root}")" ]]; then
          mkdir -p "$(makevn_state_dir "${repo_root}")"
          makevn_write_config "${repo_root}"
        fi
        makevn_update_config_e2e_compose_file "${repo_root}" "${e2e_compose_file}"
        printf '%s\n' "$(makevn_dim "Saved to .makevn/config (MAKEVN_E2E_COMPOSE_FILE).")" >&2
        makevn_resume_frontend_after_prompt
      else
        e2e_compose_file="ambiguous (${#_e2e_found[@]} files found; set MAKEVN_E2E_COMPOSE_FILE in .makevn/config)"
      fi
    fi
  fi

  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  code_tool_versions="$(makevn_detect_code_tool_versions "${repo_root}" "${maven_base_path}" || true)"
  if [[ -n "${code_tool_versions}" ]]; then
    code_tool_versions_java_version="$(makevn_tool_versions_java_major "${code_tool_versions}" || true)"
  fi
  karate_tool_versions="$(makevn_detect_karate_tool_versions "${repo_root}" || true)"
  code_java_version="${MAKEVN_DETECTED_CODE_JAVA_VERSION:-}"
  if [[ -z "${code_java_version}" ]]; then
    makevn_load_profile "${repo_root}"
    code_java_version="${MAKEVN_PROFILE_CODE_JAVA_VERSION:-}"
  fi
  if [[ -z "${code_java_version}" ]]; then
    code_java_version="$(makevn_detect_java_version_from_pom "${maven_base_path}" || true)"
  fi
  if [[ -z "${code_java_version}" ]]; then
    code_java_version="${code_tool_versions_java_version}"
  fi
  if [[ "${app_runnable}" != "yes" ]]; then
    makevn_load_profile "${repo_root}"
    app_runnable="${MAKEVN_PROFILE_APP_RUNNABLE:-${app_runnable}}"
  fi
  if [[ "${app_runnable}" != "yes" ]] && makevn_detect_app_runnable "${repo_root}" "${maven_base_path}"; then
    app_runnable="yes"
  fi
  local MAKEVN_JDK_MAVEN_BASE_PATH="${maven_base_path}"
  export MAKEVN_JDK_MAVEN_BASE_PATH
  makevn_doctor_progress "Resolving Java homes"
  code_java_home="$(makevn_effective_java_home "${repo_root}" code "${maven_base_path}" || true)"
  if [[ -n "${code_tool_versions_java_version}" ]]; then
    code_exact_java_home="$(makevn_resolve_java_version_home "${code_tool_versions_java_version}" || true)"
    if [[ -z "${code_exact_java_home}" && -z "${MAKEVN_CODE_JAVA_HOME:-}" ]]; then
      compatible_code_java_homes="$(makevn_compatible_java_homes_csv "${code_tool_versions_java_version}" || true)"
      if [[ -n "${code_java_home}" ]]; then
        code_java_home_recommendation="No exact JDK ${code_tool_versions_java_version} detected from .tool-versions; using compatible newer JDK ${code_java_home}. To pin it, set MAKEVN_CODE_JAVA_HOME=\"${code_java_home}\" in .makevn/config."
      elif [[ -n "${compatible_code_java_homes}" ]]; then
        code_java_home_recommendation="No exact JDK ${code_tool_versions_java_version} detected from .tool-versions. Compatible newer local JDKs: ${compatible_code_java_homes}. Set MAKEVN_CODE_JAVA_HOME in .makevn/config after choosing one."
      else
        code_java_home_recommendation="No exact or compatible JDK ${code_tool_versions_java_version}+ detected from .tool-versions. Install a matching JDK or set MAKEVN_CODE_JAVA_HOME in .makevn/config."
      fi
    fi
  elif [[ -z "${code_java_home}" && -n "${code_java_version}" ]]; then
    compatible_code_java_homes="$(makevn_compatible_java_homes_csv "${code_java_version}" || true)"
    code_java_home_recommendation="No stable JDK ${code_java_version}+ detected. Automatic selection excludes EA/internal/project builds. Install a stable JDK or explicitly set MAKEVN_CODE_JAVA_HOME in .makevn/config."
  fi
  local java_enforcer_ranges=""
  java_enforcer_ranges="$(makevn_java_enforcer_ranges "${maven_base_path}")"
  if [[ -z "${code_java_home}" && -n "${java_enforcer_ranges}" ]]; then
    code_java_home_recommendation="No stable JDK satisfies Maven Enforcer requireJavaVersion: ${java_enforcer_ranges}. Install an accepted stable JDK; do not bypass Enforcer."
  fi
  makevn_doctor_java_selection "${repo_root}" "${maven_base_path}" "${code_java_version}" "${code_tool_versions}"
  karate_java_home="$(makevn_effective_java_home "${repo_root}" karate "${maven_base_path}" || true)"
  repo_support_status="$(makevn_repository_support_status "${repo_root}")"
  if [[ -n "${maven_base_path}" ]]; then
    detected_jacoco_report_layout="$(makevn_jacoco_report_layout "${maven_base_path}" || true)"
    detected_jacoco_report_dir="$(makevn_jacoco_report_dir "${maven_base_path}" || true)"
    detected_jacoco_xml_count="$(find "${maven_base_path}" -path '*/target/*' -name 'jacoco.xml' -type f 2>/dev/null | wc -l | tr -d '[:space:]')"
  fi

  makevn_load_config "${repo_root}"
  if [[ -n "${maven_base_path}" ]] && {
    [[ -n "${MAKEVN_CHECKSTYLE_GOAL:-}" ]] ||
      [[ -n "$(makevn_detect_checkstyle_plugin_goal "${maven_base_path}" || true)" ]] ||
      [[ -n "$(makevn_detect_format_plugin_goal "${maven_base_path}" false || true)" ]]
  }; then
    checkstyle_available="yes"
  fi
  if [[ -n "${external_crap_analyzer}" && -f "${external_crap_analyzer}" ]]; then
    crap_analyzer="${external_crap_analyzer} (from environment)"
  elif [[ -n "${MAKEVN_CRAP4JAVA_JAR:-}" && -f "${MAKEVN_CRAP4JAVA_JAR}" ]]; then
    crap_analyzer="${MAKEVN_CRAP4JAVA_JAR} (from config)"
  elif declare -F makevn_crap_cache_jar >/dev/null 2>&1; then
    local _cached_crap_jar=""
    _cached_crap_jar="$(makevn_crap_cache_jar || true)"
    [[ -n "${_cached_crap_jar}" && -f "${_cached_crap_jar}" ]] && crap_analyzer="${_cached_crap_jar} (managed)"
  fi

  profile_path="$(makevn_profile_path "${repo_root}")"
  [[ -f "${profile_path}" ]] && profile_status="${profile_path}"

  verify_it_local_containers_default="${MAKEVN_DETECTED_VERIFY_IT_LOCAL_CONTAINERS:-}"
  if [[ -z "${verify_it_local_containers_default}" ]]; then
    makevn_load_profile "${repo_root}"
    verify_it_local_containers_default="${MAKEVN_PROFILE_VERIFY_IT_LOCAL_CONTAINERS:-}"
  fi
  if [[ -f "$(makevn_config_path "${repo_root}")" ]] && grep -q '^MAKEVN_LOCAL_CONTAINERS=' "$(makevn_config_path "${repo_root}")"; then
    local_containers_configured="yes"
  fi

  makevn_load_config "${repo_root}"
  if [[ -f "$(makevn_config_path "${repo_root}")" && -n "${verify_it_local_containers_default}" && -z "${LOCAL_CONTAINERS+x}" && "${local_containers_configured}" != "yes" && "${prompted_interactively}" != "yes" && -t 0 && -t 2 && "${MAKEVN_COMPACT_OUTPUT:-}" != "1" ]]; then
    makevn_pause_frontend_for_prompt
    makevn_print_question "Use LOCAL_CONTAINERS=TRUE by default for makevn test/verify commands?"
    printf '  [1] yes, use local containers\n' >&2
    printf '  [2] no, leave LOCAL_CONTAINERS unset unless I export it\n' >&2
    local _local_choice=""
    while true; do
      printf 'Enter number [1-2]: ' >&2
      makevn_read_choice_into _local_choice
      case "${_local_choice}" in
        1)
          makevn_update_config_local_containers "${repo_root}" "TRUE"
          MAKEVN_LOCAL_CONTAINERS="TRUE"
          prompted_interactively="yes"
          printf '%s\n' "$(makevn_dim "Saved to .makevn/config (MAKEVN_LOCAL_CONTAINERS).")" >&2
          break
          ;;
        2)
          makevn_update_config_local_containers "${repo_root}" ""
          MAKEVN_LOCAL_CONTAINERS=""
          prompted_interactively="yes"
          printf '%s\n' "$(makevn_dim "Saved to .makevn/config (MAKEVN_LOCAL_CONTAINERS).")" >&2
          break
          ;;
        *)
          printf '%s\n' "$(makevn_warn "Invalid selection. Try again.")" >&2
          ;;
      esac
    done
    makevn_resume_frontend_after_prompt
  fi
  [[ -n "${MAKEVN_RUN_CMD:-}" ]] && run_configured="yes"

  if [[ -n "${detected_app_health_url}" ]] || makevn_detect_app_http_signal "${maven_base_path}"; then
    app_http="yes"
  fi
  makevn_resolve_doctor_app_health_url "${repo_root}" "${app_http}"
  makevn_doctor_karate_profiles "${repo_root}" "${app_runnable}"

  if [[ -n "${MAKEVN_MIN_COVERAGE_THRESHOLD:-}" ]]; then
    detected_coverage_threshold="${MAKEVN_MIN_COVERAGE_THRESHOLD} (from config)"
  elif [[ -n "${detected_coverage_threshold}" ]]; then
    detected_coverage_threshold="${detected_coverage_threshold} (from workflow)"
  else
    detected_coverage_threshold="unresolved"
  fi

  if [[ -n "${MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD:-}" ]]; then
    detected_coverage_changes_threshold="${MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD} (from config)"
  elif [[ -n "${detected_coverage_changes_threshold}" ]]; then
    detected_coverage_changes_threshold="${detected_coverage_changes_threshold} (from workflow)"
  else
    detected_coverage_changes_threshold="unresolved"
  fi

  if [[ -n "${code_java_home}" ]]; then
    code_java_version_line="$(makevn_java_version_line "${code_java_home}")"
  fi

  if [[ -n "${karate_java_home}" ]]; then
    karate_java_version_line="$(makevn_java_version_line "${karate_java_home}")"
  fi

  MAKEVN_DOCTOR_REPO_ROOT="${repo_root}"
  MAKEVN_DOCTOR_JAVA_MAVEN_REPO="$(if [[ -n "${maven_base_path}" ]]; then printf yes; else printf no; fi)"
  MAKEVN_DOCTOR_MAVEN_BASE_PATH="${maven_base_path:-unresolved}"
  MAKEVN_DOCTOR_EXISTING_STATE_DIR="$(if [[ -d "$(makevn_state_dir "${repo_root}")" ]]; then printf yes; else printf no; fi)"
  MAKEVN_DOCTOR_CURRENT_STATUS="${current_status}"
  MAKEVN_DOCTOR_CODE_TOOL_VERSIONS="${code_tool_versions:-unresolved}"
  MAKEVN_DOCTOR_CODE_JAVA_VERSION="${code_java_version:-unresolved}"
  MAKEVN_DOCTOR_APP_RUNNABLE="${app_runnable:-no}"
  MAKEVN_DOCTOR_APP_HTTP="${app_http}"
  MAKEVN_DOCTOR_KARATE_TOOL_VERSIONS="${karate_tool_versions:-unresolved}"
  MAKEVN_DOCTOR_DETECTED_WORKFLOW_FILES="${detected_workflow_files:-none}"
  MAKEVN_DOCTOR_DETECTED_MAVEN_CLI_FLAGS="${detected_maven_cli_flags:-none}"
  MAKEVN_DOCTOR_DETECTED_MAVEN_PROP_FLAGS="${detected_maven_prop_flags:-none}"
  MAKEVN_DOCTOR_DETECTED_MAVEN_CACHE_SOURCE="${detected_maven_cache_source}"
  MAKEVN_DOCTOR_DETECTED_APP_HEALTH_URL="${detected_app_health_url:-not detected}"
  MAKEVN_DOCTOR_DETECTED_COVERAGE_ACTIVATION="${detected_coverage_activation:-none}"
  MAKEVN_DOCTOR_JACOCO_REPORT_LAYOUT="${detected_jacoco_report_layout:-not detected}"
  MAKEVN_DOCTOR_JACOCO_REPORT_DIR="${detected_jacoco_report_dir:-not detected}"
  MAKEVN_DOCTOR_JACOCO_XML_COUNT="${detected_jacoco_xml_count:-0}"
  MAKEVN_DOCTOR_CRAP_ANALYZER="${crap_analyzer}"
  MAKEVN_DOCTOR_DETECTED_COVERAGE_THRESHOLD="${detected_coverage_threshold}"
  MAKEVN_DOCTOR_DETECTED_COVERAGE_CHANGES_THRESHOLD="${detected_coverage_changes_threshold}"
  MAKEVN_DOCTOR_COMPILE_PROFILE="${compile_profile}"
  MAKEVN_DOCTOR_BUILD_PROFILE="${build_profile}"

  local mutation_available="no"
  local mutation_goal=""
  if [[ -n "${maven_base_path}" ]] && makevn_repo_declares_pit_plugin "${maven_base_path}"; then
    mutation_available="yes"
    mutation_goal="$(makevn_detect_pit_goal "${maven_base_path}" || true)"
  fi
  MAKEVN_DOCTOR_MUTATION_AVAILABLE="${mutation_available}"
  MAKEVN_DOCTOR_MUTATION_GOAL="${mutation_goal:-pitest:mutationCoverage}"
  MAKEVN_DOCTOR_TEST_PROFILE="${test_profile}"
  MAKEVN_DOCTOR_VERIFY_PROFILE="${verify_profile}"
  MAKEVN_DOCTOR_CODE_MAVEN="$(makevn_maven_executable "${repo_root}" "${maven_base_path}" 2>/dev/null || printf unresolved)"
  MAKEVN_DOCTOR_CODE_MAVEN_DIAGNOSTIC="$(makevn_maven_diagnostic "${repo_root}" "${maven_base_path}" "${MAKEVN_DOCTOR_CODE_MAVEN}" "${code_java_home}")"
  local karate_base_path=""
  karate_base_path="$(makevn_detect_karate_base_path "${repo_root}" || true)"
  MAKEVN_DOCTOR_KARATE_MAVEN="not detected"
  MAKEVN_DOCTOR_KARATE_MAVEN_DIAGNOSTIC="not detected"
  if [[ -n "${karate_base_path}" ]]; then
    MAKEVN_DOCTOR_KARATE_MAVEN="$(makevn_maven_executable "${repo_root}" "${karate_base_path}" karate 2>/dev/null || printf unresolved)"
    MAKEVN_DOCTOR_KARATE_MAVEN_DIAGNOSTIC="$(makevn_maven_diagnostic "${repo_root}" "${karate_base_path}" "${MAKEVN_DOCTOR_KARATE_MAVEN}" "${karate_java_home}")"
  fi
  MAKEVN_DOCTOR_CODE_JAVA_HOME="${code_java_home:-unresolved}"
  MAKEVN_DOCTOR_COMPATIBLE_CODE_JAVA_HOMES="${compatible_code_java_homes:-none}"
  MAKEVN_DOCTOR_CODE_JAVA_HOME_RECOMMENDATION="${code_java_home_recommendation}"
  MAKEVN_DOCTOR_CODE_JAVA_VERSION_LINE="${code_java_version_line}"
  MAKEVN_DOCTOR_KARATE_JAVA_HOME="${karate_java_home:-unresolved}"
  MAKEVN_DOCTOR_KARATE_JAVA_VERSION_LINE="${karate_java_version_line}"
  MAKEVN_DOCTOR_RUN_CONFIGURED="${run_configured}"
  MAKEVN_DOCTOR_PROFILE_STATUS="${profile_status}"
  MAKEVN_DOCTOR_REPO_SUPPORT_STATUS="${repo_support_status}"
  MAKEVN_DOCTOR_CHECKSTYLE_AVAILABLE="${checkstyle_available}"
  MAKEVN_DOCTOR_COMPOSE_FILE="${compose_file}"
  MAKEVN_DOCTOR_E2E_COMPOSE_FILE="${e2e_compose_file}"
  local_containers_preference="$(makevn_effective_local_containers "${repo_root}" "${verify_it_local_containers_default}")"
  MAKEVN_DOCTOR_LOCAL_CONTAINERS="${local_containers_preference:-unset}"
  MAKEVN_DOCTOR_SUGGESTED_NEXT=""
  MAKEVN_DOCTOR_SUGGESTED_OPTIONAL=""
  MAKEVN_DOCTOR_SUGGESTED_NOTE=""

  if [[ "${current_status}" == "not initialized" ]]; then
    case "${repo_support_status}" in
      supported)
        MAKEVN_DOCTOR_SUGGESTED_NEXT="makevn init"
        ;;
      unsupported)
        MAKEVN_DOCTOR_SUGGESTED_NOTE="no automatic recommendation: Maven repository signals were not detected"
        ;;
    esac
  elif [[ "${current_status}" != "initialized" ]]; then
    MAKEVN_DOCTOR_SUGGESTED_NEXT="makevn init --force"
  fi

  case "${repo_support_status}" in
    unsupported)
      MAKEVN_DOCTOR_SUGGESTED_NEXT=""
      MAKEVN_DOCTOR_SUGGESTED_NOTE="no automatic recommendation: Maven repository signals were not detected"
      MAKEVN_DOCTOR_SUGGESTED_OPTIONAL=""
      ;;
  esac
  if [[ "${app_http}" == "yes" && -z "${detected_app_health_url}" ]]; then
    MAKEVN_DOCTOR_SUGGESTED_NOTE="Application HTTP readiness is not configured. Configure MAKEVN_APP_HEALTH_URL by answering app_health_url through MCP doctor_configure or interactive makevn doctor after initialization. karate-all requires this URL."
  fi
  MAKEVN_DOCTOR_BIND_MOUNTS='{"status":"unavailable","checks":[]}'
  MAKEVN_DOCTOR_E2E_COMPOSE='{"status":"unavailable","checks":[]}'
  if command -v python3 >/dev/null 2>&1; then
    MAKEVN_DOCTOR_BIND_MOUNTS="$(python3 "${MAKEVN_LIBEXEC_DIR}/docker/bind_mounts.py" doctor "${repo_root}" "${compose_file}" "$(makevn_boot_compose_override_file_path "${repo_root}" || true)" || printf '{"status":"unavailable","checks":[]}')"
    MAKEVN_DOCTOR_E2E_COMPOSE="$(python3 "${MAKEVN_LIBEXEC_DIR}/docker/bind_mounts.py" doctor "${repo_root}" "${e2e_compose_file}" "$(makevn_karate_compose_override_file_path "${repo_root}" || true)" "${PROFILE:-}" || printf '{"status":"unavailable","checks":[]}')"
  fi
  MAKEVN_DOCTOR_TEST_PROCESSES='{"status":"unavailable","processes":[]}'
  if command -v python3 >/dev/null 2>&1; then
    MAKEVN_DOCTOR_TEST_PROCESSES="$(python3 "${MAKEVN_LIBEXEC_DIR}/common/test_processes.py" doctor "${repo_root}")"
  fi
  makevn_doctor_refresh_setup_answers "${repo_root}"
  makevn_mvnd_status "${repo_root}" "${maven_base_path}"
  makevn_doctor_interactive_setup_status
  makevn_doctor_interaction_status
  makevn_doctor_collect_setup "${repo_root}"
  makevn_doctor_record_build "${repo_root}"
}

# Prompt persistence must be reflected in this invocation's final setup verdict.
makevn_doctor_refresh_setup_answers() {
  local repo_root="$1"
  makevn_load_config "${repo_root}"
  local_containers_configured=no
  if [[ -f "$(makevn_config_path "${repo_root}")" ]] && grep -q '^MAKEVN_LOCAL_CONTAINERS=' "$(makevn_config_path "${repo_root}")"; then
    local_containers_configured=yes
  fi
}

# Classify pending decisions independently of the client interaction method.
makevn_doctor_interactive_setup_status() {
  MAKEVN_DOCTOR_INTERACTIVE_REQUIRED=false
  MAKEVN_DOCTOR_MVND_PENDING=false
  MAKEVN_DOCTOR_HEALTH_PENDING=false
  MAKEVN_DOCTOR_LOCAL_PENDING=false
  MAKEVN_DOCTOR_PROFILES_PENDING=false
  [[ -z "${MAKEVN_DOCTOR_JAVA_CANDIDATES:-}" ]] || MAKEVN_DOCTOR_INTERACTIVE_REQUIRED=true
  [[ "${MAKEVN_DOCTOR_REPO_SUPPORT_STATUS:-supported}" != unsupported ]] || return 0
  if [[ "${MAKEVN_MVND_STATUS:-}" == confirmation && "${MAKEVN_MCP_INSPECTION:-}" == 1 ]]; then
    MAKEVN_DOCTOR_MVND_PENDING=true
    MAKEVN_DOCTOR_INTERACTIVE_REQUIRED=true
  fi
  if [[ "${MAKEVN_DOCTOR_KARATE_APP_PROFILES:-}" == 'unresolved (explicit selection required)' &&
        -z "${SPRING_PROFILES_ACTIVE+x}" &&
        ( -z "${MAKEVN_KARATE_APP_PROFILES:-}" || "${MAKEVN_KARATE_APP_PROFILES}" == @auto ) ]] ||
     [[ "${MAKEVN_MCP_INSPECTION:-}" == 1 && "${MAKEVN_DOCTOR_KARATE_PROFILES_OFFERED:-false}" == true &&
        -z "${MAKEVN_KARATE_APP_PROFILES:-}" ]]; then
    MAKEVN_DOCTOR_INTERACTIVE_REQUIRED=true
    MAKEVN_DOCTOR_PROFILES_PENDING=true
  fi
  case "${MAKEVN_DOCTOR_COMPOSE_FILE} ${MAKEVN_DOCTOR_E2E_COMPOSE_FILE}" in
    *ambiguous*) MAKEVN_DOCTOR_INTERACTIVE_REQUIRED=true ;;
  esac
  if [[ "${MAKEVN_DOCTOR_APP_HTTP}" == yes && -z "${MAKEVN_APP_HEALTH_URL:-}" ]]; then
    MAKEVN_DOCTOR_HEALTH_PENDING=true
    MAKEVN_DOCTOR_INTERACTIVE_REQUIRED=true
  fi
  # An app that karate-all can manage (runnable plus Karate tooling) always
  # needs an explicit HTTP readiness decision, even when no HTTP server or
  # probe path is detected declaratively: the prompt then confirms a
  # suggested URL instead of skipping configuration silently. This mirrors
  # how karate app profiles stay unresolved without an explicit choice.
  if [[ "${MAKEVN_MCP_INSPECTION:-}" == 1 && "${MAKEVN_DOCTOR_APP_HTTP}" != yes &&
        "${MAKEVN_DOCTOR_APP_RUNNABLE}" == yes &&
        "${MAKEVN_DOCTOR_KARATE_TOOL_VERSIONS:-}" != unresolved &&
        -z "${MAKEVN_APP_HEALTH_URL:-}" ]]; then
    MAKEVN_DOCTOR_HEALTH_PENDING=true
    MAKEVN_DOCTOR_INTERACTIVE_REQUIRED=true
  fi
  if [[ -n "${verify_it_local_containers_default:-}" && "${local_containers_configured:-no}" != yes && -z "${LOCAL_CONTAINERS+x}" ]]; then
    MAKEVN_DOCTOR_LOCAL_PENDING=true
    MAKEVN_DOCTOR_INTERACTIVE_REQUIRED=true
  fi
}

# Expose the same unresolved decisions to chat clients without requiring a TTY.
makevn_doctor_collect_setup() {
  local repo_root="$1" boot="" e2e="" health=""
  MAKEVN_DOCTOR_SETUP_DETAILS='"questions": [], "setupToken": null, "available": false'
  command -v python3 >/dev/null 2>&1 || return 0
  if [[ "${MAKEVN_DOCTOR_REPO_SUPPORT_STATUS}" == supported ]]; then
    [[ "${MAKEVN_DOCTOR_COMPOSE_FILE}" != ambiguous* ]] || boot="$(makevn_find_compose_files "${repo_root}")"
    [[ "${MAKEVN_DOCTOR_E2E_COMPOSE_FILE}" != ambiguous* ]] || e2e="$(makevn_find_e2e_compose_files "${repo_root}")"
    if [[ "${MAKEVN_DOCTOR_HEALTH_PENDING}" == true ]]; then
      health="${detected_app_health_url:-}"
      [[ -n "${health}" ]] || health="$(makevn_doctor_suggest_app_health_url "${maven_base_path}")"
    fi
  fi
  local details mvnd_pin="${MAKEVN_MVND_PIN:-}"
  if [[ "${mvnd_pin}" == "Maven Wrapper (mvnw)" ]]; then
    mvnd_pin="${mvnd_pin}: ${MAKEVN_DOCTOR_CODE_MAVEN_DIAGNOSTIC}"
  fi
  details="$(python3 "${MAKEVN_LIBEXEC_DIR}/common/doctor_setup.py" questions "${repo_root}" "${boot}" "${e2e}" "${health}" "${MAKEVN_DOCTOR_KARATE_APP_PROFILES_CANDIDATES}" "${MAKEVN_DOCTOR_LOCAL_PENDING}" "${MAKEVN_DOCTOR_HEALTH_PENDING}" "${MAKEVN_DOCTOR_PROFILES_PENDING}" "${MAKEVN_DOCTOR_JAVA_CANDIDATES:-}" "${MAKEVN_DOCTOR_JAVA_RECOMMENDED:-}" "${MAKEVN_DOCTOR_JAVA_DETAILS:-}" "${MAKEVN_DOCTOR_MVND_PENDING:-false}" "${mvnd_pin}" "${MAKEVN_DETECTED_KARATE_APP_PROFILES_STATUS:-ambiguous}" "${MAKEVN_DETECTED_KARATE_APP_PROFILES:-}")"
  details="${details#\{}"
  MAKEVN_DOCTOR_SETUP_DETAILS="${details%\}}"
}

# Analysis success does not imply that interactive configuration is complete.
makevn_doctor_interaction_status() {
  MAKEVN_DOCTOR_SETUP_STATUS=ready
  MAKEVN_DOCTOR_INTERACTION_BLOCKERS=''
  [[ "${MAKEVN_DOCTOR_INTERACTIVE_REQUIRED:-false}" == true ]] || return 0
  MAKEVN_DOCTOR_SETUP_STATUS=pending
  [[ -t 0 ]] || MAKEVN_DOCTOR_INTERACTION_BLOCKERS+='stdin_not_tty '
  [[ -t 2 ]] || MAKEVN_DOCTOR_INTERACTION_BLOCKERS+='stderr_not_tty '
  [[ "${MAKEVN_COMPACT_OUTPUT:-}" != 1 ]] || MAKEVN_DOCTOR_INTERACTION_BLOCKERS+='compact_mode '
  [[ -n "${MAKEVN_DOCTOR_INTERACTION_BLOCKERS}" ]] || MAKEVN_DOCTOR_INTERACTION_BLOCKERS='answers_unresolved'
}

makevn_print_doctor_json() {
  printf '{\n'
  # The setup helper reserves status 3 for stale or concurrently changed setup.
  if [[ "${1:-}" == 3 ]]; then
    printf '  "errorCode": "STALE_SETUP_TOKEN",\n'
  fi
  local mvnd_warning="" mvnd_available=true mvnd_executor=maven
  [[ "${MAKEVN_MVND_STATUS:-missing}" != missing ]] || mvnd_available=false
  [[ "${MAKEVN_MVND_STATUS:-}" != mvnd ]] || mvnd_executor=mvnd
  if [[ "${MAKEVN_MVND_STATUS:-}" == missing && "${MAKEVN_DOCTOR_REPO_SUPPORT_STATUS}" == supported ]]; then
    mvnd_warning="mvnd is unavailable on PATH. ${MAKEVN_MVND_INSTALL_HINT}"
  fi
  printf '  "mvnd": {"preference": "%s", "status": "%s", "available": %s, "executor": "%s", "warning": "%s"},\n' \
    "$(makevn_json_escape "${MAKEVN_MVND_PREFERENCE:-automatic}")" "${MAKEVN_MVND_STATUS:-missing}" "${mvnd_available}" "${mvnd_executor}" "$(makevn_json_escape "${mvnd_warning}")"
  printf '  "version": 1,\n'
  printf '  "docker_bind_mounts": %s,\n' "${MAKEVN_DOCTOR_BIND_MOUNTS}"
  printf '  "docker_e2e_compose": %s,\n' "${MAKEVN_DOCTOR_E2E_COMPOSE:-null}"
  printf '  "compose_project_scope": "%s",\n' "$(makevn_json_escape "${MAKEVN_COMPOSE_PROJECT_SCOPE:-compose}")"
  printf '  "command": "doctor",\n'
  printf '  "test_processes": %s,\n' "${MAKEVN_DOCTOR_TEST_PROCESSES}"
  printf '  "analysis_status": "completed",\n'
  printf '  "interactive_setup": {"required": %s, "status": "%s", "blockers": "%s", "command": "makevn doctor", "requires_tty": false, %s},\n' "${MAKEVN_DOCTOR_INTERACTIVE_REQUIRED:-false}" "${MAKEVN_DOCTOR_SETUP_STATUS:-ready}" "$(makevn_json_escape "${MAKEVN_DOCTOR_INTERACTION_BLOCKERS:-}")" "${MAKEVN_DOCTOR_SETUP_DETAILS:-\"questions\": [], \"setupToken\": null}"
  printf '  "doctor_build": {\n'
  printf '    "current_version": "%s",\n' "$(makevn_json_escape "${MAKEVN_VERSION}")"
  printf '    "previous_version": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_PREVIOUS_VERSION}")"
  printf '    "status": "%s"\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_BUILD_STATUS}")"
  printf '  },\n'
  printf '  "repository_analysis": {\n'
  printf '    "repo_root": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_REPO_ROOT}")"
  printf '    "java_maven_repo": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_JAVA_MAVEN_REPO}")"
  printf '    "maven_base_path": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_MAVEN_BASE_PATH}")"
  printf '    "existing_makevn": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_EXISTING_STATE_DIR}")"
  printf '    "current_makevn_status": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CURRENT_STATUS}")"
  printf '    "code_tool_versions": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CODE_TOOL_VERSIONS}")"
  printf '    "code_java_error": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_JAVA_ERROR:-}")"
  printf '    "code_java_version": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CODE_JAVA_VERSION}")"
  printf '    "application_runnable": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_APP_RUNNABLE}")"
  printf '    "karate_tool_versions": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_KARATE_TOOL_VERSIONS}")"
  printf '    "detected_workflow_files": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_DETECTED_WORKFLOW_FILES}")"
  printf '    "detected_maven_cli_flags": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_DETECTED_MAVEN_CLI_FLAGS}")"
  printf '    "detected_maven_prop_flags": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_DETECTED_MAVEN_PROP_FLAGS}")"
  printf '    "detected_maven_cache": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_DETECTED_MAVEN_CACHE_SOURCE}")"
  printf '    "karate_app_profiles": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_KARATE_APP_PROFILES}")"
  printf '    "karate_app_profiles_source": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_KARATE_APP_PROFILES_SOURCE}")"
  printf '    "karate_app_profiles_candidates": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_KARATE_APP_PROFILES_CANDIDATES}")"
  printf '    "detected_app_health_url": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_DETECTED_APP_HEALTH_URL}")"
  printf '    "detected_coverage_activation": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_DETECTED_COVERAGE_ACTIVATION}")"
  printf '    "jacoco_report_layout": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_JACOCO_REPORT_LAYOUT}")"
  printf '    "jacoco_report_dir": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_JACOCO_REPORT_DIR}")"
  printf '    "jacoco_xml_reports": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_JACOCO_XML_COUNT}")"
  printf '    "crap4java_analyzer": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CRAP_ANALYZER}")"
  printf '    "detected_coverage_threshold": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_DETECTED_COVERAGE_THRESHOLD}")"
  printf '    "detected_coverage_changes_threshold": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_DETECTED_COVERAGE_CHANGES_THRESHOLD}")"
  printf '    "compile_profile": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_COMPILE_PROFILE}")"
  printf '    "build_profile": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_BUILD_PROFILE}")"
  printf '    "test_profile": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_TEST_PROFILE}")"
  printf '    "verify_profile": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_VERIFY_PROFILE}")"
  printf '    "resolved_code_maven": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CODE_MAVEN}")"
  printf '    "code_maven_diagnostic": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CODE_MAVEN_DIAGNOSTIC}")"
  printf '    "resolved_karate_maven": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_KARATE_MAVEN}")"
  printf '    "karate_maven_diagnostic": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_KARATE_MAVEN_DIAGNOSTIC}")"
  printf '    "resolved_code_java_home": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CODE_JAVA_HOME}")"
  printf '    "compatible_code_java_homes": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_COMPATIBLE_CODE_JAVA_HOMES}")"
  printf '    "code_java_home_recommendation": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CODE_JAVA_HOME_RECOMMENDATION}")"
  printf '    "resolved_code_java_version": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CODE_JAVA_VERSION_LINE}")"
  printf '    "resolved_karate_java_home": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_KARATE_JAVA_HOME}")"
  printf '    "resolved_karate_java_version": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_KARATE_JAVA_VERSION_LINE}")"
  printf '    "run_command_configured": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_RUN_CONFIGURED}")"
  printf '    "local_containers_default": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_LOCAL_CONTAINERS}")"
  printf '    "persisted_profile": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_PROFILE_STATUS}")"
  printf '    "repository_support_status": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_REPO_SUPPORT_STATUS}")"
  printf '    "checkstyle_available": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_CHECKSTYLE_AVAILABLE:-no}")"
  printf '    "mutation_available": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_MUTATION_AVAILABLE}")"
  printf '    "mutation_goal": "%s"\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_MUTATION_GOAL}")"
  printf '  },\n'
  printf '  "suggested_next_step": {\n'
  printf '    "next": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_SUGGESTED_NEXT}")"
  printf '    "optional": "%s",\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_SUGGESTED_OPTIONAL}")"
  printf '    "note": "%s"\n' "$(makevn_json_escape "${MAKEVN_DOCTOR_SUGGESTED_NOTE}")"
  printf '  }\n'
  printf '}\n'
}
