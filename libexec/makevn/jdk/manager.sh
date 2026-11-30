#!/usr/bin/env bash
set -euo pipefail

ACTION="${1:-}"
JDK_VERSION="${2:-}"
JDK_HOME_ARG="${3:-}"
CONFIG_FILE="${CONFIG_FILE:-makevn.config}"
# shellcheck source=/dev/null
source "$(dirname "${BASH_SOURCE[0]}")/enforcer.sh"
enforcer_ranges="$(makevn_java_enforcer_ranges "${MAKEVN_JDK_MAVEN_BASE_PATH:-}")"

extract_tool_versions_jdk_major() {
  local tool_versions_file="$1"
  local configured_jdk
  local major

  [[ -f "${tool_versions_file}" ]] || return 1
  configured_jdk="$(awk '($1 == "ivm-java" || $1 == "java") { print $2; exit }' "${tool_versions_file}")"
  [[ -n "${configured_jdk}" ]] || return 1
  major="$(printf '%s\n' "${configured_jdk}" | sed -E 's/.*-([0-9]+)(\..*)?$/\1/')"
  [[ "${major}" =~ ^[0-9]+$ ]] || return 1
  printf '%s\n' "${major}"
}

candidate_bases=(
  "$HOME/.sdkman/candidates/java"
  "${ASDF_DATA_DIR:-$HOME/.asdf}/installs/java"
  "${ASDF_DATA_DIR:-$HOME/.asdf}/installs/ivm-java"
  "$HOME/.jenv/versions"
  "/Library/Java/JavaVirtualMachines"
  "$HOME/Library/Java/JavaVirtualMachines"
  "/usr/lib/jvm"
  "/mnt/c/Program Files/Java"
  "/mnt/c/Program Files/Eclipse Adoptium"
  "/mnt/c/Program Files/Microsoft"
  "/mnt/c/Program Files/Amazon Corretto"
  "/mnt/c/Program Files/Azul"
  "/c/Program Files/Java"
  "/c/Program Files/Eclipse Adoptium"
  "/c/Program Files/Microsoft"
  "/c/Program Files/Amazon Corretto"
  "/c/Program Files/Azul"
)

if [[ -n "${MAKEVN_JDK_CANDIDATE_BASES:-}" ]]; then
  IFS=: read -r -a candidate_bases <<< "${MAKEVN_JDK_CANDIDATE_BASES}"
fi

normalize_home() {
  local home="$1"
  if [[ -d "${home}/Contents/Home" ]]; then
    home="${home}/Contents/Home"
  fi
  printf '%s\n' "${home}"
}

java_cmd_for_home() {
  local home
  home="$(normalize_home "$1")"
  if [[ -x "${home}/bin/java" ]]; then
    printf '%s\n' "${home}/bin/java"
  elif [[ -x "${home}/bin/java.exe" ]]; then
    printf '%s\n' "${home}/bin/java.exe"
  fi
}

has_java() {
  [[ -n "$(java_cmd_for_home "$1")" ]]
}

java_version_line() {
  local cmd
  cmd="$(java_cmd_for_home "$1")"
  "${cmd}" -version 2>&1 | head -1
}

major_from_version_line() {
  local legacy_major=""
  local version_line="$1"
  legacy_major="$(printf '%s\n' "${version_line}" | sed -nE 's/.*version "1\.([0-9]+).*/\1/p')"
  if [[ -n "${legacy_major}" ]]; then
    printf '%s\n' "${legacy_major}"
    return 0
  fi
  printf '%s\n' "${version_line}" | sed -nE 's/.*version "([0-9]+).*/\1/p'
}

major_for_home() {
  major_from_version_line "$(java_version_line "$1")"
}

