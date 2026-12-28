#!/usr/bin/env bash
# Sourced by run.sh; can also run independently for focused verification.

doctor_health_pty() {
  python3 "${ROOT_DIR}/test/smoke/doctor_health_prompt_test.py" "${CLI}" "$@"
}

doctor_health_fixture() {
  local repo="$1"
  mkdir -p "${repo}/src/main/java/com/example"
  printf '<project><modelVersion>4.0.0</modelVersion><groupId>com.example</groupId><artifactId>app</artifactId><version>1</version><dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></project>\n' >"${repo}/pom.xml"
  printf 'public class Application { public static void main(String[] args) {} }\n' >"${repo}/src/main/java/com/example/Application.java"
  "${CLI}" --repo "${repo}" init >/dev/null
}

test_doctor_http_server_signals() (
  source "${ROOT_DIR}/libexec/makevn/common.sh"
  local repo="${TMP_ROOT}/doctor-http-signals"
  local artifact dependencies
  mkdir -p "${repo}"
  for artifact in spring-boot-starter-web spring-boot-starter-webflux spring-boot-starter-actuator quarkus-rest quarkus-rest-jackson quarkus-resteasy-reactive micronaut-http-server-netty; do
    printf '<project><dependencies><dependency><artifactId>%s</artifactId></dependency></dependencies></project>\n' "${artifact}" >"${repo}/pom.xml"
    makevn_detect_app_http_signal "${repo}" || fail "HTTP server dependency not recognized: ${artifact}"
  done
  printf '<project/>' >"${repo}/pom.xml"
  for artifact in spring-boot-starter-batch quarkus-rest-client quarkus-rest-client-jackson micronaut-http-client; do
    printf '<project><dependencies><dependency><artifactId>%s</artifactId></dependency></dependencies></project>\n' "${artifact}" >"${repo}/pom.xml"
    ! makevn_detect_app_http_signal "${repo}" || fail "non-server dependency requires HTTP health: ${artifact}"
  done
  printf '<m:project xmlns:m="http://maven.apache.org/POM/4.0.0"><m:dependencies><m:dependency><m:artifactId> spring-boot-starter-web </m:artifactId><m:scope> runtime </m:scope></m:dependency></m:dependencies></m:project>\n' >"${repo}/pom.xml"
  makevn_detect_app_http_signal "${repo}" || fail "namespaced runtime dependency not recognized"
  for dependencies in \
    '<dependencyManagement><dependencies><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></dependencyManagement>' \
    '<dependencies><dependency><artifactId>spring-boot-starter-web</artifactId><scope>test</scope></dependency></dependencies>'; do
    printf '<project><profiles><profile><activation><activeByDefault>true</activeByDefault></activation>%s</profile></profiles></project>\n' "${dependencies}" >"${repo}/pom.xml"
    ! makevn_detect_app_http_signal "${repo}" || fail "default profile non-application dependency requires HTTP health"
  done
  printf '<project/>' >"${repo}/pom.xml"
  mkdir -p "${repo}/src/test/resources/fixture" "${repo}/module"
  printf '<project><dependencies><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></project>' >"${repo}/src/test/resources/fixture/pom.xml"
  printf '<project><dependencies><dependency><artifactId>spring-boot-starter-actuator</artifactId></dependency></dependencies></project>' >"${repo}/module/pom.xml"
  ! makevn_detect_app_http_signal "${repo}" || fail "undeclared fixture or module detected"
  printf '<project><modules><module>module</module></modules></project>' >"${repo}/pom.xml"
  makevn_detect_app_http_signal "${repo}" || fail "declared module not detected"
  makevn_detect_spring_boot_actuator_from_repo "${repo}" || fail "declared actuator not detected"
  mkdir -p "${repo}/child"
  printf '<project><dependencyManagement><dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId><scope>test</scope></dependency></dependencies></dependencyManagement></project>' >"${repo}/pom.xml"
  printf '<project><parent><relativePath>../pom.xml</relativePath></parent><dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></project>' >"${repo}/child/pom.xml"
  ! makevn_detect_app_http_signal "${repo}/child" || fail "inherited test scope requires HTTP health"
  printf '<project><parent><relativePath>../pom.xml</relativePath></parent><dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId><scope>runtime</scope></dependency></dependencies></project>' >"${repo}/child/pom.xml"
  makevn_detect_app_http_signal "${repo}/child" || fail "explicit runtime scope should override managed test scope"
  ! makevn_detect_app_http_signal "" || fail "missing Maven root must not require HTTP health"
)

