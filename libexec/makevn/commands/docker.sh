#!/usr/bin/env bash

makevn_resolve_docker_compose_command() {
  if command -v docker-compose >/dev/null 2>&1; then
    printf 'docker-compose\n'
  elif docker compose version >/dev/null 2>&1; then
    printf 'docker compose\n'
  else
    return 1
  fi
}

# shellcheck source=../docker/compose_args.sh
source "$(dirname "${BASH_SOURCE[0]}")/../docker/compose_args.sh"

# Optional frontend-only side channel; telemetry must never block the command.
makevn_publish_compose_resources() {
  local repo_root="$1" compose_command="$2" compose_file="$3" override_file="$4"
  local output="${MAKEVN_FRONTEND_RESOURCE_SCOPE_OUT:-}" temporary=""
  local -a command_words=()
  [[ -n "${output}" && -f "${compose_file}" ]] || return 0
  [[ "${repo_root}${compose_file}${override_file}" != *$'\n'* ]] || return 0
  read -r -a command_words <<< "${compose_command}"
  temporary="$(mktemp "${output}.tmp.XXXXXX" 2>/dev/null)" || return 0
  if {
    printf '%s\n' "${repo_root}" "${command_words[@]}" &&
      makevn_collect_compose_args "${compose_file}" "${override_file}" "${repo_root}"
  } > "${temporary}"; then
    mv "${temporary}" "${output}" 2>/dev/null || true
  fi
  rm -f "${temporary}" 2>/dev/null || true
  return 0
}

makevn_publish_boot_resources() {
  local repo_root="$1"
  [[ -n "${MAKEVN_FRONTEND_RESOURCE_SCOPE_OUT:-}" ]] || return 0
  makevn_publish_compose_resources "${repo_root}" \
    "$(makevn_resolve_docker_compose_command || true)" \
    "$(makevn_boot_compose_file_path "${repo_root}" || true)" \
    "$(makevn_boot_compose_override_file_path "${repo_root}" || true)"
}

makevn_parse_docker_args() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --tail)
        shift
        ;;
      *)
        makevn_die "Unknown docker option: $1"
        ;;
    esac
  done
}

makevn_require_non_negative_integer() {
  local value="$1"
  local option_name="$2"

  [[ "${value}" =~ ^[0-9]+$ ]] || makevn_die "Invalid value for ${option_name}: ${value}. Expected a non-negative integer."
}

makevn_docker_compose_file_for_kind() {
  local repo_root="$1"
  local compose_kind="$2"

  case "${compose_kind}" in
    boot)
      makevn_boot_compose_file_path "${repo_root}"
      ;;
    karate)
      makevn_karate_compose_file_path "${repo_root}"
      ;;
    *)
      makevn_die "Unknown docker compose selection: ${compose_kind}. Expected boot or karate."
      ;;
  esac
}

makevn_docker_compose_override_file_for_kind() {
  local repo_root="$1"
  local compose_kind="$2"

  case "${compose_kind}" in
    boot)
      makevn_boot_compose_override_file_path "${repo_root}"
      ;;
    karate)
      makevn_karate_compose_override_file_path "${repo_root}"
      ;;
    *)
      makevn_die "Unknown docker compose selection: ${compose_kind}. Expected boot or karate."
      ;;
  esac
}

print_boot_docker_service_issues() {
  local repo_root="$1"
  local compose_file=""
  local compose_override_file=""
  local docker_ps_script="${MAKEVN_LIBEXEC_DIR}/docker/ps.sh"
  local extract_services_script="${MAKEVN_LIBEXEC_DIR}/docker/extract_services.sh"
  local services=""
  local docker_compose_cmd=""
  local compose_args=""
  local output=""

  compose_file="$(makevn_boot_compose_file_path "${repo_root}" || true)"
  compose_override_file="$(makevn_boot_compose_override_file_path "${repo_root}" || true)"
  [[ -f "${compose_file}" ]] || return 0
  [[ -f "${docker_ps_script}" && -f "${extract_services_script}" ]] || return 0

  services="$(bash "${extract_services_script}" "${compose_file}" || true)"
  [[ -n "${services}" ]] || return 0

  docker_compose_cmd="$(makevn_resolve_docker_compose_command || true)"
  [[ -n "${docker_compose_cmd}" ]] || return 0

  compose_args="-f ${compose_file}"
  if [[ -f "${compose_override_file}" ]]; then
    compose_args+=" -f ${compose_override_file}"
  fi

  output="$(cd "${repo_root}" && MAKEVN_EXECUTION_COMPOSE_FILE="${compose_file}" COMPOSE_ARGS="${compose_args}" SERVICES="${services}" DOCKER_COMPOSE="${docker_compose_cmd}" bash "${docker_ps_script}" || true)"
  if [[ -n "${output}" ]]; then
    printf '%s\n' "${output}"
  fi
}

