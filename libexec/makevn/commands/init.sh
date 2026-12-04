#!/usr/bin/env bash
set -euo pipefail

makevn_init_static_impact() {
  local repo_root="$1" base java_home result
  if ! command -v python3 >/dev/null 2>&1; then
    makevn_print_item "Test impact" "deferred: Python 3 is unavailable"
    return 0
  fi
  makevn_load_profile "${repo_root}"
  base="$(makevn_detect_maven_base_path "${repo_root}")"
  if ! java_home="$(makevn_effective_java_home "${repo_root}" code "${base}" 2>/dev/null)"; then
    makevn_print_item "Test impact" "deferred: run makevn doctor to select a compatible JDK"
    return 0
  fi
  if result="$(python3 "${SCRIPT_DIR}/common/progressive_impact.py" init-summary "${repo_root}" "${base}" "${java_home}/bin/java" 2>&1)"; then
    makevn_print_item "Test impact" "${result}"
  else
    makevn_print_item "Test impact" "deferred: ${result}"
  fi
}

# Updates the caller-local dry_run and force options.
cmd_init_parse_options() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --dry-run)
        dry_run=true
        shift
        ;;
      --force)
        force=true
        shift
        ;;
      *)
        makevn_die "Unknown init option: $1"
        ;;
    esac
  done
  return 0
}

makevn_report_post_init_doctor() (
  [[ -n "${MAKEVN_MCP_DOCTOR_METADATA_OUT:-}" && "$2" != true ]] || return 0
  export MAKEVN_MCP_INSPECTION=1
  makevn_collect_doctor_snapshot "$1" || return $?
  makevn_print_doctor_json > "${MAKEVN_MCP_DOCTOR_METADATA_OUT}"
)

cmd_init() {
  local repo_root="$1"
  local dry_run=false
  local force=false
  local state_dir
  local config_path
  local logs_dir
  local existing_manifest

  print_command_intro "${repo_root}" init

  shift
  cmd_init_parse_options "$@"

  makevn_require_unambiguous_maven_project "${repo_root}"

  if [[ -z "$(makevn_detect_maven_base_path "${repo_root}" || true)" ]]; then
    makevn_die "Cannot initialize makevn: no Maven project detected. No local configuration was created or updated."
  fi

  existing_manifest="$(makevn_manifest_path "${repo_root}")"
  if [[ -f "${existing_manifest}" && "${force}" != true ]]; then
    printf '%s\n' "$(makevn_dim "Already initialized.")"
    if [[ "${dry_run}" != true ]]; then
      makevn_refresh_impact "${repo_root}" "" init
      makevn_init_static_impact "${repo_root}"
    fi
    makevn_report_post_init_doctor "${repo_root}" "${dry_run}"
    return $?
  fi

  state_dir="$(makevn_state_dir "${repo_root}")"
  config_path="$(makevn_config_path "${repo_root}")"
  logs_dir="$(makevn_logs_dir "${repo_root}")"

  if [[ "${dry_run}" == true ]]; then
    makevn_print_header "Dry run"
    makevn_print_item "repo root" "${repo_root}"
    makevn_print_item "would create" "${state_dir}"
    makevn_print_item "would create" "${config_path}"
    makevn_print_item "would create" "$(makevn_profile_path "${repo_root}")"
    makevn_print_item "would create" "${logs_dir}"
    return 0
  fi

  makevn_start_state_phase "Initializing repository configuration"
  mkdir -p "${logs_dir}"
  [[ -f "${config_path}" ]] || makevn_write_config "${repo_root}"
  makevn_refresh_profile "${repo_root}"
  makevn_update_config_generated_contract_clean_dirs "${repo_root}"
  makevn_write_state_json "${repo_root}"
  makevn_write_manifest "${repo_root}"
  makevn_refresh_impact "${repo_root}" "" init
  makevn_init_static_impact "${repo_root}"

  printf '%s\n' "$(makevn_dim "Initialized makevn.")"
  makevn_print_item "created" ".makevn/config"
  makevn_print_item "created" ".makevn/profile.env"
  makevn_print_item "created" ".makevn/logs/"
  makevn_report_post_init_doctor "${repo_root}" "${dry_run}"
}

# Updates the caller-local dry_run options.
cmd_uninstall_parse_options() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --dry-run)
        dry_run=true
        shift
        ;;
      *)
        makevn_die "Unknown uninstall option: $1"
        ;;
    esac
  done
  return 0
}

cmd_uninstall() {
  local repo_root="$1"
  local dry_run=false
  local manifest_path

  print_command_intro "${repo_root}" uninstall

  shift
  cmd_uninstall_parse_options "$@"

  manifest_path="$(makevn_manifest_path "${repo_root}")"
  [[ -f "${manifest_path}" ]] || makevn_die "makevn is not initialized in ${repo_root}"

  if [[ "${dry_run}" == true ]]; then
    makevn_print_item "would remove" ".makevn/"
    return 0
  fi

  rm -rf "$(makevn_state_dir "${repo_root}")"
  printf '%s\n' "$(makevn_accent "makevn removed from ${repo_root}")"
}