test_doctor_http_signal_guards() (
  source "${ROOT_DIR}/libexec/makevn/common.sh"
  local repo="${TMP_ROOT}/doctor-signal-guards"
  mkdir -p "${repo}"
  printf '<project><dependencies><dependency><artifactId>project-spring-boot-starter-web</artifactId></dependency></dependencies></project>\n' >"${repo}/pom.xml"
  ! makevn_detect_app_http_signal "${repo}" || fail "partial-name artifacts must not satisfy the HTTP signal"
)

test_doctor_detects_framework_namespace_context_path() {
  local repo="${TMP_ROOT}/doctor-framework-context-path"
  local output

  mkdir -p "${repo}/boot/src/main/resources"
  printf '<project><modules><module>boot</module></modules></project>\n' >"${repo}/pom.xml"
  printf '<project><dependencies><dependency><artifactId>spring-boot-starter-web</artifactId></dependency><dependency><artifactId>spring-boot-starter-actuator</artifactId></dependency></dependencies></project>\n' >"${repo}/boot/pom.xml"
  cat > "${repo}/boot/src/main/resources/application-standalone.yml" <<'EOF'
acme:
  server:
    context-path: /sample
EOF
  printf 'server.port=18080\n' >"${repo}/boot/src/main/resources/application.properties"

  output="$(${CLI} --repo "${repo}" doctor)"

  [[ "${output}" == *"Detected app health URL: http://localhost:18080/sample/actuator/health"* ]] \
    || fail "doctor should honor a framework-namespaced context path: ${output}"

  printf 'acme.server.context-path=/fallback\nserver.servlet.context-path=/primary\n' >> "${repo}/boot/src/main/resources/application.properties"
  output="$(${CLI} --repo "${repo}" doctor)"
  [[ "${output}" == *"Detected app health URL: http://localhost:18080/primary/actuator/health"* ]] \
    || fail "standard context path must take precedence: ${output}"
}

test_doctor_managed_and_test_dependencies_do_not_require_http_health() {
  local repo="${TMP_ROOT}/doctor-non-application-dependencies"
  local output="${TMP_ROOT}/doctor-non-application-dependencies.json"
  local dependencies
  mkdir -p "${repo}"
  for dependencies in \
    '<dependencyManagement><dependencies><dependency><artifactId>spring-boot-starter-actuator</artifactId></dependency></dependencies></dependencyManagement>' \
    '<dependencies><dependency><artifactId>spring-boot-starter-actuator</artifactId><scope>test</scope></dependency></dependencies>' \
    '<build><plugins><plugin><dependencies><dependency><artifactId>spring-boot-starter-actuator</artifactId></dependency></dependencies></plugin></plugins></build>'; do
    printf '<project xmlns="http://maven.apache.org/POM/4.0.0"><modelVersion>4.0.0</modelVersion><groupId>example</groupId><artifactId>library</artifactId><version>1</version>%s</project>\n' "${dependencies}" >"${repo}/pom.xml"
    "${CLI}" --repo "${repo}" init --force >/dev/null
    bash "${ROOT_DIR}/libexec/makevn/backend.sh" doctor --repo "${repo}" --format json >"${output}"
    python3 - "${output}" <<'PYTEST'
import json
import sys
with open(sys.argv[1]) as stream:
    data = json.load(stream)
assert data["repository_analysis"]["application_runnable"] == "no", data
assert "app_health_url" not in {item["id"] for item in data["interactive_setup"]["questions"]}, data
assert "HTTP readiness" not in data["suggested_next_step"]["note"], data
PYTEST
  done
}