makevn_verify_requires_boot_docker() {
  local repo_root="$1"
  local compose_file=""
  local local_containers=""

  compose_file="$(makevn_boot_compose_file_path "${repo_root}" || true)"
  [[ -f "${compose_file}" ]] || return 1

  makevn_load_config "${repo_root}"
  if [[ -n "${MAKEVN_COMPOSE_FILE:-}" ]]; then
    return 0
  fi

  case "${compose_file}" in
    */src/test/resources/compose/docker-compose.yml)
      return 0
      ;;
  esac

  makevn_load_profile "${repo_root}"
  local_containers="$(makevn_effective_local_containers "${repo_root}" "${MAKEVN_PROFILE_VERIFY_IT_LOCAL_CONTAINERS:-}")" || return 1
  case "${local_containers}" in
    ""|[Ff][Aa][Ll][Ss][Ee]|[Nn][Oo]|0) return 1 ;;
    *) return 0 ;;
  esac
}

makevn_run_managed_it() {
  local repo_root="$1" command="$2" compose_file="$3"
  shift 3
  [[ -x "${MAKEVN_RUST_RUNTIME:-}" ]] || makevn_die "Managed IT requires the MakeVN Rust runtime"
  "${MAKEVN_RUST_RUNTIME}" --makevn-runtime-config managed-it "${repo_root}" "${compose_file}" \
    "${MAKEVN_COMPOSE_PROJECT_SCOPE}" "${MAKEVN_LIBEXEC_DIR}/backend.sh" "${command}" "$@"
}

makevn_docker_diagnosis() {
  local code="$1" suggestion="$2"
  printf 'Docker diagnosis: {"code":"%s"}\n%s\n' "${code}" "${suggestion}"
  if [[ -n "${MAKEVN_DOCKER_LOG_SUGGESTION_OUT:-}" ]]; then
    printf '%s' "${suggestion}" > "${MAKEVN_DOCKER_LOG_SUGGESTION_OUT}"
  fi
}

