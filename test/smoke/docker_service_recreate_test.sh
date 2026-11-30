#!/usr/bin/env bash
set -euo pipefail
ROOT="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "${ROOT}/libexec/makevn/common.sh"
source "${ROOT}/libexec/makevn/commands/docker.sh"
fixture="$(mktemp -d)"
trap 'rm -rf "${fixture}"' EXIT
touch "${fixture}/compose.yml"
makevn_docker_compose_file_for_kind() { printf '%s\n' "${fixture}/compose.yml"; }
makevn_docker_compose_override_file_for_kind() { :; }
makevn_resolve_docker_compose_command() { printf '%s\n' "${fixture}/compose"; }
makevn_publish_compose_resources() { :; }
makevn_collect_compose_args() { printf '%s\n' -f "$1"; }
makevn_docker_log_query() { printf '%s\n' "$@" > "${fixture}/preflight"; }
makevn_run_logged() { shift 4; "$@"; }
cat > "${fixture}/compose" <<'MOCK'
#!/usr/bin/env bash
[[ "$*" != *--force-recreate* || "${COMPOSE_REMOVE_ORPHANS:-}" == false ]] || exit 1
printf '%s\n' "$@"
MOCK
chmod +x "${fixture}/compose"

for kind in boot karate; do
  output="$(COMPOSE_REMOVE_ORPHANS=true makevn_run_docker_lifecycle "${fixture}" "${kind}" up --recreate-service wiremock)"
  [[ "${output}" == "$(printf '%s\n' -f "${fixture}/compose.yml" up --detach --no-deps --force-recreate -- wiremock)" ]]
  [[ "$(cat "${fixture}/preflight")" == "$(printf '%s\n' "${fixture}" "${kind}" startup --service wiremock)" ]]
done

# Stop at Compose selection to verify CLI routing without a Docker engine.
status=0
output="$(MAKEVN_EXECUTION_COMPOSE_FILE=none bash "${ROOT}/libexec/makevn/cli.sh" \
  --repo "${fixture}" docker-up --recreate-service test 2>&1)" || status=$?
[[ "${status}" != 0 && "${output}" == *'Docker compose selection failed'* ]]
output="$(makevn_run_docker_lifecycle "${fixture}" boot up)"
[[ "${output}" == "$(printf '%s\n' -f "${fixture}/compose.yml" up --detach)" ]]
for invalid in '' --force-recreate 'mock db'; do
  if (makevn_run_docker_lifecycle "${fixture}" boot up --recreate-service "${invalid}") >/dev/null 2>&1; then
    exit 1
  fi
done