test_doctor_default_profile_requires_http_health() {
  local repo="${TMP_ROOT}/doctor-default-http-profile"
  local output="${TMP_ROOT}/doctor-default-http-profile.json"
  local activation
  mkdir -p "${repo}/src/main/java"
  printf 'public class Application { public static void main(String[] args) {} }\n' >"${repo}/src/main/java/Application.java"
  for activation in false true; do
    printf '<project xmlns="http://maven.apache.org/POM/4.0.0"><modelVersion>4.0.0</modelVersion><groupId>example</groupId><artifactId>app</artifactId><version>1</version><profiles><profile><id>web</id><activation><activeByDefault>%s</activeByDefault></activation><dependencies><dependency><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></profile></profiles></project>\n' "${activation}" >"${repo}/pom.xml"
    "${CLI}" --repo "${repo}" init --force >/dev/null
    bash "${ROOT_DIR}/libexec/makevn/backend.sh" doctor --repo "${repo}" --format json >"${output}"
    python3 - "${output}" "${activation}" <<'PYTEST'
import json
import sys
with open(sys.argv[1]) as stream:
    data = json.load(stream)
questions = {item["id"] for item in data["interactive_setup"]["questions"]}
assert data["repository_analysis"]["application_runnable"] == "yes", data
assert ("app_health_url" in questions) == (sys.argv[2] == "true"), data
PYTEST
  done
}

test_doctor_console_main_does_not_require_http_health() {
  local repo="${TMP_ROOT}/doctor-console-main"
  local output="${TMP_ROOT}/doctor-console-main.json"
  mkdir -p "${repo}/src/main/java"
  printf '<project><modelVersion>4.0.0</modelVersion><groupId>example</groupId><artifactId>library</artifactId><version>1</version></project>\n' >"${repo}/pom.xml"
  printf 'public class Console { public static void main(String[] args) { System.out.println("diagnostics"); } }\n' >"${repo}/src/main/java/Console.java"
  "${CLI}" --repo "${repo}" init >/dev/null
  bash "${ROOT_DIR}/libexec/makevn/backend.sh" doctor --repo "${repo}" --format json >"${output}"
  python3 - "${output}" <<'PYTEST'
import json
import sys
with open(sys.argv[1]) as stream:
    data = json.load(stream)
assert data["repository_analysis"]["application_runnable"] == "yes", data
assert "app_health_url" not in {item["id"] for item in data["interactive_setup"]["questions"]}, data
assert "HTTP readiness" not in data["suggested_next_step"]["note"], data
PYTEST
  doctor_health_pty "${repo}" "${output}" '[]'
  assert_not_contains "${output}" 'Health URL ['
  assert_not_contains "${repo}/.makevn/config" 'MAKEVN_APP_HEALTH_URL='
}

test_doctor_does_not_invent_health_check() {
  local repo="${TMP_ROOT}/doctor-no-health"
  local output

  mkdir -p "${repo}/src/main/resources"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sample</artifactId>
  <version>1.0.0</version>
</project>
EOF
  cat > "${repo}/src/main/resources/application.yml" <<'EOF'
server:
  port: 18080
EOF

  output="$(${CLI} --repo "${repo}" doctor)"

  [[ "${output}" == *"Detected app health URL: not detected"* ]] || fail "doctor should not invent an app health URL"
  if [[ -f "${repo}/.makevn/config" ]]; then
    ! grep -q "MAKEVN_APP_HEALTH_URL" "${repo}/.makevn/config" || fail "no app health URL must be invented"
  fi
}

test_doctor_detects_actuator_health_check() {
  local repo="${TMP_ROOT}/doctor-actuator-health"
  local output

  mkdir -p "${repo}/src/main/resources"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sample</artifactId>
  <version>1.0.0</version>
  <dependencies>
    <dependency>
      <groupId>org.springframework.boot</groupId>
      <artifactId>spring-boot-starter-actuator</artifactId>
    </dependency>
  </dependencies>
</project>
EOF
  cat > "${repo}/src/main/resources/application.yml" <<'EOF'
server:
  port: 18080
EOF

  output="$(${CLI} --repo "${repo}" doctor)"

  [[ "${output}" == *"Detected app health URL: http://localhost:18080/actuator/health"* ]] || fail "doctor should detect Actuator health URL"
}