cmd_docker_ps_required() {
  local repo_root="$1"
  local compose_kind="boot"
  local wait_seconds=0
  local compose_file=""
  local compose_override_file=""
  local docker_compose_cmd="" arg="" collected_args=""
  local -a command_words=() compose_args=()

  shift
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --tail)
        shift
        ;;
      --compose)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --compose"
        compose_kind="$2"
        shift 2
        ;;
      --wait-seconds)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --wait-seconds"
        wait_seconds="$2"
        makevn_require_non_negative_integer "${wait_seconds}" "--wait-seconds"
        shift 2
        ;;
      *)
        makevn_die "Unknown docker option: $1"
        ;;
    esac
  done

  compose_file="$(makevn_docker_compose_file_for_kind "${repo_root}" "${compose_kind}" || true)"
  compose_override_file="$(makevn_docker_compose_override_file_for_kind "${repo_root}" "${compose_kind}" || true)"
  if [[ ! -f "${compose_file}" ]]; then
    makevn_docker_diagnosis compose_selection_unresolved \
      "Verify the selected ${compose_kind} Compose file. Run doctor in this worktree if no file is configured."
    makevn_die "Docker compose file not found for ${compose_kind}: ${compose_file}"
  fi
  docker_compose_cmd="$(makevn_resolve_docker_compose_command || true)"
  if [[ -z "${docker_compose_cmd}" ]]; then
    makevn_docker_diagnosis compose_unavailable "Restore Docker Compose availability before retrying readiness."
    makevn_die "Neither docker-compose nor 'docker compose' is available."
  fi
  makevn_load_isolated_ports "${repo_root}" "${compose_file}" || return $?
  makevn_publish_compose_resources "${repo_root}" "${docker_compose_cmd}" "${compose_file}" "${compose_override_file}"

  read -r -a command_words <<< "${docker_compose_cmd}"
  collected_args="$(makevn_collect_compose_args "${compose_file}" "${compose_override_file}" "${repo_root}")" || return $?
  while IFS= read -r arg; do compose_args+=("${arg}"); done <<< "${collected_args}"
  if [[ "${compose_kind}" == karate && -n "${PROFILE:-}" ]]; then
    compose_args+=(--profile "${PROFILE}")
  fi
  makevn_run_logged "${repo_root}" docker-ps-required docker-ps-required docker-ps-required \
    python3 "${MAKEVN_LIBEXEC_DIR}/docker/logs.py" readiness --repo "${repo_root}" \
    --compose "${compose_kind}" --file "${compose_file}" --wait-seconds "${wait_seconds}" \
    -- "${command_words[@]}" "${compose_args[@]}" || return $?

  if [[ "${MAKEVN_MANAGED_IT_ACTIVE:-}" == true && "${MAKEVN_COMPOSE_PROJECT_SCOPE:-}" == worktree ]]; then
    "${MAKEVN_RUST_RUNTIME}" --makevn-worktree-ports verify-running "${repo_root}" "${compose_file}" \
      "${compose_override_file}" "${docker_compose_cmd}" || return $?
  fi
  if ! python3 "${MAKEVN_LIBEXEC_DIR}/docker/bind_mounts.py" required "${repo_root}" "${compose_file}" "${compose_override_file}"; then
    makevn_docker_diagnosis bind_mount_check_failed \
      "Resolve the reported bind mount validation failure before retrying readiness."
    return 1
  fi
}

