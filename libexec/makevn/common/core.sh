#!/usr/bin/env bash
set -euo pipefail

makevn_die() {
  if [[ -n "${MAKEVN_BACKEND_METADATA_OUT:-}" && -n "${MAKEVN_BACKEND_REPO_ROOT:-}" && -n "${MAKEVN_BACKEND_COMMAND:-}" ]] \
    && declare -F makevn_write_quick_backend_log >/dev/null 2>&1; then
    makevn_write_quick_backend_log \
      "${MAKEVN_BACKEND_REPO_ROOT}" \
      "${MAKEVN_BACKEND_COMMAND}" \
      "${MAKEVN_BACKEND_COMMAND}" \
      "${MAKEVN_BACKEND_COMMAND}" \
      "${MAKEVN_BACKEND_COMMAND_DISPLAY:-makevn ${MAKEVN_BACKEND_COMMAND}}" \
      "Error: $*"
  fi
  if makevn_frontend_owns_loader 2>/dev/null; then
    makevn_print_detail_line "Error: $*"
    exit 1
  fi
  printf '%s\n' "$(makevn_warn "Error: $*")" >&2
  exit 1
}

makevn_now_utc() {
  date -u +"%Y-%m-%dT%H:%M:%SZ"
}

makevn_resolve_repo_root() {
  local candidate="${1:-$PWD}"
  local resolved=""
  if [[ ! -d "${candidate}" ]]; then
    makevn_die "Repository path does not exist: ${candidate}"
  fi
  resolved="$(CDPATH= cd -- "${candidate}" && pwd)"
  makevn_find_git_root_from_resolved_path "${resolved}" || printf '%s\n' "${resolved}"
}

makevn_find_git_root_from_resolved_path() {
  local current="$1"
  while [[ "${current}" != "/" ]]; do
    if [[ -d "${current}/.git" || -f "${current}/.git" ]]; then
      printf '%s\n' "${current}"
      return 0
    fi
    current="$(dirname "${current}")"
  done
  return 1
}

makevn_require_repo_path_is_git_root() {
  local candidate="$1"
  local command="$2"
  local resolved=""
  local git_root=""

  if [[ ! -d "${candidate}" ]]; then
    makevn_die "Repository path does not exist: ${candidate}"
  fi

  resolved="$(CDPATH= cd -- "${candidate}" && pwd)"
  git_root="$(makevn_find_git_root_from_resolved_path "${resolved}" || true)"
  if [[ -n "${git_root}" && "${resolved}" != "${git_root}" ]]; then
    makevn_die "makevn ${command} must be run from the Git repository root: ${git_root} (received: ${resolved})"
  fi
}

makevn_state_dir() {
  printf '%s/.makevn\n' "$1"
}

makevn_manifest_path() {
  printf '%s/manifest\n' "$(makevn_state_dir "$1")"
}

makevn_state_json_path() {
  printf '%s/state.json\n' "$(makevn_state_dir "$1")"
}

makevn_config_path() {
  printf '%s/config\n' "$(makevn_state_dir "$1")"
}

makevn_profile_path() {
  printf '%s/profile.env\n' "$(makevn_state_dir "$1")"
}

makevn_logs_dir() {
  printf '%s/logs\n' "$(makevn_state_dir "$1")"
}