is_stable_version_line() {
  local version=""
  version="$(printf '%s\n' "$1" | sed -nE 's/.*version "([^"]+)".*/\1/p')"
  # Numeric GA versions (including legacy Java 8) only. EA, internal and
  # project builds such as 25-loom are not interchangeable with a GA JDK.
  [[ "${version}" =~ ^[0-9]+([._][0-9]+)*(\+[0-9]+(-LTS)?)?$ ]]
}

is_stable_home() {
  is_stable_version_line "$(java_version_line "$1")"
}

matches_version() {
  local home="$1"
  local actual_major=""
  local version_line
  if [[ "${JDK_VERSION}" =~ ^[0-9]+$ ]]; then
    actual_major="$(major_for_home "${home}")"
    [[ "${actual_major}" == "${JDK_VERSION}" ]] && return 0
  fi
  version_line="$(java_version_line "${home}")"
  [[ "${version_line}" =~ \"${JDK_VERSION}(\.|\+|-|\"|[[:space:]]) ]]
}

add_home_to_list() {
  local home
  local label="$2"
  home="$(normalize_home "$1")"
  if [[ -n "${compatible_required_major:-}" ]]; then
    try_list_compatible_home "${home}" "${compatible_required_major}"
    return 0
  fi
  if ! has_java "${home}"; then
    return 0
  fi
  if grep -Fxq "${home}" "${SEEN_FILE}"; then
    return 0
  fi
  printf '%s\n' "${home}" >> "${SEEN_FILE}"
  printf '  %-14s %s\n    %s\n' "${label}" "${home}" "$(java_version_line "${home}")"
}

list_from_java_home() {
  local output
  if [[ ! -x /usr/libexec/java_home ]]; then
    return 0
  fi
  output="$(/usr/libexec/java_home -V 2>&1 || true)"
  printf '%s\n' "${output}" | sed -n 's#.* \(/.*\.jdk/Contents/Home\).*#\1#p' | while IFS= read -r home; do
    add_home_to_list "${home}" "java_home"
  done
}

brew_jdk_home() {
  local formula="$1" brew_root="$2" prefix=""
  if [[ -n "${brew_root}" ]]; then
    prefix="${brew_root}/opt/${formula}"
  else
    prefix="$(brew --prefix "${formula}" 2>/dev/null)" || return 1
  fi
  printf '%s/libexec/openjdk.jdk/Contents/Home\n' "${prefix}"
}

list_from_brew() {
  local formulas brew_root formula home
  if ! command -v brew >/dev/null 2>&1; then
    return 0
  fi
  formulas="$(brew list --formula 2>/dev/null | grep -E '^(openjdk|temurin|zulu|liberica)(@[0-9]+)?$' || true)"
  [[ -n "${formulas}" ]] || return 0
  brew_root="$(brew --prefix 2>/dev/null || true)"
  while IFS= read -r formula; do
    [[ -n "${formula}" ]] || continue
    home="$(brew_jdk_home "${formula}" "${brew_root}")" || continue
    add_home_to_list "${home}" "brew:${formula}"
  done <<< "${formulas}"
}

list_from_common_dirs() {
  local base
  local candidate
  for base in "${candidate_bases[@]}"; do
    [[ -d "${base}" ]] || continue
    for candidate in "${base}"/* "${base}"/*/Contents/Home; do
      [[ -e "${candidate}" ]] || continue
      add_home_to_list "${candidate}" "$(basename "${base}")"
    done
  done
}

list_jdks() {
  SEEN_FILE="$(mktemp)"
  export SEEN_FILE
  trap 'rm -f "${SEEN_FILE}"' EXIT
  echo "Detected local JDKs:"
  if [[ -n "${JAVA_HOME:-}" ]]; then
    add_home_to_list "${JAVA_HOME}" "JAVA_HOME"
  fi
  list_from_java_home
  list_from_brew
  list_from_common_dirs
  if [[ ! -s "${SEEN_FILE}" ]]; then
    echo "  No JDKs detected. You can still use: makevn jdk list after installing one."
  fi
}

list_compatible_homes() {
  # Dynamic scope lets the inventory callback filter without duplicating
  # Homebrew, macOS and directory discovery for compatible selection.
  local compatible_required_major="$1"
  local compatible_include_major="${2:-false}"
  SEEN_FILE="$(mktemp)"
  export SEEN_FILE
  trap 'rm -f "${SEEN_FILE}"' EXIT

  if [[ -n "${JAVA_HOME:-}" ]]; then
    add_home_to_list "${JAVA_HOME}" "JAVA_HOME"
  fi
  list_from_java_home
  list_from_brew
  list_from_common_dirs
}

resolve_compatible_version_home() {
  local required_major="$1"
  local actual_major=""
  local best_home=""
  local best_major=""
  local compatible_home=""

  [[ "${required_major}" =~ ^[0-9]+$ ]] || return 1
  while IFS=$'\t' read -r actual_major compatible_home; do
    [[ -n "${compatible_home}" ]] || continue
    [[ "${actual_major}" =~ ^[0-9]+$ ]] || continue
    if [[ -z "${best_major}" ]] || (( actual_major < best_major )); then
      best_major="${actual_major}"
      best_home="${compatible_home}"
    fi
  done < <(list_compatible_homes "${required_major}" true)
  [[ -n "${best_home}" ]] || return 1
  printf '%s\n' "${best_home}"
}

try_list_compatible_home() {
  local home
  local required_major="$2"
  local actual_major="" version_line=""

  home="$(normalize_home "$1")"
  if ! has_java "${home}"; then
    return 0
  fi
  if grep -Fxq "${home}" "${SEEN_FILE}"; then
    return 0
  fi
  printf '%s\n' "${home}" >> "${SEEN_FILE}"
  version_line="$(java_version_line "${home}")" || return 0
  is_stable_version_line "${version_line}" || return 0
  actual_major="$(major_from_version_line "${version_line}")"
  [[ "${actual_major}" =~ ^[0-9]+$ ]] || return 0
  if (( actual_major < required_major )); then
    return 0
  fi
  jdk_satisfies_enforcer "${home}" "${version_line}" || return 0
  if [[ "${compatible_include_major}" == true ]]; then
    printf '%s\t' "${actual_major}"
  fi
  printf '%s\n' "${home}"
}

try_resolve_home() {
  local home
  home="$(normalize_home "$1")"
  if has_java "${home}" && matches_version "${home}"; then
    # A repository-pinned installation is intentional, unlike major-only
    # discovery through JAVA_HOME, java_home, Homebrew or common directories.
    if [[ "${2:-false}" != true ]]; then
      is_stable_home "${home}" || return 1
      jdk_satisfies_enforcer "${home}" || return 1
    fi
    printf '%s\n' "${home}"
    return 0
  fi
  return 1
}

resolve_from_java_home() {
  local candidate
  if [[ ! -x /usr/libexec/java_home ]]; then
    return 1
  fi
  candidate="$(/usr/libexec/java_home -v "${JDK_VERSION}" 2>/dev/null || true)"
  [[ -n "${candidate}" ]] && try_resolve_home "${candidate}"
}

resolve_from_brew() {
  local formula installed brew_root home
  if ! command -v brew >/dev/null 2>&1; then
    return 1
  fi
  installed="$(brew list --formula 2>/dev/null)" || return 1
  brew_root="$(brew --prefix 2>/dev/null || true)"
  for formula in "openjdk@${JDK_VERSION}" "temurin@${JDK_VERSION}" "zulu@${JDK_VERSION}" "liberica@${JDK_VERSION}" "openjdk" "temurin" "zulu" "liberica"; do
    [[ $'\n'"${installed}"$'\n' == *$'\n'"${formula}"$'\n'* ]] || continue
    home="$(brew_jdk_home "${formula}" "${brew_root}")" || continue
    try_resolve_home "${home}" && return 0
  done
  return 1
}

resolve_from_common_dirs() {
  local base
  local candidate
  for base in "${candidate_bases[@]}"; do
    [[ -d "${base}" ]] || continue
    for candidate in "${base}"/* "${base}"/*/Contents/Home; do
      [[ -e "${candidate}" ]] || continue
      try_resolve_home "${candidate}" && return 0
    done
  done
  return 1
}

resolve_jdk_home() {
  local home
  if [[ -n "${JDK_HOME_ARG}" ]]; then
    home="$(normalize_home "${JDK_HOME_ARG}")"
    has_java "${home}" && printf '%s\n' "${home}" && return 0
    return 1
  fi
  if [[ "${JDK_VERSION}" == /* ]]; then
    home="$(normalize_home "${JDK_VERSION}")"
    has_java "${home}" && printf '%s\n' "${home}" && return 0
    return 1
  fi
  if [[ -n "${JAVA_HOME:-}" ]]; then
    try_resolve_home "${JAVA_HOME}" && return 0
  fi
  resolve_from_java_home && return 0
  resolve_from_brew && return 0
  resolve_from_common_dirs && return 0
  return 1
}

resolve_declared_asdf_home() {
  local tool_versions_file="$1"
  local tool version rest
  while read -r tool version rest || [[ -n "${tool}" ]]; do
    case "${tool}" in
      java|ivm-java)
        [[ "${version}" != */* && "${version}" != "." && "${version}" != ".." ]] || continue
        try_resolve_home "${ASDF_DATA_DIR:-$HOME/.asdf}/installs/${tool}/${version}" true && return 0
        ;;
    esac
  done < "${tool_versions_file}"
  return 1
}

resolve_tool_versions_home() {
  local tool_versions_file="$1"
  local resolved_major
  local previous_jdk_version="${JDK_VERSION}"
  local previous_jdk_home_arg="${JDK_HOME_ARG}"
  local resolved_home=""

  if ! resolved_major="$(extract_tool_versions_jdk_major "${tool_versions_file}")"; then
    return 1
  fi
  JDK_VERSION="${resolved_major}"
  JDK_HOME_ARG=""
  if ! resolved_home="$(resolve_declared_asdf_home "${tool_versions_file}" || resolve_jdk_home)"; then
    resolved_home="$(resolve_compatible_version_home "${resolved_major}" || true)"
    if [[ -z "${resolved_home}" ]]; then
      JDK_VERSION="${previous_jdk_version}"
      JDK_HOME_ARG="${previous_jdk_home_arg}"
      return 1
    fi
  fi
  JDK_VERSION="${previous_jdk_version}"
  JDK_HOME_ARG="${previous_jdk_home_arg}"
  printf '%s\n' "${resolved_home}"
}

resolve_version_home() {
  [[ -n "${JDK_VERSION}" ]] || return 1
  resolve_jdk_home
}

show_contexts() {
  local code_tool_versions="$1"
  local karate_tool_versions="$2"
  local code_home=""
  local karate_home=""
  echo "Global JAVA_HOME override: ${JAVA_HOME:-not set}"
  echo ""
  if [[ -n "${JAVA_HOME:-}" ]]; then
    echo "Effective code JDK: ${JAVA_HOME}"
    java_version_line "${JAVA_HOME}" || true
    echo ""
    echo "Effective karate JDK: ${JAVA_HOME}"
    java_version_line "${JAVA_HOME}" || true
    return 0
  fi
  if code_home="$(resolve_tool_versions_home "${code_tool_versions}")"; then
    echo "Effective code JDK: ${code_home}"
    java_version_line "${code_home}"
  else
    echo "Effective code JDK: unresolved (${code_tool_versions})"
  fi
  echo ""
  if karate_home="$(resolve_tool_versions_home "${karate_tool_versions}")"; then
    echo "Effective karate JDK: ${karate_home}"
    java_version_line "${karate_home}"
  else
    echo "Effective karate JDK: unresolved (${karate_tool_versions})"
  fi
}

case "${ACTION}" in
  current-contexts)
    show_contexts "${JDK_VERSION}" "${JDK_HOME_ARG}"
    ;;
  list)
    list_jdks
    ;;
  resolve-tool-versions)
    resolve_tool_versions_home "${JDK_VERSION}"
    ;;
  resolve-version)
    resolve_version_home
    ;;
  resolve-compatible-version)
    resolve_compatible_version_home "${JDK_VERSION}"
    ;;
  list-compatible-homes)
    list_compatible_homes "${JDK_VERSION}"
    ;;
  *)
    echo "Usage: $0 current-contexts|list|resolve-tool-versions|resolve-version|resolve-compatible-version|list-compatible-homes [arg1] [arg2]"
    exit 1
    ;;
esac