makevn_run_docker_lifecycle() (
  local repo_root="$1" compose_kind="$2" action="$3"
  local title="docker-${action}"
  local compose_file="" compose_override_file="" docker_compose_cmd="" arg="" collected_args=""
  local -a docker_compose=() compose_args=()

  shift 3
  local service=""
  local -a startup_args=()
  if [[ "${action}" == up && "${1:-}" == --recreate-service ]]; then
    [[ $# == 2 && "$2" =~ ^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$ ]] ||
      makevn_die "--recreate-service requires exactly one Compose service name"
    service="$2"
    startup_args=(--service "$2")
    shift 2
  fi
  local owned_only=false
  for arg in "$@"; do
    if [[ "${arg}" == --owned-only && "${action}" == down ]]; then
      owned_only=true
    else
      makevn_parse_docker_args "${arg}"
    fi
  done
  [[ "${compose_kind}" != karate ]] || title="karate-${title}"
  compose_file="$(makevn_docker_compose_file_for_kind "${repo_root}" "${compose_kind}" || true)"
  compose_override_file="$(makevn_docker_compose_override_file_for_kind "${repo_root}" "${compose_kind}" || true)"
  if [[ ! -f "${compose_file}" ]]; then
    makevn_docker_diagnosis compose_selection_unresolved \
      "Verify the selected ${compose_kind} Compose file. Run doctor in this worktree if no file is configured."
    if [[ "${compose_kind}" == boot ]]; then
      makevn_die "Docker compose selection failed. $(makevn_boot_compose_resolution_error "${repo_root}")"
    fi
    makevn_die "Karate docker compose file not found. Configure MAKEVN_E2E_COMPOSE_FILE or add e2e/karate/src/test/resources/compose/docker-compose.yml."
  fi

  docker_compose_cmd="$(makevn_resolve_docker_compose_command || true)"
  if [[ -z "${docker_compose_cmd}" ]]; then
    makevn_docker_diagnosis compose_unavailable "Restore Docker Compose availability before retrying."
    makevn_die "Neither docker-compose nor 'docker compose' is available."
  fi
  if [[ "${MAKEVN_COMPOSE_PROJECT_SCOPE:-}" == worktree && -x "${MAKEVN_RUST_RUNTIME:-}" ]]; then
    # Serialize lifecycle commands against managed IT using this worktree.
    if [[ "${MAKEVN_MANAGED_IT_ACTIVE:-}" != true ]]; then
      local managed_lock
      managed_lock="$(makevn_state_dir "${repo_root}")/managed-it.lock"
      mkdir -p "$(dirname "${managed_lock}")" || return $?
      [[ ! -L "${managed_lock}" ]] || makevn_die "Unsafe managed IT lock: ${managed_lock}"
      exec 8>>"${managed_lock}" || return $?
      "${MAKEVN_RUST_RUNTIME}" --makevn-runtime-config lock 8 || return $?
    fi
    # Hold the allocation lock across startup so another MakeVN process can
    # only plan after the engine has claimed the selected host ports.
    local lock_dir="${TMPDIR:-/tmp}/makevn-ports-${UID}"
    (umask 077; mkdir -p "${lock_dir}") || return $?
    [[ -O "${lock_dir}" && ! -L "${lock_dir}" && ! -L "${lock_dir}/startup.lock" ]] ||
      makevn_die "Unsafe MakeVN Compose startup lock: ${lock_dir}"
    exec 9>>"${lock_dir}/startup.lock" || return $?
    if [[ "${action}" == down ]]; then
      makevn_load_isolated_ports "${repo_root}" "${compose_file}" load-locked 9 || return $?
    else
      local profile=""
      [[ "${compose_kind}" != karate ]] || profile="${PROFILE:-}"
      makevn_load_isolated_ports "${repo_root}" "${compose_file}" prepare \
        "${compose_override_file}" "${docker_compose_cmd}" "${profile}" 9 || return $?
    fi
  fi
  read -r -a docker_compose <<< "${docker_compose_cmd}"
  collected_args="$(makevn_collect_compose_args "${compose_file}" "${compose_override_file}" "${repo_root}")" || return $?
  while IFS= read -r arg; do compose_args+=("${arg}"); done <<< "${collected_args}"
  if [[ "${compose_kind}" == karate && -n "${PROFILE:-}" ]]; then
    compose_args+=(--profile "${PROFILE}")
  fi

  makevn_publish_compose_resources "${repo_root}" "${docker_compose_cmd}" "${compose_file}" "${compose_override_file}"
  if [[ "${owned_only}" == true ]]; then
    makevn_run_logged "${repo_root}" "${title}" "${title}" "${title}" \
      python3 "${MAKEVN_LIBEXEC_DIR}/docker/logs.py" owned-down --repo "${repo_root}" \
      --compose "${compose_kind}" --file "${compose_file}" -- "${docker_compose[@]}" "${compose_args[@]}"
    return $?
  fi
  local preflight=ownership
  [[ "${action}" != up ]] || preflight=startup
  makevn_docker_log_query "${repo_root}" "${compose_kind}" "${preflight}" ${startup_args[@]+"${startup_args[@]}"} || return $?
  local status=0
  makevn_run_logged "${repo_root}" "${title}" "${title}" "${title}" bash -e -c '
    action="$1"
    service="$2"
    shift 2
    case "${action}" in
      up)
        if [[ -n "${service}" ]]; then
          COMPOSE_REMOVE_ORPHANS=false "$@" up --detach --no-deps --force-recreate -- "${service}"
        elif [[ "${MAKEVN_MANAGED_IT_ACTIVE:-}" == true ]]; then
          COMPOSE_REMOVE_ORPHANS=false "$@" up --detach --no-recreate
        else
          "$@" up --detach
        fi
        ;;
      down) "$@" down ;;
      reset)
        "$@" down -v --remove-orphans
        "$@" up --detach
        ;;
    esac
  ' bash "${action}" "${service}" "${docker_compose[@]}" "${compose_args[@]}" || status=$?
  if [[ "${status}" != 0 && "${action}" != down ]]; then
    makevn_docker_log_query "${repo_root}" "${compose_kind}" suggest || true
  fi
  if [[ "${status}" == 0 && "${action}" == up &&
    "${MAKEVN_COMPOSE_PROJECT_SCOPE:-}" == worktree && -x "${MAKEVN_RUST_RUNTIME:-}" ]]; then
    "${MAKEVN_RUST_RUNTIME}" --makevn-worktree-ports report "${repo_root}" "${compose_file}" || true
  fi
  return "${status}"
)

