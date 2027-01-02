#!/usr/bin/env bash
set -euo pipefail

makevn_require_regular_log_path() {
  if [[ -L "$1" || ( -e "$1" && ! -f "$1" ) ]]; then
    printf 'Log path is not a regular file: %s\n' "$1" >&2
    return 1
  fi
}

makevn_rotate_logfile() (
  local logfile="$1" fresh
  mkdir -p "$(dirname "${logfile}")" || return 1
  makevn_require_regular_log_path "${logfile}" || return 1
  makevn_require_regular_log_path "${logfile}.previous" || return 1
  fresh="$(mktemp "${logfile}.new.XXXXXX")" || return 1
  trap 'rm -f "${fresh}"' EXIT
  if [[ -e "${logfile}" ]]; then
    mv -f "${logfile}" "${logfile}.previous" || return 1
  fi
  mv -f "${fresh}" "${logfile}" || return 1
)

makevn_prepare_logfile() {
  local diagnostic
  if diagnostic="$(makevn_rotate_logfile "$1" 2>&1)"; then return 0; fi
  diagnostic="Cannot prepare log $1: ${diagnostic}. Command was not started; check log-directory permissions and file type."
  printf '%s\n' "${diagnostic}" >&2
  if [[ -n "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]]; then
    printf '%s\n' "${diagnostic}" > "${MAKEVN_BACKEND_DETAIL_OUT}"
  fi
  return 1
}

# Suggest recovery only for an actual daemon connection failure, never merely
# because a runtime happens to be installed. Keep recovery within MakeVN.
makevn_report_docker_runtime_failure() {
  local command_key="$1" logfile="$2" diagnostic hint
  case "${command_key}" in
    docker-*|karate-docker-*) ;;
    *) return 0 ;;
  esac
  diagnostic="$(tail -n 40 "${logfile}" 2>/dev/null || true)"
  if ! printf '%s\n' "${diagnostic}" | grep -Eiq 'cannot connect to the docker daemon|failed to connect to the docker API|error during connect|is the docker daemon running'; then
    return 0
  fi
  hint="Hint: Docker engine is unavailable. Run 'makevn doctor' and inspect MakeVN logs. If the engine remains unavailable, report the environment blocker and stop dependent Docker operations; do not start runtimes or use Docker directly."
  printf '%s\n' "${hint}" >> "${logfile}" || true
  if [[ -n "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]]; then
    printf '%s\n' "${hint}" >> "${MAKEVN_BACKEND_DETAIL_OUT}" || true
  fi
  if ! makevn_frontend_owns_loader; then
    printf '%s\n' "${hint}" >&2
  fi
  return 0
}

makevn_report_docker_api_failure() {
  local logfile="$1" diagnostic=""
  diagnostic="$(python3 "${MAKEVN_LIBEXEC_DIR}/docker/diagnostics.py" "${logfile}" 2>/dev/null)" || return 0
  [[ -n "${diagnostic}" ]] || return 0
  printf '%s\n' "${diagnostic}" >> "${logfile}" || true
  if [[ -n "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]]; then
    printf '%s\n' "${diagnostic}" >> "${MAKEVN_BACKEND_DETAIL_OUT}" || true
  fi
  if ! makevn_frontend_owns_loader && ! makevn_compact_output_enabled; then
    printf '%s\n' "${diagnostic}" >&2
  fi
  return 0
}

makevn_metadata_escape_value() {
  local value="$1"
  value="${value//$'\n'/ }"
  value="${value//$'\r'/ }"
  printf '%s\n' "${value}"
}

makevn_write_backend_metadata() {
  local metadata_path="$1"
  local command_key="$2"
  local repo_root="$3"
  local cwd="$4"
  local log_path="$5"
  local relative_log_path="$6"
  local command_display="$7"
  local context="$8"
  local title="$9"
  local metadata_dir=""
  local tmp_metadata_path=""

  if [[ -n "${MAKEVN_MCP_PHASE_OUT:-}" ]]; then
    printf '%s\n' "${title}" > "${MAKEVN_MCP_PHASE_OUT}" || true
  fi
  [[ -n "${metadata_path}" ]] || return 0

  metadata_dir="$(dirname "${metadata_path}")"
  mkdir -p "${metadata_dir}"
  tmp_metadata_path="$(mktemp "${metadata_path}.tmp.XXXXXX")"

  {
    printf 'command=%s\n' "$(makevn_metadata_escape_value "${command_key}")"
    printf 'repo=%s\n' "$(makevn_metadata_escape_value "${repo_root}")"
    printf 'cwd=%s\n' "$(makevn_metadata_escape_value "${cwd}")"
    printf 'log_path=%s\n' "$(makevn_metadata_escape_value "${log_path}")"
    printf 'relative_log_path=%s\n' "$(makevn_metadata_escape_value "${relative_log_path}")"
    printf 'command_display=%s\n' "$(makevn_metadata_escape_value "${command_display}")"
    printf 'title=%s\n' "$(makevn_metadata_escape_value "${title}")"
    if [[ -n "${context}" ]]; then
      printf 'context=%s\n' "$(makevn_metadata_escape_value "${context}")"
    fi
  } > "${tmp_metadata_path}"

  mv "${tmp_metadata_path}" "${metadata_path}"
}

makevn_write_quick_backend_log() {
  local repo_root="$1"
  local log_name="$2"
  local command_key="$3"
  local title="$4"
  local command_display="$5"
  local body="$6"
  local logs_dir=""
  local logfile=""
  local relative_log_path=""
  local metadata_out="${MAKEVN_BACKEND_METADATA_OUT:-}"

  logs_dir="$(makevn_logs_dir "${repo_root}")"
  logfile="${logs_dir}/${log_name}.log"
  makevn_prepare_logfile "${logfile}" || return $?
  relative_log_path=".makevn/logs/${log_name}.log"

  {
    printf "started: %s\n" "$(date "+%Y-%m-%d %H:%M:%S")"
    printf "title: %s\n" "${title}"
    printf "command: %s\n" "${command_display}"
    printf "%s\n" "${body}"
    printf "finished: %s | exit_code: 0 | duration_seconds: 0\n" "$(date "+%Y-%m-%d %H:%M:%S")"
  } > "${logfile}"

  makevn_write_backend_metadata \
    "${metadata_out}" \
    "${command_key}" \
    "${repo_root}" \
    "${repo_root}" \
    "${logfile}" \
    "${relative_log_path}" \
    "${command_display}" \
    "" \
    "${title}"
}

makevn_frontend_owns_loader() {
  [[ "${MAKEVN_FRONTEND:-}" == "rust" && "${MAKEVN_FRONTEND_OWNS_LOADER:-}" == "1" ]]
}

makevn_compact_output_enabled() {
  [[ "${MAKEVN_COMPACT_OUTPUT:-}" == "1" ]]
}

makevn_print_failure_excerpt() {
  local logfile="$1"
  local matched_lines=""
  local fallback_lines=""

  [[ -f "${logfile}" ]] || return 0

  matched_lines="$(
    grep -E 'BUILD FAILURE|COMPILATION ERROR|There are test failures|Failed tests:|Tests run:|Failures:|Errors:|Caused by:|^\[ERROR\]' "${logfile}" 2>/dev/null | tail -n 20 || true
  )"
  if [[ -n "${matched_lines}" ]]; then
    printf '%s\n' "$(makevn_warn ":: failure excerpt")"
    printf '%s\n' "${matched_lines}"
    return 0
  fi

  fallback_lines="$(tail -n 40 "${logfile}" 2>/dev/null || true)"
  if [[ -n "${fallback_lines}" ]]; then
    printf '%s\n' "$(makevn_warn ":: last log lines")"
    printf '%s\n' "${fallback_lines}"
  fi
}

makevn_quote_command() {
  local out=""
  local arg
  for arg in "$@"; do
    if [[ -n "${out}" ]]; then
      out+=" "
    fi
    out+="$(printf '%q' "${arg}")"
  done
  printf '%s\n' "${out}"
}

makevn_trace_command() {
  [[ "${MAKEVN_TRACE_OUTPUT:-1}" == "1" ]] || return 0
  local label="$1"
  shift
  printf '%s %s %s\n' "$(makevn_dim '→')" "$(makevn_dim "${label}")" "$(makevn_dim "$(makevn_quote_command "$@")")"
}

makevn_format_duration() {
  local total_seconds="$1"
  local minutes=0
  local seconds=0

  if (( total_seconds < 60 )); then
    printf '%ss\n' "${total_seconds}"
    return 0
  fi

  minutes=$((total_seconds / 60))
  seconds=$((total_seconds % 60))
  printf '%sm %02ss\n' "${minutes}" "${seconds}"
}

makevn_kill_child_processes() {
  local pid="$1"
  local signal="$2"
  local child_pid

  while IFS= read -r child_pid; do
    [[ -n "${child_pid}" ]] || continue
    makevn_kill_child_processes "${child_pid}" "${signal}"
    kill "-${signal}" "${child_pid}" 2>/dev/null || kill "${child_pid}" 2>/dev/null || true
  done < <(pgrep -P "${pid}" 2>/dev/null || true)
}

makevn_interrupt_process_tree() {
  local pid="$1"

  makevn_kill_child_processes "${pid}" INT
  sleep 0.2
  if pgrep -P "${pid}" >/dev/null 2>&1; then
    makevn_kill_child_processes "${pid}" TERM
  fi
}

makevn_command_working_directory() {
  local repo_root="$1"
  local maven_base_path="$2"
  local executable=""

  shift 2
  if [[ "${1:-}" == env ]]; then
    shift
    while [[ "${1:-}" == *=* ]]; do
      shift
    done
  fi
  executable="${1:-}"

  if [[ "${maven_base_path}" != "${repo_root}" && "${executable}" == "${maven_base_path}/mvnw" ]]; then
    printf '%s\n' "${maven_base_path}"
  else
    printf '%s\n' "${repo_root}"
  fi
}

makevn_test_report_started() {
  [[ -n "${MAKEVN_MCP_TEST_FAILURES_OUT:-}" && -n "${MAKEVN_MCP_MAVEN_LOG:-}" ]] || return 0
  case "$1" in
    test|verify|verify-ut|verify-it|verify-ut-coverage|verify-it-coverage|verify-changes|pr-verify|karate-test)
      python3 -c 'import time; print(time.time_ns())'
      ;;
  esac
}

makevn_collect_test_failures() {
  [[ -n "$2" ]] || return 0
  python3 -B "${MAKEVN_LIBEXEC_DIR}/common/test_failure_report.py" \
    "$1" "$2" "${MAKEVN_MCP_MAVEN_LOG}" "$3" "${MAKEVN_MCP_TEST_FAILURES_OUT}" 2>/dev/null || true
}

makevn_log_isolated_port_overrides() {
  local logfile="$1" assignment name arg
  shift
  for assignment in ${MAKEVN_ISOLATED_PORTS_LOADED}; do
    name="${assignment%%=*}"
    for arg in "$@"; do
      if [[ "${arg}" == "-D${name}="* ]]; then
        printf 'port_override: %s\n' "${name}" >> "${logfile}"
        break
      fi
    done
  done
}

makevn_log_isolated_test_context() {
  local logfile="$1" key="$2" arg local_value="${LOCAL_CONTAINERS:-}"
  shift 2
  case "${key}" in test|verify-it) ;; *) return 0 ;; esac
  [[ -n "${MAKEVN_ISOLATED_PORTS_LOADED:-}" ]] || return 0
  for arg in "$@"; do
    case "${arg}" in LOCAL_CONTAINERS=*) local_value="${arg#*=}" ;; esac
  done
  case "${local_value}" in
    true|TRUE) printf 'local_containers: true\n' >> "${logfile}" ;;
    false|FALSE) printf 'local_containers: false\n' >> "${logfile}" ;;
  esac
  makevn_log_isolated_port_overrides "${logfile}" "$@"
}