test_doctor_local_containers_prompt_also_prompts_health() {
  local repo="${TMP_ROOT}/doctor-local-containers-health-pty"
  local output_file="${TMP_ROOT}/doctor-local-containers-health-pty.out"

  mkdir -p "${repo}/.github/workflows" "${repo}/src/main/resources"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <dependencies>
    <dependency>
      <groupId>org.testcontainers</groupId>
      <artifactId>testcontainers</artifactId>
    </dependency>
    <dependency>
      <groupId>org.springframework.boot</groupId>
      <artifactId>spring-boot-starter-actuator</artifactId>
    </dependency>
  </dependencies>
</project>
EOF
  cat > "${repo}/src/main/resources/application.yml" <<'EOF'
server:
  port: 18080
EOF
  cat > "${repo}/.github/workflows/integration.yml" <<'EOF'
jobs:
  integration:
    steps:
      - run: mvn -B verify -DskipUTs
EOF

  ${CLI} --repo "${repo}" init >/dev/null

  mkdir -p "${repo}/src/main/java/com/example"
  printf 'public class Application { public static void main(String[] args) {} }\n' >"${repo}/src/main/java/com/example/Application.java"
  doctor_health_pty "${repo}" "${output_file}" '[ ["Enter number [1-2]:", "1"], ["Health URL [", ""] ]'

  assert_contains "${output_file}" "Saved to .makevn/config (MAKEVN_LOCAL_CONTAINERS)."
  assert_contains "${output_file}" "LOCAL_CONTAINERS default: TRUE"
  assert_not_contains "${output_file}" "Setup status: pending"
  assert_not_contains "${output_file}" "interactive setup required:"
  assert_contains "${output_file}" "Health URL ["
  assert_contains "${output_file}" "Saved to .makevn/config (MAKEVN_APP_HEALTH_URL)."
  assert_contains "${repo}/.makevn/config" "http://localhost:18080/actuator/health"
}


test_doctor_missing_health_prompt() {
  local repo="${TMP_ROOT}/doctor-missing-health"
  local output="${TMP_ROOT}/doctor-missing-health.out"
  doctor_health_fixture "${repo}"
  doctor_health_pty "${repo}" "${output}" '[ ["Health URL [", "http://localhost:18080/custom/health"] ]'
  assert_contains "${output}" 'No application health URL detected'
  assert_contains "${output}" 'Suggested URL (not verified): http://localhost:8080/health'
  assert_contains "${output}" 'Saved to .makevn/config (MAKEVN_APP_HEALTH_URL).'
  assert_contains "${repo}/.makevn/config" 'http://localhost:18080/custom/health'
  doctor_health_pty "${repo}" "${output}" '[]'
  assert_not_contains "${output}" 'Health URL ['
  assert_contains "${output}" '(from config)'
}

test_doctor_health_skip_and_noninteractive() {
  local repo="${TMP_ROOT}/doctor-health-skip"
  local output="${TMP_ROOT}/doctor-health-skip.out"
  doctor_health_fixture "${repo}"
  doctor_health_pty "${repo}" "${output}" '[ ["Health URL [", "skip"] ]'
  assert_not_contains "${repo}/.makevn/config" 'MAKEVN_APP_HEALTH_URL='
  assert_contains "${output}" 'karate-all requires this URL'
  "${CLI}" --repo "${repo}" doctor >"${output}" 2>&1
  assert_not_contains "${output}" 'Health URL ['
  assert_contains "${output}" 'MCP doctor_configure'
  bash "${ROOT_DIR}/libexec/makevn/backend.sh" doctor --repo "${repo}" --format json >"${output}"
  python3 -c 'import json,sys; data=json.load(open(sys.argv[1])); assert "MAKEVN_APP_HEALTH_URL" in data["suggested_next_step"]["note"]' "${output}"
  "${CLI}" --repo "${repo}" profile refresh >"${output}" 2>&1
  assert_not_contains "${output}" 'Health URL ['
  assert_not_contains "${repo}/.makevn/config" 'MAKEVN_APP_HEALTH_URL='
}