makevn_docker_log_query() (
  local repo_root="$1" compose_kind="$2" mode="$3"
  shift 3
  local compose_file="" override_file="" compose_command="" arg="" collected_args=""
  local -a command_words=() compose_args=()
  compose_file="$(makevn_docker_compose_file_for_kind "${repo_root}" "${compose_kind}")" || return 1
  override_file="$(makevn_docker_compose_override_file_for_kind "${repo_root}" "${compose_kind}")" || return 1
  [[ -f "${compose_file}" ]] || makevn_die "Docker compose file not found for ${compose_kind}"
  makevn_load_isolated_ports "${repo_root}" "${compose_file}" load-compose || return $?
  compose_command="$(makevn_resolve_docker_compose_command)" || return 1
  read -r -a command_words <<< "${compose_command}"
  collected_args="$(makevn_collect_compose_args "${compose_file}" "${override_file}" "${repo_root}")" || return $?
  while IFS= read -r arg; do compose_args+=("${arg}"); done <<< "${collected_args}"
  if [[ "${compose_kind}" == karate && -n "${PROFILE:-}" ]]; then
    compose_args+=(--profile "${PROFILE}")
  fi
  python3 "${MAKEVN_LIBEXEC_DIR}/docker/logs.py" "${mode}" --repo "${repo_root}" --compose "${compose_kind}" --file "${compose_file}" "$@" -- "${command_words[@]}" "${compose_args[@]}"
)

cmd_docker_logs() {
  local repo_root="$1" compose_kind=boot tail=100
  local -a services=()
  shift
  while [[ $# -gt 0 ]]; do
    if [[ "$1" == --json ]]; then
      services+=(--json)
      shift
      continue
    fi
    [[ $# -ge 2 ]] || makevn_die "Missing value for $1"
    case "$1" in
      --compose) compose_kind="$2" ;;
      --tail) tail="$2" ;;
      --service) services+=(--service "$2") ;;
      --since|--contains) services+=("$1=$2") ;;
      *) makevn_die "Unknown docker logs option: $1" ;;
    esac
    shift 2
  done
  makevn_docker_log_query "${repo_root}" "${compose_kind}" logs --tail "${tail}" "${services[@]}"
}

cmd_docker_up() {
  local repo_root="$1"
  shift
  makevn_run_docker_lifecycle "${repo_root}" boot up "$@"
}

cmd_docker_down() {
  local repo_root="$1"
  shift
  makevn_run_docker_lifecycle "${repo_root}" boot down "$@"
}

cmd_docker_reset() {
  local repo_root="$1"
  shift
  makevn_run_docker_lifecycle "${repo_root}" boot reset "$@"
}

cmd_docker_ps() {
  local repo_root="$1"
  local docker_ps_script="${MAKEVN_LIBEXEC_DIR}/docker/ps.sh"

  shift
  makevn_parse_docker_args "$@"

  [[ -f "${docker_ps_script}" ]] || makevn_die "Docker ps helper script not found: ${docker_ps_script}"

  makevn_load_isolated_ports "${repo_root}" "$(makevn_boot_compose_file_path "${repo_root}" || true)" load-compose || return $?
  makevn_publish_boot_resources "${repo_root}"
  makevn_run_logged "${repo_root}" docker-ps docker-ps docker-ps bash "${docker_ps_script}"
}

cmd_docker_stats() {
  local repo_root="$1"
  local docker_stats_script="${MAKEVN_LIBEXEC_DIR}/docker/stats.sh"

  shift
  makevn_parse_docker_args "$@"

  [[ -f "${docker_stats_script}" ]] || makevn_die "Docker stats helper script not found: ${docker_stats_script}"

  makevn_load_isolated_ports "${repo_root}" "$(makevn_boot_compose_file_path "${repo_root}" || true)" load-compose || return $?
  makevn_publish_boot_resources "${repo_root}"
  makevn_run_logged "${repo_root}" docker-stats docker-stats docker-stats bash "${docker_stats_script}"
}