makevn_run_logged_in_context() {
  local repo_root="$1"
  local context="$2"
  local watch_test_jvms=false
  local maven_base_path="$3"
  local log_name="$4"
  local command_key="$5"
  local title="$6"
  local java_home=""
  local logs_dir=""
  local logfile=""
  local cmd_pid=""
  local exit_code=0
  local start_epoch=0
  local end_epoch=0
  local duration_seconds=0
  local duration_display=""
  local command_exit_code=0
  local command_display=""
  local relative_log_path=""
  local metadata_out="${MAKEVN_BACKEND_METADATA_OUT:-}"
  local interrupted_by_shell=false
  local command_cwd=""
  local test_report_started=""

  makevn_test_process_preflight "${repo_root}" "${command_key}" || return $?
  shift 6
  local -a maven_args=("$@")
  makevn_apply_maven_run_options || return $?
  set -- "${maven_args[@]}"
  makevn_kafka_preflight "${repo_root}" "${command_key}" "$@" || return $?
  if [[ "${watch_test_jvms}" == true ]]; then
    set -- python3 "${MAKEVN_LIBEXEC_DIR}/common/test_processes.py" watch "${repo_root}" -- "$@"
  fi

  command_cwd="$(makevn_command_working_directory "${repo_root}" "${maven_base_path}" "$@")"

  java_home="$(makevn_effective_java_home "${repo_root}" "${context}" "${maven_base_path}" || true)"
  if [[ -z "${java_home}" ]]; then
    makevn_die "Could not resolve ${context} JDK. Run 'makevn doctor' or configure .makevn/config first."
  fi

  local -a test_context_args=("$@")
  MAKEVN_MCP_RELEASE_PREFLIGHT_OUT= makevn_check_maven_command "${maven_base_path}" "${command_cwd}" "${java_home}" "$@" || return $?
  set -- python3 "${MAKEVN_LIBEXEC_DIR}/common/maven_secrets.py" "$@"
  if makevn_testcontainers_command "${maven_base_path}" "${command_key}"; then
    set -- python3 "${MAKEVN_LIBEXEC_DIR}/docker/testcontainers.py" "$@"
  fi

  case "${command_key}:${MAKEVN_TEST_IMPACT_CAPTURE:-false}" in
    test:false|verify:false|verify-ut:false|verify-ut-coverage:false|verify-it:false|verify-it-coverage:false|verify-changes:false)
      set -- python3 "${MAKEVN_LIBEXEC_DIR}/common/observe_test_impact.py" "${repo_root}" "${maven_base_path}" "${java_home}/bin/java" "$@"
      ;;
  esac

  logs_dir="$(makevn_logs_dir "${repo_root}")"
  logfile="${logs_dir}/${log_name}.log"
  makevn_prepare_logfile "${logfile}" || return $?
  relative_log_path=".makevn/logs/${log_name}.log"

  start_epoch="$(date +%s)"
  command_display="$(makevn_quote_command "$@")"
  makevn_write_backend_metadata \
    "${metadata_out}" \
    "${command_key}" \
    "${repo_root}" \
    "${command_cwd}" \
    "${logfile}" \
    "${relative_log_path}" \
    "${command_display}" \
    "${context}" \
    "${title}"

  if [[ -n "${MAKEVN_ISOLATED_PORTS_LOADED:-}" ]]; then
    printf 'isolated_ports: %s\n' "${MAKEVN_ISOLATED_PORTS_LOADED}" >> "${logfile}"
    makevn_log_isolated_test_context "${logfile}" "${command_key}" "${test_context_args[@]}"
  fi

  if ! [[ -t 1 ]]; then
    makevn_print_command_header "${title}" "" "${relative_log_path}"
    makevn_trace_command exec env JAVA_HOME="${java_home}" "$@"
    test_report_started="$(makevn_test_report_started "${command_key}")" || test_report_started=""
    set +e
    if makevn_compact_output_enabled; then
      (
        cd "${command_cwd}"
        env JAVA_HOME="${java_home}" PATH="${java_home}/bin:${PATH}" "$@"
      ) 2>&1 | tee -a "${logfile}" ${MAKEVN_MCP_MAVEN_LOG:+"${MAKEVN_MCP_MAVEN_LOG}"} > /dev/null
      exit_code=${PIPESTATUS[0]}
    else
      (
        cd "${command_cwd}"
        env JAVA_HOME="${java_home}" PATH="${java_home}/bin:${PATH}" "$@"
      ) 2>&1 | tee -a "${logfile}" ${MAKEVN_MCP_MAVEN_LOG:+"${MAKEVN_MCP_MAVEN_LOG}"}
      exit_code=${PIPESTATUS[0]}
    fi
    set -e
    end_epoch="$(date +%s)"
    duration_seconds=$((end_epoch - start_epoch))
    duration_display="$(makevn_format_duration "${duration_seconds}")"
    if [[ ${exit_code} -eq 0 ]]; then
      printf '%s %s\n' "$(makevn_accent '[ok]')" "$(makevn_accent "${duration_display}")"
    else
      makevn_collect_test_failures "${maven_base_path}" "${test_report_started}" "${command_key}"
      makevn_report_docker_api_failure "${logfile}"
      if makevn_compact_output_enabled; then
        makevn_print_failure_excerpt "${logfile}"
      fi
      printf '%s %s\n' "$(makevn_warn 'fail')" "$(makevn_warn "exit ${exit_code} after ${duration_display}; check the log for details")"
    fi
    return ${exit_code}
  fi

  bash -c '
    command_cwd="$1"
    java_home="$2"
    title="$3"
    start_epoch="$4"
    logfile="$5"
    command_display="$6"
    shift 6

    cd "${command_cwd}" || exit 1
    {
      printf "started: %s\n" "$(date "+%Y-%m-%d %H:%M:%S")"
      printf "pid: %s\n" "$$"
      printf "title: %s\n" "${title}"
      printf "java_home: %s\n" "${java_home}"
      printf "command: %s\n" "${command_display}"
      printf "duration_started_epoch: %s\n" "${start_epoch}"
      set +e
      env JAVA_HOME="${java_home}" PATH="${java_home}/bin:${PATH}" "$@"
      command_exit_code=$?
      set -e
      printf "finished: %s | exit_code: %s | duration_seconds: %s\n" \
        "$(date "+%Y-%m-%d %H:%M:%S")" \
        "${command_exit_code}" \
        "$(( $(date +%s) - start_epoch ))"
      exit "${command_exit_code}"
    } >> "${logfile}" 2>&1
  ' bash "${command_cwd}" "${java_home}" "${title}" "${start_epoch}" "${logfile}" "${command_display}" "$@" &
  cmd_pid=$!

  if makevn_frontend_owns_loader; then
    local interrupted_by_frontend=false

    cleanup_frontend_loader_interrupt() {
      interrupted_by_frontend=true
      makevn_interrupt_process_tree "${cmd_pid}"

      set +e
      wait "${cmd_pid}" 2>/dev/null
      exit_code=$?
      set -e
    }

    trap 'cleanup_frontend_loader_interrupt' INT TERM
    set +e
    wait "${cmd_pid}"
    exit_code=$?
    set -e
    trap - INT TERM

    if [[ "${interrupted_by_frontend}" == true || ${exit_code} -eq 130 ]]; then
      return 130
    fi

    [[ ${exit_code} -eq 0 ]] || makevn_report_docker_api_failure "${logfile}"
    return ${exit_code}
  fi

  makevn_print_command_header "${title}" "${cmd_pid}" "${relative_log_path}"
  makevn_trace_command exec env JAVA_HOME="${java_home}" "$@"

  cleanup_shell_wait_interrupt() {
    interrupted_by_shell=true
    makevn_interrupt_process_tree "${cmd_pid}"
  }

  trap 'cleanup_shell_wait_interrupt' INT TERM
  set +e
  wait "${cmd_pid}"
  exit_code=$?
  set -e
  trap - INT TERM
  end_epoch="$(date +%s)"
  duration_seconds=$((end_epoch - start_epoch))
  duration_display="$(makevn_format_duration "${duration_seconds}")"

  if [[ "${interrupted_by_shell}" == true || ${exit_code} -eq 130 ]]; then
    printf '\r\033[2K%s %s\n' "$(makevn_warn 'x')" "$(makevn_warn "interrupted after ${duration_display}")"
    return 130
  fi

  if [[ ${exit_code} -eq 0 ]]; then
    printf '%s %s\n' "$(makevn_accent '[ok]')" "$(makevn_accent "${duration_display}")"
    return 0
  fi

  makevn_report_docker_api_failure "${logfile}"
  printf '\r\033[2K%s %s\n' "$(makevn_warn 'fail')" "$(makevn_warn "exit ${exit_code} after ${duration_display}; check the log for details")"
  return ${exit_code}
}