test_doctor_health_invalid_and_explicit_url() {
  local repo="${TMP_ROOT}/doctor-health-invalid"
  local output="${TMP_ROOT}/doctor-health-invalid.out"
  doctor_health_fixture "${repo}"
  doctor_health_pty "${repo}" "${output}" '[ ["Health URL [", "file:///health"], ["Health URL [", "https://localhost:18080/ready"] ]'
  assert_contains "${output}" 'Invalid health URL'
  assert_contains "${repo}/.makevn/config" 'https://localhost:18080/ready'
}

test_doctor_health_confirms_suggested_default() {
  local repo="${TMP_ROOT}/doctor-health-default"
  local output="${TMP_ROOT}/doctor-health-default.out"
  doctor_health_fixture "${repo}"
  mkdir -p "${repo}/src/main/resources"
  printf 'server.port=18082\nserver.servlet.context-path=/sample\n' >"${repo}/src/main/resources/application.properties"
  doctor_health_pty "${repo}" "${output}" '[ ["Health URL [", ""] ]'
  assert_contains "${output}" 'Suggested URL (not verified): http://localhost:18082/sample/health'
  assert_contains "${repo}/.makevn/config" 'http://localhost:18082/sample/health'
}

test_doctor_health_readline_fallback() {
  local repo="${TMP_ROOT}/doctor-health-readline"
  local output="${TMP_ROOT}/doctor-health-readline.out"
  doctor_health_fixture "${repo}"
  mkdir -p "${repo}/fake-bin"
  printf '#!/usr/bin/env bash\nexit 1\n' >"${repo}/fake-bin/zsh"
  chmod +x "${repo}/fake-bin/zsh"
  PATH="${repo}/fake-bin:${PATH}" doctor_health_pty "${repo}" "${output}" '[ ["Health URL [", "skip"] ]'
  assert_not_contains "${repo}/.makevn/config" 'MAKEVN_APP_HEALTH_URL='
  PATH="${repo}/fake-bin:${PATH}" doctor_health_pty "${repo}" "${output}" '[ ["Health URL [", "http://localhost:18090/ready"] ]'
  assert_contains "${repo}/.makevn/config" 'http://localhost:18090/ready'
}

test_doctor_health_config_roundtrip() (
  source "${ROOT_DIR}/libexec/makevn/common.sh"
  local repo="${TMP_ROOT}/doctor-health-config-roundtrip"
  local url='http://localhost/health?literal=$(false)&quote="value"&slash=\'
  doctor_health_fixture "${repo}"
  makevn_update_config_app_health_url "${repo}" "${url}"
  makevn_update_config_app_health_url "${repo}" "${url}"
  makevn_load_config "${repo}"
  [[ "${MAKEVN_APP_HEALTH_URL}" == "${url}" ]] || fail 'health URL must survive safe config persistence'
)

test_doctor_env_health_url_overrides_config() (
  source "${ROOT_DIR}/libexec/makevn/common.sh"
  local repo="${TMP_ROOT}/doctor-health-env-override"
  doctor_health_fixture "${repo}"
  makevn_update_config_app_health_url "${repo}" 'http://localhost:18080/from-config/health'
  export MAKEVN_APP_HEALTH_URL='http://localhost:18080/from-env/health'
  makevn_load_config "${repo}"
  makevn_load_config "${repo}"
  [[ "${MAKEVN_APP_HEALTH_URL}" == 'http://localhost:18080/from-env/health' ]] || fail 'exported MAKEVN_APP_HEALTH_URL must outrank .makevn/config'
  unset MAKEVN_APP_HEALTH_URL
  makevn_load_config "${repo}"
  [[ "${MAKEVN_APP_HEALTH_URL}" == 'http://localhost:18080/from-config/health' ]] || fail 'config value must survive without the exported override'
)