makevn_load_isolated_ports() {
  local repo="$1" compose="$2" mode="${3:-load}" values="" assignment=""
  shift 2
  [[ $# == 0 ]] || shift
  MAKEVN_ISOLATED_PORTS_LOADED=""
  [[ "${MAKEVN_COMPOSE_PROJECT_SCOPE:-}" == worktree && -f "${compose}" ]] || return 0
  [[ -x "${MAKEVN_RUST_RUNTIME:-}" ]] || return 0
  values="$("${MAKEVN_RUST_RUNTIME}" --makevn-worktree-ports "${mode}" "${repo}" "${compose}" "$@")" || return $?
  while IFS= read -r assignment; do
    if [[ -n "${assignment}" ]]; then
      export "${assignment}"
      MAKEVN_ISOLATED_PORTS_LOADED+="${MAKEVN_ISOLATED_PORTS_LOADED:+ }${assignment}"
    fi
  done <<< "${values}"
}

makevn_default_compose_scope() {
  local repo_root="$1"
  [[ -z "${MAKEVN_COMPOSE_PROJECT_SCOPE}" ]] || return 0
  MAKEVN_COMPOSE_PROJECT_SCOPE=compose
  if [[ -f "${repo_root}/.git" && -x "${MAKEVN_RUST_RUNTIME:-}" ]]; then
    MAKEVN_COMPOSE_PROJECT_SCOPE="$("${MAKEVN_RUST_RUNTIME}" --makevn-compose-scope "${repo_root}")"
  fi
}

makevn_load_config() {
  local repo_root="$1"
  local config_path
  # Explicit caller selection (including MCP trace=false) wins over repo config.
  local caller_trace_output="${MAKEVN_TRACE_OUTPUT-}"
  if [[ ! ${MAKEVN_INHERITED_COMPOSE_SCOPE+x} ]]; then
    MAKEVN_INHERITED_COMPOSE_SCOPE="${MAKEVN_COMPOSE_PROJECT_SCOPE:-}"
  fi
  MAKEVN_COMPOSE_PROJECT_SCOPE="${MAKEVN_INHERITED_COMPOSE_SCOPE}"
  # An exported MAKEVN_APP_HEALTH_URL is a deliberate caller decision
  # (command prefix or environment) and outranks .makevn/config. A plain
  # shell-global set by an earlier in-process load has no export attribute
  # and must not shadow the config value.
  local caller_app_health_url=""
  case "$(declare -p MAKEVN_APP_HEALTH_URL 2>/dev/null)" in
    "declare -x"*) caller_app_health_url="${MAKEVN_APP_HEALTH_URL:-}" ;;
  esac
  config_path="$(makevn_config_path "${repo_root}")"

  unset MAKEVN_JAVA_HOME MAKEVN_CODE_JAVA_HOME MAKEVN_KARATE_JAVA_HOME
  unset MAKEVN_USE_MVND MAKEVN_CODE_TOOL_VERSIONS MAKEVN_KARATE_TOOL_VERSIONS MAKEVN_RUN_CMD
  unset MAKEVN_FORMAT_CHECK_GOAL MAKEVN_FORMAT_APPLY_GOAL MAKEVN_CHECKSTYLE_GOAL
  unset MAKEVN_COVERAGE_PROP_FLAGS MAKEVN_MIN_COVERAGE_THRESHOLD MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD
  unset MAKEVN_CRAP4JAVA_JAR MAKEVN_CRAP_THRESHOLD MAKEVN_CRAP_MAX_WARNINGS
  unset MAKEVN_COMPOSE_FILE MAKEVN_E2E_COMPOSE_FILE MAKEVN_LOCAL_CONTAINERS MAKEVN_APP_HEALTH_URL
  unset MAKEVN_COMPOSE_ENV_FILE MAKEVN_KAFKA_BOOTSTRAP_SERVERS
  unset MAKEVN_CLEAN_GENERATED_CONTRACT_TARGETS MAKEVN_GENERATED_CONTRACT_CLEAN_DIRS

  if [[ -f "${config_path}" ]]; then
    # shellcheck source=/dev/null
    source "${config_path}"
  fi
  makevn_default_compose_scope "${repo_root}"
  # Compose's Python diagnostics and subprocesses share the checkout setting.
  export MAKEVN_COMPOSE_PROJECT_SCOPE MAKEVN_COMPOSE_ENV_FILE
  if [[ -n "${MAKEVN_EXECUTION_COMPOSE_FILE:-}" ]]; then
    MAKEVN_COMPOSE_FILE="${MAKEVN_EXECUTION_COMPOSE_FILE}"
    MAKEVN_E2E_COMPOSE_FILE="${MAKEVN_EXECUTION_COMPOSE_FILE}"
  fi
  if [[ -n "${caller_app_health_url}" ]]; then
    export MAKEVN_APP_HEALTH_URL="${caller_app_health_url}"
  fi
  if [[ -n "${caller_trace_output}" ]]; then
    export MAKEVN_TRACE_OUTPUT="${caller_trace_output}"
  fi
}

makevn_load_profile() {
  local repo_root="$1"
  local profile_path
  profile_path="$(makevn_profile_path "${repo_root}")"
  if [[ -f "${profile_path}" ]]; then
    # shellcheck source=/dev/null
    source "${profile_path}"
  fi
}

makevn_effective_local_containers() {
  local repo_root="$1"
  local fallback="${2:-}"

  if [[ -x "${MAKEVN_RUST_RUNTIME:-}" ]]; then
    "${MAKEVN_RUST_RUNTIME}" --makevn-runtime-config local-containers "${repo_root}"
    return $?
  fi
  makevn_load_config "${repo_root}"
  if [[ -n "${MAKEVN_RUN_LOCAL_CONTAINERS+x}" ]]; then
    printf '%s\n' "${MAKEVN_RUN_LOCAL_CONTAINERS}"
  elif [[ -n "${LOCAL_CONTAINERS+x}" ]]; then
    printf '%s\n' "${LOCAL_CONTAINERS}"
  elif [[ -n "${MAKEVN_LOCAL_CONTAINERS+x}" ]]; then
    printf '%s\n' "${MAKEVN_LOCAL_CONTAINERS}"
  else
    printf '%s\n' "${fallback}"
  fi
}

makevn_managed_it_requested() {
  [[ "${MAKEVN_RUN_MANAGED_IT:-}" == true && "${MAKEVN_MANAGED_IT_ACTIVE:-}" != true ]]
}

makevn_export_local_containers() {
  local repo_root="$1" effective=""
  [[ -x "${MAKEVN_RUST_RUNTIME:-}" ]] || return 0
  effective="$("${MAKEVN_RUST_RUNTIME}" --makevn-runtime-config local-containers-env "${repo_root}")" || return $?
  if [[ "${effective}" == LOCAL_CONTAINERS=* ]]; then
    export "${effective}"
  elif [[ -n "${effective}" ]]; then
    makevn_die "Invalid effective LOCAL_CONTAINERS response from the MakeVN runtime"
  fi
}

makevn_json_escape() {
  local value="$1"

  value="${value//\\/\\\\}"
  value="${value//\"/\\\"}"
  value="${value//$'\n'/\\n}"
  value="${value//$'\r'/\\r}"
  value="${value//$'\t'/\\t}"

  printf '%s' "${value}"
}

makevn_has_word() {
  local list="$1"
  local word="$2"
  local item

  for item in ${list}; do
    if [[ "${item}" == "${word}" ]]; then
      return 0
    fi
  done

  return 1
}

makevn_append_word() {
  local list="$1"
  local word="$2"

  if [[ -z "${word}" ]]; then
    printf '%s\n' "${list}"
    return 0
  fi

  if makevn_has_word "${list}" "${word}"; then
    printf '%s\n' "${list}"
    return 0
  fi

  if [[ -n "${list}" ]]; then
    printf '%s %s\n' "${list}" "${word}"
    return 0
  fi

  printf '%s\n' "${word}"
}

makevn_merge_words() {
  local base="$1"
  local extra="$2"
  local word

  for word in ${extra}; do
    base="$(makevn_append_word "${base}" "${word}")"
  done

  printf '%s\n' "${base}"
}

makevn_trim() {
  printf '%s\n' "$(printf '%s' "$1" | sed -E 's/^[[:space:]]+//; s/[[:space:]]+$//')"
}