makevn_run_logged() {
  local repo_root="$1"
  local log_name="$2"
  local command_key="$3"
  local title="$4"
  local logs_dir=""
  local logfile=""
  local cmd_pid=""
  local exit_code=0
  local start_epoch=0
  local end_epoch=0
  local duration_seconds=0
  local duration_display=""
  local command_display=""
  local relative_log_path=""
  local metadata_out="${MAKEVN_BACKEND_METADATA_OUT:-}"
  local interrupted_by_shell=false

  shift 4

  logs_dir="$(makevn_logs_dir "${repo_root}")"
  logfile="${logs_dir}/${log_name}.log"
  makevn_prepare_logfile "${logfile}" || return $?
  relative_log_path=".makevn/logs/${log_name}.log"

  start_epoch="${MAKEVN_LOG_STARTED_EPOCH:-$(date +%s)}"
  command_display="$(makevn_quote_command "$@")"
  makevn_write_backend_metadata \
    "${metadata_out}" \
    "${command_key}" \
    "${repo_root}" \
    "${repo_root}" \
    "${logfile}" \
    "${relative_log_path}" \
    "${command_display}" \
    "" \
    "${title}"

  if ! [[ -t 1 ]]; then
    makevn_print_command_header "${title}" "" "${relative_log_path}"
    makevn_trace_command exec "$@"
    set +e
    if makevn_compact_output_enabled; then
      (
        cd "${repo_root}"
        "$@"
      ) > "${logfile}" 2>&1
      exit_code=$?
    else
      (
        cd "${repo_root}"
        "$@"
      ) 2>&1 | tee "${logfile}"
      exit_code=${PIPESTATUS[0]}
    fi
    set -e
    end_epoch="$(date +%s)"
    duration_seconds=$((end_epoch - start_epoch))
    if [[ "${command_key}" == docker-ps-required ]]; then
      printf 'finished: %s | exit_code: %s | duration_seconds: %s\n' \
        "$(date '+%Y-%m-%d %H:%M:%S')" "${exit_code}" "${duration_seconds}" >> "${logfile}"
    fi
    duration_display="$(makevn_format_duration "${duration_seconds}")"
    if [[ ${exit_code} -eq 0 ]]; then
      printf '%s %s\n' "$(makevn_accent '[ok]')" "$(makevn_accent "${duration_display}")"
    else
      makevn_report_docker_runtime_failure "${command_key}" "${logfile}"
      if makevn_compact_output_enabled; then
        makevn_print_failure_excerpt "${logfile}"
      fi
      printf '%s %s\n' "$(makevn_warn 'fail')" "$(makevn_warn "exit ${exit_code} after ${duration_display}; check the log for details")"
    fi
    return ${exit_code}
  fi

  bash -c '
    repo_root="$1"
    title="$2"
    start_epoch="$3"
    logfile="$4"
    command_display="$5"
    shift 5

    cd "${repo_root}" || exit 1
    {
      printf "started: %s\n" "$(date "+%Y-%m-%d %H:%M:%S")"
      printf "pid: %s\n" "$$"
      printf "title: %s\n" "${title}"
      printf "command: %s\n" "${command_display}"
      printf "duration_started_epoch: %s\n" "${start_epoch}"
      set +e
      "$@"
      command_exit_code=$?
      set -e
      printf "finished: %s | exit_code: %s | duration_seconds: %s\n" \
        "$(date "+%Y-%m-%d %H:%M:%S")" \
        "${command_exit_code}" \
        "$(( $(date +%s) - start_epoch ))"
      exit "${command_exit_code}"
    } > "${logfile}" 2>&1
  ' bash "${repo_root}" "${title}" "${start_epoch}" "${logfile}" "${command_display}" "$@" &
  cmd_pid=$!

  if makevn_frontend_owns_loader; then
    local interrupted_by_frontend=false

    cleanup_frontend_loader_interrupt() {
      interrupted_by_frontend=true
      makevn_interrupt_process_tree "${cmd_pid}"

      set +e
      wait "${cmd_pid}" 2>/dev/null
      exit_code=$?
      set -e
    }

    trap 'cleanup_frontend_loader_interrupt' INT TERM
    set +e
    wait "${cmd_pid}"
    exit_code=$?
    set -e
    trap - INT TERM

    if [[ "${interrupted_by_frontend}" == true || ${exit_code} -eq 130 ]]; then
      return 130
    fi

    if [[ ${exit_code} -ne 0 ]]; then
      makevn_report_docker_runtime_failure "${command_key}" "${logfile}"
    fi
    return ${exit_code}
  fi

  makevn_print_command_header "${title}" "${cmd_pid}" "${relative_log_path}"
  makevn_trace_command exec "$@"

  cleanup_shell_wait_interrupt() {
    interrupted_by_shell=true
    makevn_interrupt_process_tree "${cmd_pid}"
  }

  trap 'cleanup_shell_wait_interrupt' INT TERM
  set +e
  wait "${cmd_pid}"
  exit_code=$?
  set -e
  trap - INT TERM
  end_epoch="$(date +%s)"
  duration_seconds=$((end_epoch - start_epoch))
  duration_display="$(makevn_format_duration "${duration_seconds}")"

  if [[ "${interrupted_by_shell}" == true || ${exit_code} -eq 130 ]]; then
    printf '\r\033[2K%s %s\n' "$(makevn_warn 'x')" "$(makevn_warn "interrupted after ${duration_display}")"
    return 130
  fi

  if [[ ${exit_code} -eq 0 ]]; then
    printf '%s %s\n' "$(makevn_accent '[ok]')" "$(makevn_accent "${duration_display}")"
    return 0
  fi

  makevn_report_docker_runtime_failure "${command_key}" "${logfile}"
  printf '\r\033[2K%s %s\n' "$(makevn_warn 'fail')" "$(makevn_warn "exit ${exit_code} after ${duration_display}; check the log for details")"
  return ${exit_code}
}