test_init_returns_post_write_doctor_snapshot() {
  local repo="${TMP_ROOT}/doctor-after-init"
  local snapshot="${TMP_ROOT}/doctor-after-init.json"
  local doctor_snapshot="${TMP_ROOT}/doctor-after-init-reference.json"
  doctor_health_fixture "${repo}"
  mkdir -p "${repo}/fake-bin"
  printf '#!/usr/bin/env bash\nexit 1\n' >"${repo}/fake-bin/mvnd"
  chmod +x "${repo}/fake-bin/mvnd"
  printf 'maven system\n' >"${repo}/.tool-versions"
  local PATH="${repo}/fake-bin:${PATH}"
  rm -f "${repo}/.makevn/impact.json"

  MAKEVN_MCP_DOCTOR_METADATA_OUT="${snapshot}" "${CLI}" --repo "${repo}" --compact init --force >/dev/null
  [[ -s "${repo}/.makevn/impact.json" ]] || fail 'initialization must generate impact state'
  MAKEVN_MCP_INSPECTION=1 MAKEVN_MCP_DOCTOR_METADATA_OUT="${doctor_snapshot}" \
    "${CLI}" --repo "${repo}" --compact doctor >/dev/null
  python3 - "${snapshot}" "${repo}" "${doctor_snapshot}" <<'PYTHON'
import json
from pathlib import Path
import sys

snapshot = json.loads(Path(sys.argv[1]).read_text())
analysis = snapshot["repository_analysis"]
assert Path(analysis["repo_root"]).resolve() == Path(sys.argv[2]).resolve()
assert analysis["current_makevn_status"] == "initialized"
setup = snapshot["interactive_setup"]
assert setup["required"] and setup["setupToken"]
ids = {question["id"] for question in setup["questions"]}
assert "app_health_url" in ids and "use_mvnd" not in ids
reference = json.loads(Path(sys.argv[3]).read_text())["interactive_setup"]
assert setup["questions"] == reference["questions"]
assert setup["setupToken"] == reference["setupToken"]
PYTHON
  : > "${snapshot}"
  MAKEVN_MCP_DOCTOR_METADATA_OUT="${snapshot}" "${CLI}" --repo "${repo}" --compact init --force --dry-run >/dev/null
  [[ ! -s "${snapshot}" ]] || fail 'dry-run initialization published a doctor snapshot'
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  set -euo pipefail
  ROOT_DIR="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
  CLI="${ROOT_DIR}/bin/makevn"
  source "${ROOT_DIR}/libexec/makevn/common.sh"
  TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/makevn-doctor-health.XXXXXX")"
  trap 'rm -rf "${TMP_ROOT}"' EXIT
  fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }
  assert_contains() { grep -Fq -- "$2" "$1" || fail "missing $2 in $1"; }
  assert_not_contains() { ! grep -Fq -- "$2" "$1" || fail "unexpected $2 in $1"; }
  test_doctor_default_profile_requires_http_health
  test_doctor_managed_and_test_dependencies_do_not_require_http_health
  test_doctor_http_server_signals
  test_doctor_http_signal_guards
  test_doctor_detects_framework_namespace_context_path
  test_doctor_console_main_does_not_require_http_health
  test_doctor_does_not_invent_health_check
  test_doctor_detects_actuator_health_check
  test_doctor_missing_health_prompt
  test_doctor_health_skip_and_noninteractive
  test_doctor_health_invalid_and_explicit_url
  test_doctor_health_confirms_suggested_default
  test_doctor_health_readline_fallback
  test_doctor_health_config_roundtrip
  test_doctor_env_health_url_overrides_config
  test_init_returns_post_write_doctor_snapshot
  test_doctor_local_containers_prompt_also_prompts_health
  printf 'Doctor health prompt tests passed\n'
fi
