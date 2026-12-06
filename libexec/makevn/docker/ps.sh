#!/usr/bin/env bash
set -euo pipefail
# shellcheck source=compose_args.sh
source "$(dirname "${BASH_SOURCE[0]}")/compose_args.sh"
selected_args=()
if [[ -n "${MAKEVN_EXECUTION_COMPOSE_FILE:-}" && "${MAKEVN_EXECUTION_COMPOSE_FILE}" != none ]]; then
  collected_args="$(makevn_collect_compose_args "${MAKEVN_EXECUTION_COMPOSE_FILE}" "$(dirname "${MAKEVN_EXECUTION_COMPOSE_FILE}")/docker-compose.override.yml")"
  while IFS= read -r arg; do selected_args+=("${arg}"); done <<< "${collected_args}"
fi

compose_args="${COMPOSE_ARGS:-}"
services="${SERVICES:-}"
docker_compose="${DOCKER_COMPOSE:-}"
show_all_containers="${SHOW_ALL_CONTAINERS:-false}"
if [[ "${MAKEVN_EXECUTION_COMPOSE_FILE:-}" == none ]]; then
  compose_args=''
  services=''
fi

if [[ -n "${services}" && -z "${compose_args}" ]]; then
  printf 'ERR: COMPOSE_ARGS is required when SERVICES is provided\n' >&2
  exit 1
fi

if [[ -z "${docker_compose}" ]]; then
  if command -v docker-compose >/dev/null 2>&1; then
    docker_compose="docker-compose"
  else
    docker_compose="docker compose"
  fi
fi

if [[ "${show_all_containers}" == "true" || -z "${services}" ]]; then
  if [[ -n "${MAKEVN_EXECUTION_COMPOSE_FILE:-}" && "${MAKEVN_EXECUTION_COMPOSE_FILE}" != none ]]; then
    container_ids="$(${docker_compose} "${selected_args[@]}" ps -aq)" || exit $?
  else
    container_ids="$(docker ps -aq)" || exit $?
    printf '%s\n' 'Scope: Docker engine (all containers; repository ownership and readiness not established).'
  fi
  printf '%-28s %-12s %-12s %-12s\n' 'NAME' 'STATE' 'HEALTH' 'CONTAINER'
  printf '%-28s %-12s %-12s %-12s\n' '----' '-----' '------' '---------'
  while IFS= read -r cid; do
    [[ -n "${cid}" ]] || continue
    name="$(docker inspect -f '{{.Name}}' "${cid}" 2>/dev/null | sed 's#^/##')"
    state="$(docker inspect -f '{{.State.Status}}' "${cid}" 2>/dev/null || printf 'unknown')"
    health="$(docker inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "${cid}" 2>/dev/null || printf 'unknown')"
    printf '%-28s %-12s %-12s %-12s\n' "${name}" "${state}" "${health}" "${cid:0:12}"
  done <<< "${container_ids}"
  exit 0
fi

selected_service_id() {
  if [[ ${#selected_args[@]} -gt 0 ]]; then
    ${docker_compose} "${selected_args[@]}" ps -aq "$1"
  else
    ${docker_compose} ${compose_args} ps -aq "$1"
  fi
}

has_errors=false
declare -a rows=()
declare -a diagnostics=()
diagnostic_file="$(mktemp)"
trap 'rm -f "${diagnostic_file}"' EXIT

for service in ${services}; do
  if ! cid="$(selected_service_id "${service}" 2> "${diagnostic_file}")"; then
    diagnostics+=("$(cat "${diagnostic_file}")")
    cid=""
  fi

  if [[ -z "${cid}" ]]; then
    has_errors=true
    rows+=("${service}|missing|-|-")
    continue
  fi

  while IFS= read -r cid; do
    state="$(docker inspect -f '{{.State.Status}}' "${cid}" 2>/dev/null || printf 'unknown')"
    health="$(docker inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "${cid}" 2>/dev/null || printf 'unknown')"
    exit_code="$(docker inspect -f '{{.State.ExitCode}}' "${cid}" 2>/dev/null || printf 'unknown')"

    if [[ "${state}" != "running" || ("${health}" != "none" && "${health}" != "healthy") ]]; then
      has_errors=true
      diagnostics+=("${service}: state=${state} health=${health} exit_code=${exit_code}")
      if logs="$(docker logs --tail 40 "${cid}" 2>&1)"; then
        diagnostics+=("${service} recent logs (up to 40 lines):" "${logs:-<empty>}")
      else
        diagnostics+=("${service} logs unavailable: ${logs:-unknown error}")
      fi
    fi

    rows+=("${service}|${state}|${health}|${cid:0:12}")
  done <<< "${cid}"
done

if [[ "${has_errors}" == "true" ]]; then
  printf '\n%-28s %-12s %-12s %-12s\n' 'NAME' 'STATE' 'HEALTH' 'CONTAINER'
  printf '%-28s %-12s %-12s %-12s\n' '----' '-----' '------' '---------'
  for row in "${rows[@]}"; do
    IFS='|' read -r name state health cid <<< "${row}"
    printf '%-28s %-12s %-12s %-12s\n' "${name}" "${state}" "${health}" "${cid}"
  done
  for diagnostic in ${diagnostics[@]+"${diagnostics[@]}"}; do
    [[ -z "${diagnostic}" ]] || printf '%s\n' "${diagnostic}"
  done
fi
