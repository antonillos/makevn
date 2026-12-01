#!/usr/bin/env bash
set -euo pipefail

cmd_karate_docker_down() {
  local repo_root="$1"
  shift
  makevn_run_docker_lifecycle "${repo_root}" karate down "$@"
}

cmd_karate_docker_up() {
  local repo_root="$1"
  shift
  makevn_run_docker_lifecycle "${repo_root}" karate up "$@"
}

cmd_karate_docker_reset() {
  local repo_root="$1"
  shift
  makevn_run_docker_lifecycle "${repo_root}" karate reset "$@"
}

cmd_karate_test() {
  local repo_root="$1"
  local karate_base_path=""
  local maven_executable=""
  local test_tag="${TEST_TAG:-}"
  local cli_flags_value=""
  local -a cli_flags=()
  local -a maven_args=()
  local -a extra_args=()

  shift
  if [[ "$#" == 1 && "$1" == --list-tags ]]; then
    karate_base_path="$(makevn_detect_karate_base_path "${repo_root}")" ||
      makevn_die "No Karate Maven project detected. Expected e2e/karate/pom.xml or karate/pom.xml."
    python3 "${MAKEVN_LIBEXEC_DIR}/common/karate_tags.py" "${karate_base_path}"
    return
  fi
  if [[ "$#" == 1 && "$1" == --changed-tags ]]; then
    karate_base_path="$(makevn_detect_karate_base_path "${repo_root}")" ||
      makevn_die "No Karate Maven project detected. Expected e2e/karate/pom.xml or karate/pom.xml."
    comparison_base="$(python3 -B "${MAKEVN_LIBEXEC_DIR}/common/changes_base.py" "${repo_root}")"
    python3 "${MAKEVN_LIBEXEC_DIR}/common/karate_tags.py" \
      "${karate_base_path}" --changed "${repo_root}" "${comparison_base%...HEAD}"
    return
  fi

  while [[ $# -gt 0 ]]; do
    case "$1" in
      --tag)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --tag"
        test_tag="$2"
        shift 2
        ;;
      --)
        shift
        extra_args=("$@")
        break
        ;;
      *)
        makevn_die "Unknown karate-test option: $1"
        ;;
    esac
  done

  karate_base_path="$(makevn_detect_karate_base_path "${repo_root}" || true)"
  [[ -n "${karate_base_path}" ]] || makevn_die "No Karate Maven project detected. Expected e2e/karate/pom.xml or karate/pom.xml."
  if [[ "${MAKEVN_KARATE_CONTAINERS_CHECKED:-}" != "yes" ]]; then
    cmd_docker_ps_required "${repo_root}" --compose karate
  fi

  maven_executable="$(makevn_maven_executable "${repo_root}" "${karate_base_path}" karate)" || return $?
  cli_flags_value="$(makevn_maven_cli_flags_for_command "${repo_root}" test)"
  cli_flags_value="$(makevn_append_word "${cli_flags_value}" "-nsu")"

  maven_args=("${maven_executable}")
  if [[ -n "${cli_flags_value}" ]]; then
    read -r -a cli_flags <<< "${cli_flags_value}"
    maven_args+=("${cli_flags[@]}")
  fi
  maven_args+=(-f "${karate_base_path}/pom.xml" test -Dkarate.env=local "-Dkarate.report.options=--showLog true")
  if [[ -n "${test_tag}" ]]; then
    maven_args+=("-Dkarate.options=-t${test_tag}")
  fi
  if [[ ${#extra_args[@]} -gt 0 ]]; then
    maven_args+=("${extra_args[@]}")
  fi

  MAKEVN_COMPACT_OUTPUT=1 makevn_run_logged_in_context "${repo_root}" karate "${karate_base_path}" karate-test karate-test karate-test "${maven_args[@]}"
}

# Warn when a SNAPSHOT dependency of the Karate POM resolves to an older or missing
# local-repository copy than what the reactor just built: the separate Karate POM
# resolves its own dependencies from ~/.m2, so without this warning stale classes
# surface as confusing runtime errors (for example ClassNotFound) instead of a
# build-order diagnosis.
makevn_report_snapshot_freshness() {
  local repo_root="$1"
  local maven_base_path="$2"
  local karate_base_path=""
  local report=""
  local rc=0

  karate_base_path="$(makevn_detect_karate_base_path "${repo_root}" || true)"
  [[ -n "${karate_base_path}" ]] || return 0
  rc=0
  report="$(python3 -B "${MAKEVN_LIBEXEC_DIR}/common/snapshot_freshness.py" \
    "${karate_base_path}/pom.xml" "${maven_base_path}/pom.xml" 2>/dev/null)" || rc=$?
  # The helper exits 3 when it found stale snapshots; anything else (indeterminate,
  # no python) stays silent.
  [[ "${rc}" == 3 && -n "${report}" ]] || return 0
  while IFS= read -r line; do
    printf '%s\n' "$(makevn_warn "[warn] stale local SNAPSHOT newer in reactor: ${line}")"
  done <<< "${report}"
  printf '%s\n' "$(makevn_warn 'Karate resolves its dependencies from the local Maven repository; consider running the Karate tests from the same reactor so the fresh artifacts are used. Stale snapshots can surface as runtime errors such as ClassNotFound.')"
}

# Record actual completion, not metadata transitions (which may repeat).
makevn_run_karate_phase() (
  local phase="$1"
  shift
  if [[ -n "${MAKEVN_BACKEND_PHASE_DIR:-}" ]]; then
    local record="${MAKEVN_BACKEND_PHASE_DIR}/${phase}"
    local started="${SECONDS}"
    [[ -z "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]] || : > "${MAKEVN_BACKEND_DETAIL_OUT}"
    local title="${1#cmd_}" repo="$2"
    title="${title//_/-}"
    trap '
      rc=$?
      if grep -Fqx "title=${title}" "${MAKEVN_BACKEND_METADATA_OUT}" 2>/dev/null; then
        cp "${MAKEVN_BACKEND_METADATA_OUT}" "${record}"
      else
        printf "command=%s\nrepo=%s\ncwd=%s\nlog_path=\nrelative_log_path=\ncommand_display=%s\ntitle=%s\n" "${title}" "${repo}" "${repo}" "${title}" "${title}" > "${record}"
      fi
      printf "\nduration_seconds=%s\nexit_code=%s\n" "$((SECONDS - started))" "${rc}" >> "${record}"
      [[ -z "${MAKEVN_BACKEND_DETAIL_OUT:-}" ]] || cp "${MAKEVN_BACKEND_DETAIL_OUT}" "${record}.detail"
      exit "${rc}"
    ' EXIT
  fi
  "$@"
)

# Set the owning command's application time zone and forwarded test arguments.
makevn_parse_karate_all_options() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --app-timezone)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --app-timezone"
        app_timezone="$2"
        makevn_validate_app_timezone "${app_timezone}"
        shift 2
        ;;
      --tag)
        [[ $# -ge 2 ]] || makevn_die "Missing value for --tag"
        test_args+=("$1" "$2")
        shift 2
        ;;
      --)
        test_args+=("$@")
        break
        ;;
      *)
        makevn_die "Unknown karate-all option: $1"
        ;;
    esac
  done
}

cmd_karate_all() {
  local repo_root="$1"
  local test_rc=0
  local maven_base_path=""
  local health_url=""
  local health_timeout=""
  local app_timezone=""
  local -a test_args=()

  shift
  makevn_parse_karate_all_options "$@"

  maven_base_path="$(makevn_detect_maven_base_path "${repo_root}" || true)"
  if ! makevn_detect_app_runnable "${repo_root}" "${maven_base_path}"; then
    makevn_die "karate-all is disabled: no executable application was detected for run-app-bg. Use karate-test directly when tests do not need a local app."
  fi

  makevn_load_config "${repo_root}"
  health_url="$(makevn_app_health_url "${repo_root}" "${maven_base_path}" || true)"
  [[ -n "${health_url}" ]] || makevn_die "karate-all requires application HTTP readiness. Confirm the local HTTP health URL with interactive 'makevn doctor', answer app_health_url with doctor_configure in MCP, or export MAKEVN_APP_HEALTH_URL=<url> (an exported value outranks .makevn/config)."
  health_timeout="${MAKEVN_APP_HEALTH_TIMEOUT:-60}"
  makevn_validate_app_health_timeout "${health_timeout}"

  makevn_resolve_karate_profiles "${repo_root}"
  if [[ "${MAKEVN_DETECTED_KARATE_APP_PROFILES_STATUS}" == ambiguous && "${MAKEVN_EFFECTIVE_KARATE_APP_PROFILES_SOURCE}" == CI:* ]]; then
    makevn_die "Ambiguous Karate Spring profiles: ${MAKEVN_DETECTED_KARATE_APP_PROFILES_CANDIDATES}. Configure MAKEVN_KARATE_APP_PROFILES in .makevn/config or set SPRING_PROFILES_ACTIVE explicitly."
  fi
  if [[ "${MAKEVN_EFFECTIVE_KARATE_APP_PROFILES_SOURCE}" == config* && ! "${MAKEVN_EFFECTIVE_KARATE_APP_PROFILES}" =~ ^[A-Za-z0-9_.-]+(,[A-Za-z0-9_.-]+)*$ ]]; then
    makevn_die "Invalid MAKEVN_KARATE_APP_PROFILES: use a comma-separated list of literal Spring profile names."
  fi
  makevn_report_run_detail "Karate application profiles: ${MAKEVN_EFFECTIVE_KARATE_APP_PROFILES:-application defaults} (${MAKEVN_EFFECTIVE_KARATE_APP_PROFILES_SOURCE})"
  if [[ -z "${MAKEVN_EFFECTIVE_KARATE_APP_PROFILES}" ]]; then
    makevn_report_run_detail "No explicit Karate profiles selected. If CI requires profiles, configure MAKEVN_KARATE_APP_PROFILES in .makevn/config."
  fi

  local -x MAKEVN_KARATE_MANAGED_APP=yes
  makevn_run_karate_phase 1 cmd_karate_docker_up "${repo_root}"
  makevn_run_karate_phase 2 cmd_docker_ps_required "${repo_root}" --compose karate --wait-seconds 30 || return $?

  if [[ "${SKIP_PACKAGE:-false}" == "false" ]]; then
    makevn_run_karate_phase 3 cmd_package "${repo_root}"
  else
    printf '%s\n' "$(makevn_dim "Skipping package step (SKIP_PACKAGE=true)")"
  fi
  makevn_report_snapshot_freshness "${repo_root}" "${maven_base_path}"

  if [[ -n "${MAKEVN_EFFECTIVE_KARATE_APP_PROFILES}" ]]; then
    SPRING_PROFILES_ACTIVE="${MAKEVN_EFFECTIVE_KARATE_APP_PROFILES}" makevn_run_karate_phase 4 cmd_run_app_bg "${repo_root}" "${health_url}" "${health_timeout}" "${app_timezone}"
  else
    makevn_run_karate_phase 4 cmd_run_app_bg "${repo_root}" "${health_url}" "${health_timeout}" "${app_timezone}"
  fi
  trap 'cmd_stop_app "'"${repo_root}"'" >/dev/null 2>&1 || true' EXIT INT TERM

  set +e
  MAKEVN_KARATE_CONTAINERS_CHECKED=yes makevn_run_karate_phase 5 cmd_karate_test "${repo_root}" ${test_args[@]+"${test_args[@]}"}
  test_rc=$?
  set -e

  cmd_stop_app "${repo_root}"
  trap - EXIT INT TERM
  return "${test_rc}"
}