makevn_testcontainers_command() {
  case "$2" in
    test|verify|verify-ut|verify-ut-coverage|verify-it|verify-it-coverage|verify-changes|pr-verify) ;;
    *) return 1 ;;
  esac
  makevn_detect_testcontainers_from_repo "$1"
}

makevn_kafka_preflight() (
  local repo_root="$1" key="$2" goal
  shift 2
  case "${key}" in
    verify|verify-it|verify-it-coverage|verify-changes) ;;
    *) return 0 ;;
  esac
  makevn_load_config "${repo_root}"
  local compose_file
  compose_file="$(makevn_boot_compose_file_path "${repo_root}" || true)"
  makevn_load_isolated_ports "${repo_root}" "${compose_file}" || return $?
  [[ -n "${MAKEVN_KAFKA_BOOTSTRAP_SERVERS:-}" ]] || return 0
  for goal in "$@"; do
    case "${goal}" in
      verify|integration-test|post-integration-test)
        python3 "${MAKEVN_LIBEXEC_DIR}/common/kafka_preflight.py" "${MAKEVN_KAFKA_BOOTSTRAP_SERVERS}"
        return $?
        ;;
    esac
  done
)

# Only Docker-dependent test execution is guarded; ordinary builds are unaffected.
makevn_test_process_preflight() {
  local repo_root="$1" command_key="$2"
  case "${command_key}" in
    test|verify|verify-it|verify-it-coverage|verify-changes) ;;
    *) return 0 ;;
  esac
  [[ "${test_mode:-integration}" != unit ]] || return 0
  makevn_verify_requires_boot_docker "${repo_root}" || return 0
  command -v python3 >/dev/null 2>&1 || return 0
  watch_test_jvms=true
  python3 "${MAKEVN_LIBEXEC_DIR}/common/test_processes.py" required "${repo_root}"
}
