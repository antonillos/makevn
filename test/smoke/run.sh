#!/usr/bin/env bash
set -Eeuo pipefail
trap 'printf "FAIL: smoke command at line %s: %s\n" "$LINENO" "$BASH_COMMAND" >&2' ERR

ROOT_DIR="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CLI="${ROOT_DIR}/bin/makevn"
BACKEND="${ROOT_DIR}/libexec/makevn/backend.sh"
TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/makevn-smoke.XXXXXX")"

cleanup() {
  [[ "${MAKEVN_KEEP_SMOKE_TMP:-}" != "1" ]] || return 0
  rm -rf "${TMP_ROOT}"
}
trap cleanup EXIT

fail() {
  printf 'FAIL: %s\n' "$*" >&2
  exit 1
}

assert_file_exists() {
  [[ -f "$1" ]] || fail "expected file to exist: $1"
}

assert_dir_exists() {
  [[ -d "$1" ]] || fail "expected directory to exist: $1"
}

assert_not_exists() {
  [[ ! -e "$1" ]] || fail "expected path to be absent: $1"
}

assert_contains() {
  local path="$1"
  local text="$2"
  grep -Fq -- "${text}" "${path}" || fail "expected ${path} to contain: ${text}"
}

assert_not_contains() {
  local path="$1"
  local text="$2"
  if grep -Fq -- "${text}" "${path}"; then
    fail "expected ${path} not to contain: ${text}"
  fi
}

assert_matches() {
  local path="$1"
  local pattern="$2"
  grep -Eq "${pattern}" "${path}" || fail "expected ${path} to match regex: ${pattern}"
}

make_test_jar_with_manifest() {
  local jar_file="$1"
  local main_class="$2"
  local start_class="${3:-}"
  local tmp_dir="${TMP_ROOT}/jar.$RANDOM.$$"

  mkdir -p "${tmp_dir}/META-INF"
  {
    printf 'Manifest-Version: 1.0\r\n'
    if [[ -n "${main_class}" ]]; then
      printf 'Main-Class: %s\r\n' "${main_class}"
    fi
    if [[ -n "${start_class}" ]]; then
      printf 'Start-Class: %s\r\n' "${start_class}"
    fi
    printf '\r\n'
  } > "${tmp_dir}/META-INF/MANIFEST.MF"
  (cd "${tmp_dir}" && zip -qr "${jar_file}" META-INF)
  rm -rf "${tmp_dir}"
}

run_makevn_pty_interrupt() {
  local mode="$1"
  local repo="$2"
  local output_file="$3"

  python3 - "${mode}" "${repo}" "${output_file}" "${ROOT_DIR}" <<'PY'
import os
import pty
import select
import signal
import sys
import time

mode, repo, output_file, root_dir = sys.argv[1:5]
cmd = [os.path.join(root_dir, 'bin', 'makevn'), '--repo', repo, 'build']

pid, fd = pty.fork()
if pid == 0:
    os.execv(cmd[0], cmd)

output = bytearray()
status = None
sent_first_esc = False
sent_second_esc = False
start = time.time()

while True:
    readable, _, _ = select.select([fd], [], [], 0.1)
    if fd in readable:
        try:
            chunk = os.read(fd, 4096)
        except OSError:
            break
        if not chunk:
            break
        output.extend(chunk)

    elapsed = time.time() - start
    if mode == 'double-esc':
        if elapsed > 0.5 and not sent_first_esc:
            os.write(fd, b'\x1b')
            sent_first_esc = True
        if elapsed > 1.0 and not sent_second_esc:
            os.write(fd, b'\x1b')
            sent_second_esc = True
    elif mode == 'ctrl-c' and elapsed > 1.0:
        os.kill(pid, signal.SIGINT)
        mode = 'ctrl-c-sent'

    try:
        waited = os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        break
    if waited != (0, 0):
        status = waited[1]
        break

if status is None:
    status = os.waitpid(pid, 0)[1]

while True:
    try:
        chunk = os.read(fd, 4096)
        if not chunk:
            break
        output.extend(chunk)
    except OSError:
        break

with open(output_file, 'wb') as fh:
    fh.write(output)

raise SystemExit(os.waitstatus_to_exitcode(status))
PY
}

run_makevn_pty_command() {
  local cli="$1"
  local repo="$2"
  local command="$3"
  local output_file="$4"

  python3 - "${cli}" "${repo}" "${command}" "${output_file}" <<'PY'
import os
import pty
import select
import sys

cli, repo, command, output_file = sys.argv[1:5]
cmd = [cli, '--repo', repo, command]

pid, fd = pty.fork()
if pid == 0:
    os.execv(cmd[0], cmd)

output = bytearray()
status = None

while True:
    readable, _, _ = select.select([fd], [], [], 0.1)
    if fd in readable:
        try:
            chunk = os.read(fd, 4096)
        except OSError:
            break
        if not chunk:
            break
        output.extend(chunk)

    try:
        waited = os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        break
    if waited != (0, 0):
        status = waited[1]
        break

if status is None:
    status = os.waitpid(pid, 0)[1]

while True:
    try:
        chunk = os.read(fd, 4096)
        if not chunk:
            break
        output.extend(chunk)
    except OSError:
        break

with open(output_file, 'wb') as fh:
    fh.write(output)

raise SystemExit(os.waitstatus_to_exitcode(status))
PY
}

run_pty_command() {
  local output_file="$1"
  shift

  python3 - "${output_file}" "$@" <<'PY'
import os
import pty
import select
import sys

output_file = sys.argv[1]
cmd = sys.argv[2:]

pid, fd = pty.fork()
if pid == 0:
    os.execvp(cmd[0], cmd)

output = bytearray()
status = None
while True:
    readable, _, _ = select.select([fd], [], [], 0.1)
    if fd in readable:
        try:
            chunk = os.read(fd, 4096)
        except OSError:
            break
        if not chunk:
            break
        output.extend(chunk)

    try:
        waited = os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        break
    if waited != (0, 0):
        status = waited[1]
        break

if status is None:
    status = os.waitpid(pid, 0)[1]

with open(output_file, 'wb') as fh:
    fh.write(output)

raise SystemExit(os.waitstatus_to_exitcode(status))
PY
}

run_makevn_pty_run_app_tail_interrupt() {
  local cli="$1"
  local repo="$2"
  local output_file="$3"

  python3 - "${cli}" "${repo}" "${output_file}" <<'PY'
import os
import pty
import select
import signal
import sys
import time

cli, repo, output_file = sys.argv[1:4]
cmd = [cli, '--repo', repo, 'run-app', '--tail']

pid, fd = pty.fork()
if pid == 0:
    os.execv(cmd[0], cmd)

output = bytearray()
status = None
sent_interrupt = False
start = time.time()

while True:
    readable, _, _ = select.select([fd], [], [], 0.1)
    if fd in readable:
        try:
            chunk = os.read(fd, 4096)
        except OSError:
            break
        if not chunk:
            break
        output.extend(chunk)

    if b'fake app log line' in output and not sent_interrupt:
        os.kill(pid, signal.SIGINT)
        sent_interrupt = True

    if time.time() - start > 8 and not sent_interrupt:
        os.kill(pid, signal.SIGINT)
        sent_interrupt = True

    try:
        waited = os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        break
    if waited != (0, 0):
        status = waited[1]
        break

if status is None:
    status = os.waitpid(pid, 0)[1]

while True:
    try:
        chunk = os.read(fd, 4096)
        if not chunk:
            break
        output.extend(chunk)
    except OSError:
        break

with open(output_file, 'wb') as fh:
    fh.write(output)

raise SystemExit(os.waitstatus_to_exitcode(status))
PY
}

detect_java_home() {
  local java_home=""
  if [[ -n "${JAVA_HOME:-}" && -x "${JAVA_HOME}/bin/java" ]]; then
    printf '%s\n' "${JAVA_HOME}"
    return 0
  fi
  if command -v java >/dev/null 2>&1; then
    java_home="$(java -XshowSettings:properties -version 2>&1 | awk -F'= ' '/^[[:space:]]*java.home = / { print $2; exit }')"
    if [[ -n "${java_home}" && -x "${java_home}/bin/java" ]]; then
      printf '%s\n' "${java_home}"
      return 0
    fi
  fi
  fail "could not detect a usable JAVA_HOME for smoke tests"
}

test_doctor_unsupported() {
  local repo="${TMP_ROOT}/unsupported"
  mkdir -p "${repo}"
  local output
  output="$(${CLI} --repo "${repo}" doctor)"
  [[ "${output}" == *"Repository support status: unsupported"* ]] || fail "doctor should report unsupported on non-Maven repo"
  [[ "${output}" == *"Current makevn status: not initialized"* ]] || fail "doctor should report not initialized on non-Maven repo"
}

test_backend_doctor_json() {
  local repo="${TMP_ROOT}/doctor-json"
  local output_file="${TMP_ROOT}/doctor-json.out"

  mkdir -p "${repo}"
  bash "${BACKEND}" doctor --repo "${repo}" --format json > "${output_file}"

  python3 - "${output_file}" "${repo}" <<'PY'
import json
import sys

output_file, repo = sys.argv[1:3]
with open(output_file, 'r', encoding='utf-8') as fh:
    data = json.load(fh)

assert data['version'] == 1, data
assert data['command'] == 'doctor', data
assert data['repository_analysis']['repo_root'] == repo, data
assert data['repository_analysis']['repository_support_status'] == 'unsupported', data
assert data['repository_analysis']['current_makevn_status'] == 'not initialized', data
assert data['repository_analysis']['checkstyle_available'] == 'no', data
assert 'make_integration_status' not in data['repository_analysis'], data
assert data['suggested_next_step']['next'] == '', data
assert data['suggested_next_step']['optional'] == '', data
assert data['suggested_next_step']['note'] == 'no automatic recommendation: Maven repository signals were not detected', data
PY
}

test_doctor_detects_checkstyle_capability() {
  local repo="${TMP_ROOT}/doctor-checkstyle"
  local json_file="${TMP_ROOT}/doctor-checkstyle.json"
  local output=""

  mkdir -p "${repo}"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>checkstyle-sample</artifactId>
  <version>1.0.0</version>
  <build>
    <plugins>
      <plugin>
        <artifactId>maven-checkstyle-plugin</artifactId>
      </plugin>
    </plugins>
  </build>
</project>
EOF

  bash "${BACKEND}" doctor --repo "${repo}" --format json > "${json_file}"
  python3 - "${json_file}" <<'PY'
import json
import sys

with open(sys.argv[1], 'r', encoding='utf-8') as fh:
    data = json.load(fh)
assert data['repository_analysis']['checkstyle_available'] == 'yes', data
PY

  output="$("${CLI}" --repo "${repo}" doctor --compact)"
  [[ "${output}" == *"Checkstyle support: yes"* ]] || fail "compact doctor should report detected Checkstyle support"
}

test_doctor_counts_custom_jacoco_xml_path() {
  local repo="${TMP_ROOT}/doctor-custom-jacoco"
  local output=""

  mkdir -p "${repo}/target/coverage"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf '<report/>\n' > "${repo}/target/coverage/jacoco.xml"

  output="$(${CLI} --repo "${repo}" doctor)"
  [[ "${output}" == *"JaCoCo XML reports: 1"* ]] || fail "doctor should count custom target/**/jacoco.xml reports"
}

test_doctor_resolves_java_version_from_pom() {
  local repo="${TMP_ROOT}/doctor-pom-java-version"
  local fake_java_home="${repo}/fake-java-home"
  local output

  mkdir -p "${repo}" "${fake_java_home}/bin"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sample</artifactId>
  <version>1.0.0</version>
  <properties>
    <maven.compiler.source>21</maven.compiler.source>
    <maven.compiler.target>21</maven.compiler.target>
  </properties>
</project>
EOF
  cat > "${fake_java_home}/bin/java" <<'EOF'
#!/usr/bin/env bash
printf 'openjdk version "21.0.1" 2024-01-01\n' >&2
EOF
  chmod +x "${fake_java_home}/bin/java"

  output="$(JAVA_HOME="${fake_java_home}" ${CLI} --repo "${repo}" doctor)"

  [[ "${output}" == *"Code .tool-versions: unresolved"* ]] || fail "doctor should report missing .tool-versions"
  [[ "${output}" == *"Code Java version: 21"* ]] || fail "doctor should detect Java version from pom.xml"
  [[ "${output}" == *"Application runnable: no"* ]] || fail "doctor should report non-runnable library project"
  [[ "${output}" == *"Resolved code JAVA_HOME: ${fake_java_home}"* ]] || fail "doctor should resolve code JAVA_HOME from pom.xml Java version"

  ${CLI} --repo "${repo}" init >/dev/null
  assert_contains "${repo}/.makevn/profile.env" "MAKEVN_PROFILE_CODE_JAVA_VERSION=21"
}

test_doctor_resolves_java_version_from_pom_property_reference() {
  local repo="${TMP_ROOT}/doctor-pom-java-property-reference"
  local fake_java_home="${repo}/fake-java-home"
  local output

  mkdir -p "${repo}" "${fake_java_home}/bin"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sample</artifactId>
  <version>1.0.0</version>
  <properties>
    <project.java.version>1.8</project.java.version>
    <maven.compiler.release>${project.java.version}</maven.compiler.release>
  </properties>
</project>
EOF
  cat > "${fake_java_home}/bin/java" <<'EOF'
#!/usr/bin/env bash
printf 'openjdk version "1.8.0_402" 2024-01-01\n' >&2
EOF
  chmod +x "${fake_java_home}/bin/java"

  output="$(JAVA_HOME="${fake_java_home}" ${CLI} --repo "${repo}" doctor)"

  [[ "${output}" == *"Code Java version: 8"* ]] || fail "doctor should resolve Java version property references from pom.xml"
  [[ "${output}" == *"Resolved code JAVA_HOME: ${fake_java_home}"* ]] || fail "doctor should resolve code JAVA_HOME from referenced pom.xml Java version"
}

test_doctor_resolves_java_version_from_compiler_plugin_source() {
  local repo="${TMP_ROOT}/doctor-pom-compiler-plugin-source"
  local fake_java_home="${repo}/fake-java-home"
  local output

  mkdir -p "${repo}" "${fake_java_home}/bin"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sample</artifactId>
  <version>1.0.0</version>
  <build>
    <plugins>
      <plugin>
        <artifactId>maven-compiler-plugin</artifactId>
        <configuration>
          <source>1.8</source>
          <target>1.8</target>
        </configuration>
      </plugin>
    </plugins>
  </build>
</project>
EOF
  cat > "${fake_java_home}/bin/java" <<'EOF'
#!/usr/bin/env bash
printf 'openjdk version "1.8.0_402" 2024-01-01\n' >&2
EOF
  chmod +x "${fake_java_home}/bin/java"

  output="$(JAVA_HOME="${fake_java_home}" ${CLI} --repo "${repo}" doctor)"

  [[ "${output}" == *"Code Java version: 8"* ]] || fail "doctor should resolve Java version from maven-compiler-plugin source/target"
}

test_doctor_compose_prompt_does_not_chain_local_containers_prompt() {
  local repo="${TMP_ROOT}/doctor-compose-local-containers-pty"
  local output_file="${TMP_ROOT}/doctor-compose-local-containers-pty.out"

  mkdir -p "${repo}/.github/workflows" "${repo}/compose-a" "${repo}/compose-b"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <dependencies>
    <dependency>
      <groupId>org.testcontainers</groupId>
      <artifactId>testcontainers</artifactId>
    </dependency>
  </dependencies>
</project>
EOF
  cat > "${repo}/.github/workflows/integration.yml" <<'EOF'
jobs:
  integration:
    steps:
      - run: mvn -B verify -DskipUTs
EOF
  printf 'services: {}\n' > "${repo}/compose-a/docker-compose.yml"
  printf 'services: {}\n' > "${repo}/compose-b/docker-compose.yml"

  ${CLI} --repo "${repo}" init >/dev/null

  python3 - "${CLI}" "${repo}" "${output_file}" <<'PY'
import os
import pty
import select
import signal
import sys
import time

cli, repo, output_file = sys.argv[1:4]
cmd = [cli, '--repo', repo, 'doctor']

pid, fd = pty.fork()
if pid == 0:
    os.execv(cmd[0], cmd)

output = bytearray()
sent_choice = False
status = None
start = time.time()

while True:
    readable, _, _ = select.select([fd], [], [], 0.1)
    if fd in readable:
        try:
            chunk = os.read(fd, 4096)
        except OSError:
            break
        if not chunk:
            break
        output.extend(chunk)
        if not sent_choice and b'Enter number [0-2] or p:' in output:
            os.write(fd, b'1\n')
            sent_choice = True

    try:
        waited = os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        break
    if waited != (0, 0):
        status = waited[1]
        break
    # JDK discovery can exceed five seconds on shared CI runners.
    if time.time() - start > 30:
        os.kill(pid, signal.SIGTERM)
        time.sleep(0.2)
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        status = 124 << 8
        break

if status is None:
    status = os.waitpid(pid, 0)[1]

with open(output_file, 'wb') as fh:
    fh.write(output)

raise SystemExit(os.waitstatus_to_exitcode(status))
PY

  assert_contains "${output_file}" "Saved to .makevn/config (MAKEVN_COMPOSE_FILE)."
  assert_contains "${output_file}" "Docker compose file:"
  assert_contains "${output_file}" "docker-compose.yml"
  assert_not_contains "${output_file}" "Use LOCAL_CONTAINERS=TRUE by default"
}

test_doctor_shows_progress_in_tty() {
  local repo="${TMP_ROOT}/doctor-progress"
  local output_file="${TMP_ROOT}/doctor-progress.out"

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  mkdir -p "${repo}/.makevn"
  cat > "${repo}/.makevn/config" <<'EOF'
MAKEVN_MIN_COVERAGE_THRESHOLD="70"
MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD="70"
EOF

  python3 - "${CLI}" "${repo}" "${output_file}" <<'PY'
import os
import pty
import select
import sys

cli, repo, output_file = sys.argv[1:4]
cmd = [cli, '--repo', repo, 'doctor']

pid, fd = pty.fork()
if pid == 0:
    os.execv(cmd[0], cmd)

output = bytearray()
status = None
while True:
    readable, _, _ = select.select([fd], [], [], 0.1)
    if fd in readable:
        try:
            chunk = os.read(fd, 4096)
        except OSError:
            break
        if not chunk:
            break
        output.extend(chunk)

    try:
        waited = os.waitpid(pid, os.WNOHANG)
    except ChildProcessError:
        break
    if waited != (0, 0):
        status = waited[1]
        break

if status is None:
    status = os.waitpid(pid, 0)[1]

with open(output_file, 'wb') as fh:
    fh.write(output)

raise SystemExit(os.waitstatus_to_exitcode(status))
PY

  assert_contains "${output_file}" "Inspecting repository layout"
  assert_contains "${output_file}" "Scanning workflow and Maven signals"
  assert_contains "${output_file}" "Resolving Java homes"
}

test_doctor_reports_compatible_newer_java_homes() {
  local repo="${TMP_ROOT}/doctor-compatible-java"
  local fake_home_root="${TMP_ROOT}/fake-home"
  local java17_home="${fake_home_root}/.sdkman/candidates/java/17.0.9-tem"
  local java21_home="${fake_home_root}/.sdkman/candidates/java/21.0.3-tem"
  local output

  mkdir -p "${repo}" "${java17_home}/bin" "${java21_home}/bin"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sample</artifactId>
  <version>1.0.0</version>
  <properties>
    <maven.compiler.source>6</maven.compiler.source>
    <maven.compiler.target>6</maven.compiler.target>
  </properties>
</project>
EOF
  cat > "${java17_home}/bin/java" <<'EOF'
#!/usr/bin/env bash
printf 'openjdk version "17.0.9" 2024-01-01\n' >&2
EOF
  cat > "${java21_home}/bin/java" <<'EOF'
#!/usr/bin/env bash
printf 'openjdk version "21.0.3" 2024-01-01\n' >&2
EOF
  chmod +x "${java17_home}/bin/java" "${java21_home}/bin/java"

  output="$(JAVA_HOME= MAKEVN_JDK_CANDIDATE_BASES="${fake_home_root}/.sdkman/candidates/java" HOME="${fake_home_root}" ${CLI} --repo "${repo}" doctor)"

  [[ "${output}" == *"Code Java version: 6"* ]] || fail "doctor should detect the requested Java version from pom.xml"
  [[ "${output}" == *"Setup status: pending"* ]] || fail "doctor should ask the user to choose between compatible JDKs"
  [[ "${output}" == *"Resolved code JAVA_HOME: unresolved"* ]] || fail "doctor must not silently select a compatible JDK"
}

test_doctor_reports_compatible_newer_tool_versions_java_home() {
  local repo="${TMP_ROOT}/doctor-compatible-tool-versions-java"
  local fake_home_root="${TMP_ROOT}/fake-doctor-tool-versions-home"
  local java21_home="${fake_home_root}/.sdkman/candidates/java/21.0.3-tem"
  local output=""

  mkdir -p "${repo}" "${java21_home}/bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'ivm-java zulu-17.0.9\n' > "${repo}/.tool-versions"
  cat > "${java21_home}/bin/java" <<'EOF'
#!/usr/bin/env bash
printf 'openjdk version "21.0.3" 2024-01-01\n' >&2
EOF
  chmod +x "${java21_home}/bin/java"

  output="$(JAVA_HOME= MAKEVN_JDK_CANDIDATE_BASES="${fake_home_root}/.sdkman/candidates/java" HOME="${fake_home_root}" ${CLI} --repo "${repo}" doctor)"

  [[ "${output}" == *"Resolved code JAVA_HOME: ${java21_home}"* ]] || fail "doctor should resolve to the compatible newer .tool-versions JDK"
  [[ "${output}" == *"Compatible code JAVA_HOMEs: ${java21_home}"* ]] || fail "doctor should list compatible newer .tool-versions JDKs"
  [[ "${output}" == *"Code JDK recommendation: No exact JDK 17 detected from .tool-versions; using compatible newer JDK ${java21_home}"* ]] || fail "doctor should explain the compatible .tool-versions JDK fallback"
  [[ "${output}" == *"MAKEVN_CODE_JAVA_HOME=\"${java21_home}\""* ]] || fail "doctor should suggest pinning the compatible JDK"
}

test_run_app_bg_disabled_without_executable_app() {
  local repo="${TMP_ROOT}/run-app-bg-disabled-library"
  local java_home="${repo}/fake-java-home"
  local output=""

  mkdir -p "${repo}/code/boot/target" "${repo}/fake-java-home/bin"
  cat > "${repo}/code/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>library</artifactId>
  <version>1.0.0</version>
</project>
EOF
  printf 'fake jar\n' > "${repo}/code/boot/target/library.jar"
  cat > "${repo}/fake-java-home/bin/java" <<'EOF'
#!/usr/bin/env bash
printf 'openjdk version "21.0.1" 2024-01-01\n' >&2
EOF
  chmod +x "${repo}/fake-java-home/bin/java"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME="${java_home}"
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  output="$(${CLI} --repo "${repo}" run-app-bg 2>&1 || true)"

  [[ "${output}" == *"run-app is disabled: no executable application was detected"* ]] || fail "run-app-bg should be disabled for library projects"
}

test_standalone_mode() {
  local repo="${TMP_ROOT}/standalone"
  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  ${CLI} --repo "${repo}" init >/dev/null
  assert_dir_exists "${repo}/.makevn"
  assert_file_exists "${repo}/.makevn/config"
  assert_contains "${repo}/.makevn/config" 'MAKEVN_FORMAT_CHECK_GOAL=""'
  assert_contains "${repo}/.makevn/config" 'MAKEVN_FORMAT_APPLY_GOAL=""'
  assert_contains "${repo}/.makevn/config" 'MAKEVN_CHECKSTYLE_GOAL=""'
  assert_file_exists "${repo}/.makevn/profile.env"
  assert_dir_exists "${repo}/.makevn/logs"
  assert_not_exists "${repo}/Makefile"
  ${CLI} --repo "${repo}" uninstall >/dev/null
  assert_not_exists "${repo}/.makevn"
}

test_strict_commands_require_git_root() {
  local repo="${TMP_ROOT}/require-git-root"
  local subdir="${repo}/module-a"
  local doctor_output=""
  local init_output=""

  mkdir -p "${subdir}"
  printf '<project/>\n' > "${repo}/pom.xml"
  git init --initial-branch=main "${repo}" >/dev/null

  doctor_output="$(${CLI} --repo "${subdir}" doctor 2>&1 || true)"
  [[ "${doctor_output}" == *"makevn doctor must be run from the Git repository root"* ]] \
    || fail "doctor should reject running from a Git subdirectory"
  [[ "${doctor_output}" == *"received: "*"/module-a"* ]] \
    || fail "doctor rejection should include the received subdirectory"

  init_output="$(${CLI} --repo "${subdir}" init 2>&1 || true)"
  [[ "${init_output}" == *"makevn init must be run from the Git repository root"* ]] \
    || fail "init should reject running from a Git subdirectory"
  assert_not_exists "${subdir}/.makevn"

  ${CLI} --repo "${repo}" doctor >/dev/null
  ${CLI} --repo "${repo}" init >/dev/null
  assert_dir_exists "${repo}/.makevn"
  assert_not_exists "${subdir}/.makevn"

  ${CLI} --repo "${repo}" uninstall >/dev/null
  assert_not_exists "${repo}/.makevn"
}

test_profile_refresh_runs_from_git_root() {
  local repo="${TMP_ROOT}/profile-refresh-from-subdir"
  local subdir="${repo}/module-a"

  mkdir -p "${subdir}"
  printf '<project/>\n' > "${repo}/pom.xml"
  git init --initial-branch=main "${repo}" >/dev/null

  ${CLI} --repo "${repo}" init >/dev/null
  rm -f "${repo}/.makevn/profile.env"

  ${CLI} --repo "${subdir}" profile refresh >/dev/null

  assert_file_exists "${repo}/.makevn/profile.env"
  assert_not_exists "${subdir}/.makevn"

  ${CLI} --repo "${repo}" uninstall >/dev/null
  assert_not_exists "${repo}/.makevn"
}

test_init_force_preserves_config() {
  local repo="${TMP_ROOT}/init-force-preserves-config"

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<'EOF'
# makevn local configuration
MAKEVN_JAVA_HOME=""
MAKEVN_CODE_JAVA_HOME="/custom/java"
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
MAKEVN_FORMAT_CHECK_GOAL=""
MAKEVN_FORMAT_APPLY_GOAL=""
MAKEVN_CHECKSTYLE_GOAL=""
MAKEVN_COVERAGE_PROP_FLAGS="-Djacoco.skip=false"
MAKEVN_MIN_COVERAGE_THRESHOLD="70"
MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD="70"
MAKEVN_COMPOSE_FILE=""
MAKEVN_E2E_COMPOSE_FILE=""
EOF

  ${CLI} --repo "${repo}" init --force >/dev/null

  assert_contains "${repo}/.makevn/config" 'MAKEVN_CODE_JAVA_HOME="/custom/java"'
  assert_contains "${repo}/.makevn/config" 'MAKEVN_MIN_COVERAGE_THRESHOLD="70"'
  assert_contains "${repo}/.makevn/config" 'MAKEVN_MIN_COVERAGE_CHANGES_THRESHOLD="70"'
}

test_format_requires_configured_formatter() {
  local repo="${TMP_ROOT}/format-unconfigured"
  local output_file="${TMP_ROOT}/format-unconfigured.out"

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  ${CLI} --repo "${repo}" init >/dev/null

  if ${CLI} --repo "${repo}" format --apply >"${output_file}" 2>&1; then
    fail "format should fail when no formatter plugin or explicit goal is configured"
  fi

  assert_contains "${output_file}" "No formatting plugin configured for this Maven project"
}

test_checkstyle_requires_configured_plugin() {
  local repo="${TMP_ROOT}/checkstyle-unconfigured"
  local output_file="${TMP_ROOT}/checkstyle-unconfigured.out"

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  ${CLI} --repo "${repo}" init >/dev/null

  if ${CLI} --repo "${repo}" checkstyle >"${output_file}" 2>&1; then
    fail "checkstyle should fail when no Checkstyle plugin or explicit goal is configured"
  fi

  assert_contains "${output_file}" "No Checkstyle plugin configured for this Maven project"
}

test_installer() {
  local prefix="${TMP_ROOT}/install-prefix"
  PREFIX="${prefix}" "${ROOT_DIR}/install.sh" --no-build >/dev/null
  assert_file_exists "${prefix}/bin/makevn"
  assert_file_exists "${prefix}/bin/makevn-mcp"
  assert_file_exists "${prefix}/libexec/makevn/jdk/manager.sh"
  assert_file_exists "${prefix}/libexec/makevn/docker/ps.sh"
  assert_file_exists "${prefix}/libexec/makevn/coverage/changes.sh"
  assert_file_exists "${prefix}/libexec/makevn/crap/report.py"
  assert_file_exists "${prefix}/libexec/makevn/crap/jacoco_html.py"
  assert_file_exists "${prefix}/libexec/makevn/compat/verify_changes.sh"
  assert_not_exists "${prefix}/share/makevn/makevn.mk"
  for skill in makevn makevn-test makevn-docker makevn-karate makevn-quality makevn-product-test; do
    assert_file_exists "${prefix}/share/makevn/skills/${skill}/SKILL.md"
  done
  for skill in makevn makevn-test makevn-docker makevn-karate makevn-quality; do
    assert_file_exists "${prefix}/share/makevn/skills/${skill}/references/workflows.md"
  done
  assert_file_exists "${prefix}/share/makevn/skills/makevn-product-test/references/report.md"
  "${prefix}/bin/makevn" --help >/dev/null
}

test_runtime_archive_includes_crap_reporter() {
  local dist_dir="${TMP_ROOT}/runtime-archive"
  local archive="${dist_dir}/makevn-v0.0.0-smoke.tar.gz"
  local bin_dir="${dist_dir}/bin-source"

  mkdir -p "${bin_dir}"
  printf '#!/usr/bin/env bash\nexit 0\n' > "${bin_dir}/makevn"
  printf '#!/usr/bin/env bash\nexit 0\n' > "${bin_dir}/makevn-mcp"
  chmod +x "${bin_dir}/makevn" "${bin_dir}/makevn-mcp"

  MAKEVN_BIN_DIR="${bin_dir}" bash "${ROOT_DIR}/packaging/release/build-runtime-archive.sh" \
    v0.0.0 smoke "${dist_dir}" >/dev/null
  tar -tzf "${archive}" | grep -Fx 'makevn-0.0.0-smoke/libexec/makevn/crap/report.py' >/dev/null \
    || fail "runtime archive should include CRAP reporter"
  tar -tzf "${archive}" | grep -Fx 'makevn-0.0.0-smoke/libexec/makevn/crap/jacoco_html.py' >/dev/null \
    || fail "runtime archive should include the JaCoCo HTML adapter"
  for skill in makevn makevn-test makevn-docker makevn-karate makevn-quality makevn-product-test; do
    tar -tzf "${archive}" | grep -Fx "makevn-0.0.0-smoke/share/makevn/skills/${skill}/SKILL.md" >/dev/null \
      || fail "runtime archive should include ${skill}"
  done
  if tar -tzf "${archive}" | grep -Fx 'makevn-0.0.0-smoke/share/makevn/makevn.mk' >/dev/null; then
    fail "runtime archive must not ship retired Make templates"
  fi
}

test_mcp_tool_listing() {
  local prefix="${TMP_ROOT}/mcp-install-prefix"
  local output_file="${TMP_ROOT}/mcp-tools.jsonl"

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0
  [[ -x "${ROOT_DIR}/target/release/makevn-mcp" ]] || return 0

  PREFIX="${prefix}" "${ROOT_DIR}/install.sh" --no-build >/dev/null

  printf '%s\n%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"0"}}}' \
    '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' \
    | "${prefix}/bin/makevn-mcp" > "${output_file}"

  assert_contains "${output_file}" '"name":"docker_up"'
  assert_contains "${output_file}" '"name":"docker_reset"'
  assert_contains "${output_file}" '"name":"karate_docker_reset"'
  assert_contains "${output_file}" '"name":"docker_ps_required"'
  assert_not_contains "${output_file}" '"name":"make_install"'
  assert_not_contains "${output_file}" '"name":"make_uninstall"'
  assert_contains "${output_file}" '"name":"verify_ut_coverage"'
  assert_contains "${output_file}" '"name":"verify_changes_preview"'
  assert_contains "${output_file}" '"name":"jdk_list"'
  python3 -m unittest discover -s "${ROOT_DIR}/test/smoke" -p doctor_setup_test.py
  python3 "${ROOT_DIR}/test/smoke/doctor_configure_mcp_test.py" "${prefix}/bin/makevn-mcp"
      python3 "${ROOT_DIR}/test/smoke/compose_ports_mcp_test.py" "${prefix}/bin/makevn-mcp"
  python3 "${ROOT_DIR}/test/smoke/doctor_mcp_test.py" "${prefix}/bin/makevn-mcp"
  python3 "${ROOT_DIR}/test/smoke/docker_logs_test.py" "${prefix}/bin/makevn" "${prefix}/bin/makevn-mcp"
  python3 "${ROOT_DIR}/test/smoke/docker_lifecycle_test.py" "${prefix}/bin/makevn" "${prefix}/bin/makevn-mcp"
  MAKEVN_RUST_RUNTIME="${prefix}/bin/makevn" python3 -B "${ROOT_DIR}/test/smoke/worktree_ports_test.py"
  python3 "${ROOT_DIR}/test/smoke/doctor_reset_test.py" "${prefix}/bin/makevn"
  python3 -m unittest discover -s "${ROOT_DIR}/test/smoke" -p demo_mcp_test.py
  python3 "${ROOT_DIR}/test/smoke/generated_contract_mcp_test.py" "${prefix}/bin/makevn-mcp"
  python3 "${ROOT_DIR}/test/smoke/structured_mcp_test.py" "${prefix}/bin/makevn-mcp"
  python3 "${ROOT_DIR}/test/smoke/execution_locks_test.py"
  python3 "${ROOT_DIR}/test/smoke/execution_mcp_test.py" "${prefix}/bin/makevn-mcp"
}

test_init_does_not_touch_existing_makefile() {
  local repo="${TMP_ROOT}/init-existing-makefile"
  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  cat > "${repo}/Makefile" <<'EOF'
all:
	@true
EOF
  ${CLI} --repo "${repo}" init >/dev/null
  assert_not_exists "${repo}/.makevn/makevn.mk"
  assert_not_contains "${repo}/Makefile" "# makevn:begin"
  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_profile_refresh() {
  local repo="${TMP_ROOT}/profile-refresh"
  mkdir -p "${repo}/.github/workflows"
  printf '<project/>\n' > "${repo}/pom.xml"

  ${CLI} --repo "${repo}" init >/dev/null

  cat > "${repo}/.github/workflows/build.yml" <<'EOF'
jobs:
  build:
    steps:
      - run: mvn -B package -Dmaven.build.cache.enabled=false -DskipTests
EOF

  ${CLI} --repo "${repo}" profile refresh >/dev/null
  assert_contains "${repo}/.makevn/profile.env" "MAKEVN_PROFILE_BUILD_PROP_FLAGS=''"
  assert_not_exists "${repo}/.makevn/makevn.mk"

  cat > "${repo}/.github/workflows/build.yml" <<'EOF'
jobs:
  build:
    steps:
      - run: mvn -B clean package -Dmaven.build.cache.enabled=true -DskipTests
EOF

  ${CLI} --repo "${repo}" profile refresh >/dev/null
  assert_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_BUILD_PRE_GOALS=clean'
  assert_contains "${repo}/.makevn/profile.env" "MAKEVN_PROFILE_BUILD_PROP_FLAGS=''"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_profile_refresh_bans_ci_only_verify_flags() {
  local repo="${TMP_ROOT}/profile-refresh-bans"
  mkdir -p "${repo}/.github/workflows"
  printf '<project/>\n' > "${repo}/pom.xml"

  ${CLI} --repo "${repo}" init >/dev/null

  cat > "${repo}/.github/workflows/verify.yml" <<'EOF'
jobs:
  verify:
    steps:
      - run: mvn -B verify -Dmaven.build.cache.enabled=true -DskipITs -DskipUTs -Dsonar.token=fake -DoutputName=report -Dexec.args=foo -DskipEnforceSnapshots -Djacoco.skip=false -Dcoverage.profile=true -DfailIfNoTests=false -Dmaven.test.failure.ignore=false
EOF

  ${CLI} --repo "${repo}" profile refresh >/dev/null
  assert_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_VERIFY_CLI_FLAGS=-B'
  assert_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_VERIFY_PROP_FLAGS=-DskipEnforceSnapshots -Djacoco.skip=false -Dcoverage.profile=true -DfailIfNoTests=false -Dmaven.test.failure.ignore=false'
  assert_not_contains "${repo}/.makevn/profile.env" '-Dmaven.build.cache.enabled=true'
  assert_not_contains "${repo}/.makevn/profile.env" '-DskipITs'
  assert_not_contains "${repo}/.makevn/profile.env" '-DskipUTs'
  assert_not_contains "${repo}/.makevn/profile.env" '-Dsonar.token=fake'
  assert_not_contains "${repo}/.makevn/profile.env" '-DoutputName=report'
  assert_not_contains "${repo}/.makevn/profile.env" '-Dexec.args=foo'

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_interactive_pid_output() {
  local repo="${TMP_ROOT}/interactive-pid"
  local java_home
  local output_file="${TMP_ROOT}/interactive-pid.out"

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"

  ${CLI} --repo "${repo}" init >/dev/null

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
sleep 1
printf 'interactive-build\n'
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  run_makevn_pty_command "${CLI}" "${repo}" build "${output_file}"

  assert_matches "${output_file}" 'pid:.*[0-9]+'
  assert_matches "${repo}/.makevn/logs/build.log" '^pid: [0-9]+$'
  [[ "$(tr -d '\r' < "${output_file}")" != *"running build"* ]] || fail "expected interactive output not to include redundant spinner status text"
  [[ "$(tr -d '\r' < "${output_file}")" != *"■"* ]] || fail "expected shell backend output not to include kitt-style spinner glyphs"
  [[ "$(tr -d '\r' < "${output_file}")" != *"0s"* ]] || fail "expected interactive output not to include inline seconds"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_interactive_ctrl_c_interrupt() {
  local repo="${TMP_ROOT}/interactive-int"
  local java_home
  local output_file="${TMP_ROOT}/interactive-int.out"
  local rc=0

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"

  ${CLI} --repo "${repo}" init >/dev/null

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
sleep 5
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  set +e
  run_makevn_pty_interrupt ctrl-c "${repo}" "${output_file}"
  rc=$?
  set -e

  [[ ${rc} -eq 130 ]] || fail "expected ctrl+c interrupt to return 130, got ${rc}"
  [[ ! -n "$(pgrep -f "${repo}/mvnw" || true)" ]] || fail "expected ctrl+c interrupted mvnw process to be stopped"
  [[ ! -n "$(pgrep -f "/libexec/makevn/cli.sh --repo ${repo} build" || true)" ]] || fail "expected ctrl+c interrupted makevn process to be stopped"
  [[ "$(tr -d '\r' < "${output_file}")" == *"interrupted after "* ]] || fail "expected ctrl+c output to include interrupted message"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_tail_degrades_without_tty() {
  local repo="${TMP_ROOT}/tail-without-tty"
  local install_prefix="${TMP_ROOT}/tail-without-tty-install"
  local tail_cli="${install_prefix}/bin/makevn"
  local java_home

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"

  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null
  "${tail_cli}" --repo "${repo}" init >/dev/null
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
mkdir -p target/site/jacoco
printf '<report/>\n' > target/site/jacoco/jacoco.xml
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  "${tail_cli}" --repo "${repo}" --tail validate >/dev/null

  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/pom\.xml validate$'
  assert_contains "${repo}/.mvnw.log" "JAVA_HOME=${java_home}"

  "${tail_cli}" --repo "${repo}" uninstall >/dev/null
}

test_non_tty_run_is_compact_and_keeps_full_log_in_file() {
  local repo="${TMP_ROOT}/compact-non-tty"
  local java_home
  local output=""

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'line-01\n'
printf 'line-02\n'
printf 'line-03\n'
printf 'line-04\n'
printf 'line-05\n'
printf 'line-06\n'
printf 'line-07\n'
printf 'line-08\n'
printf 'line-09\n'
printf 'line-10\n'
printf 'line-11\n'
printf 'line-12\n'
printf 'line-13\n'
printf 'line-14\n'
printf 'line-15\n'
printf 'line-16\n'
printf 'line-17\n'
printf 'line-18\n'
printf 'line-19\n'
printf 'line-20\n'
printf 'line-21\n'
printf 'line-22\n'
printf 'line-23\n'
printf 'line-24\n'
printf 'line-25\n'
printf 'line-26\n'
printf 'line-27\n'
printf 'line-28\n'
printf 'line-29\n'
printf 'line-30\n'
printf 'line-31\n'
printf 'line-32\n'
printf 'line-33\n'
printf 'line-34\n'
printf 'line-35\n'
printf 'line-36\n'
printf 'line-37\n'
printf 'line-38\n'
printf 'line-39\n'
printf 'line-40\n'
printf 'line-41\n'
printf 'line-42\n'
printf 'line-43\n'
printf 'line-44\n'
printf 'line-45\n'
printf 'line-46\n'
printf 'line-47\n'
printf 'line-48\n'
printf 'line-49\n'
printf 'line-50\n'
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  output="$(${CLI} --repo "${repo}" compile 2>&1)"

  [[ "${output}" == *"[ok] "* ]] || fail "expected compact output to include success summary"
  [[ "${output}" != *"line-50"* ]] || fail "expected compact output not to stream full Maven log"
  assert_contains "${repo}/.makevn/logs/compile.log" "line-50"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_compact_tty_omits_color_and_loader() {
  local repo="${TMP_ROOT}/compact-tty-no-color-loader"
  local install_prefix="${TMP_ROOT}/compact-tty-no-color-loader-install"
  local compact_cli="${install_prefix}/bin/makevn"
  local java_home
  local output_file="${repo}/compact.out"

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"

  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null
  "${compact_cli}" --repo "${repo}" init >/dev/null
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'compact-tty-ok\n'
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  MAKEVN_AGENT_OUTPUT=1 run_pty_command "${output_file}" "${compact_cli}" --repo "${repo}" --compact compile

  [[ "$(tr -d '\r' < "${output_file}")" == *"[..] makevn compile |"* ]] || fail "expected compact tty output to include plain compact header"
  [[ "$(tr -d '\r' < "${output_file}")" == *"log: .makevn/logs/compile.log"* ]] || fail "expected compact tty output to include log path"
  [[ "$(tr -d '\r' < "${output_file}")" != *$'\033['* ]] || fail "expected compact tty output not to include ANSI color"
  [[ "$(tr -d '\r' < "${output_file}")" != *"■"* ]] || fail "expected compact tty output not to include loader glyphs"
  [[ "$(tr -d '\r' < "${output_file}")" != *"esc interrupt"* ]] || fail "expected compact tty output not to include loader hints"
  assert_contains "${repo}/.makevn/logs/compile.log" "compact-tty-ok"

  "${compact_cli}" --repo "${repo}" uninstall >/dev/null
}

test_loader_defers_backend_stderr_until_progress_is_cleared() {
  local repo="${TMP_ROOT}/loader-stderr-warning"
  local install_prefix="${TMP_ROOT}/loader-stderr-warning-install"
  local warning_cli="${install_prefix}/bin/makevn"
  local output_file="${repo}/loader.out"
  local java_home

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0
  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"
  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null
  "${warning_cli}" --repo "${repo}" init >/dev/null
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
sleep 1
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/backend-warning.env" <<'EOF'
case "$0" in
  */libexec/makevn/backend.sh) printf 'warning: backend warning while loading\n' >&2 ;;
esac
EOF
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  run_pty_command "${output_file}" env BASH_ENV="${repo}/backend-warning.env" \
    "${warning_cli}" --repo "${repo}" compile
  python3 - "${output_file}" <<'PY'
from pathlib import Path
import sys

output = Path(sys.argv[1]).read_bytes()
warning = b'warning: backend warning while loading'
assert output.count(warning) == 1, 'expected backend warning once'
assert b'Worked  for ' in output, 'expected final summary'
after_warning = output.split(warning, 1)[1]
assert b't tail' not in after_warning, 'live loader continued after warning'
PY
}

test_command_routing() {
  local repo="${TMP_ROOT}/command-routing"
  local java_home
  local selected_test_output
  mkdir -p "${repo}"
  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <build>
    <plugins>
      <plugin>
        <groupId>com.example.format</groupId>
        <artifactId>custom-javaformat-maven-plugin</artifactId>
        <executions>
          <execution>
            <goals>
              <goal>validate</goal>
              <goal>apply</goal>
            </goals>
          </execution>
        </executions>
      </plugin>
      <plugin>
        <groupId>org.apache.maven.plugins</groupId>
        <artifactId>maven-checkstyle-plugin</artifactId>
      </plugin>
    </plugins>
  </build>
</project>
EOF
  printf 'services:\n  db:\n    image: postgres:16\n  admin:\n    profiles: [local]\n    image: admin:latest\n  inspector:\n    profiles:\n      - debug\n    image: inspector:latest\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"
  mkdir -p "${repo}/.github/workflows"
  mkdir -p "${repo}/module-a/src/test/java/com/example"
  java_home="$(detect_java_home)"
  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.github/workflows/build.yml" <<'EOF'
jobs:
  build:
    steps:
      - run: ./mvnw -B clean package -Dmaven.build.cache.enabled=false -Dformat.skip=true -DskipTests
EOF
  cat > "${repo}/.github/workflows/test.yml" <<'EOF'
jobs:
  test:
    steps:
      - run: mvn -B test -Dsurefire.failIfNoSpecifiedTests=false
EOF
  cat > "${repo}/.github/workflows/verify.yml" <<'EOF'
jobs:
  verify:
    steps:
      - run: mvn -nsu clean verify -DskipITs -DfailIfNoTests=false
EOF
  ${CLI} --repo "${repo}" profile refresh >/dev/null
  cat > "${repo}/module-a/src/test/java/com/example/UserRepositoryTest.java" <<'EOF'
package com.example;

class UserRepositoryTest {}
EOF
  cat > "${repo}/module-a/src/test/java/com/example/OrderRepositoryTest.java" <<'EOF'
package com.example;

class OrderRepositoryTest {}
EOF
  cat > "${repo}/module-a/src/test/java/com/example/UserFlowIT.java" <<'EOF'
package com.example;

class UserFlowIT {}
EOF
cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS:-}" >> .mvnw.log
for arg in "$@"; do
  case "${arg}" in
    '-Dtest=com.example.UserRepositoryTest,com.example.OrderRepositoryTest')
      mkdir -p module-a/target/surefire-reports
      for class in UserRepositoryTest OrderRepositoryTest; do
        printf '<testsuite><testcase classname="com.example.%s" name="lookup"/></testsuite>\n' "${class}" \
          > "module-a/target/surefire-reports/TEST-com.example.${class}.xml"
      done
      ;;
    '-Dtest=com.example.UserRepositoryTest#lookup,com.example.UserRepositoryTest$*#lookup')
      mkdir -p module-a/target/surefire-reports
      printf '%s\n' '<testsuite><testcase classname="com.example.UserRepositoryTest" name="lookup[1]"/></testsuite>' \
        > module-a/target/surefire-reports/TEST-com.example.UserRepositoryTest.xml
      printf '%s\n' "[WARNING] Cached build doesn't contain all requested plugin executions"
      ;;
    '-Dit.test=com.example.UserFlowIT#flow,com.example.UserFlowIT$*#flow')
      mkdir -p module-a/target/failsafe-reports
      printf '%s\n' '<testsuite><testcase classname="com.example.UserFlowIT" name="flow"/></testsuite>' \
        > module-a/target/failsafe-reports/TEST-com.example.UserFlowIT.xml
      ;;
    '-Dtest=com.example.UserRepositoryTest#nested,com.example.UserRepositoryTest$*#nested')
      mkdir -p module-a/target/surefire-reports
      printf '%s\n' '<testsuite><testcase classname="com.example.UserRepositoryTest$ReadModel" name="nested"/></testsuite>' \
        > module-a/target/surefire-reports/TEST-com.example.UserRepositoryTest-Nested.xml
      ;;
    '-Dtest=com.example.UserRepositoryTest#shared,com.example.UserRepositoryTest$*#shared')
      mkdir -p module-a/target/surefire-reports
      printf '%s\n' '<testsuite><testcase classname="com.example.UserRepositoryTest$ReadModel" name="shared"/><testcase classname="com.example.UserRepositoryTest$Other" name="shared"/></testsuite>' \
        > module-a/target/surefire-reports/TEST-com.example.UserRepositoryTest-Nested.xml
      ;;
    '-Dtest=com.example.UserRepositoryTest$ReadModel#shared')
      mkdir -p module-a/target/surefire-reports
      printf '%s\n' '<testsuite><testcase classname="com.example.UserRepositoryTest$ReadModel" name="shared"/></testsuite>' \
        > module-a/target/surefire-reports/TEST-com.example.UserRepositoryTest-Nested.xml
      ;;
  esac
  if [[ "${arg}" == "failsafe:integration-test" ]]; then
    mkdir -p module-a/target/failsafe-reports
    cat > module-a/target/failsafe-reports/failsafe-summary.xml <<'XML'
<failsafe-summary result="null">
  <completed>1</completed>
  <errors>0</errors>
  <failures>0</failures>
</failsafe-summary>
XML
  fi
done
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq") printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"
  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"healthy"}}}]\n' "${compose_dir}" "${compose_dir}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD="printf run-ok > run.out"
MAKEVN_FORMAT_CHECK_GOAL=""
MAKEVN_FORMAT_APPLY_GOAL=""
MAKEVN_CHECKSTYLE_GOAL=""
EOF
  local build_output
  local package_output
  build_output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" build)"
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test-compile >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" compile-tests >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" validate >/dev/null
  package_output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" package)"
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" clean >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" format --apply >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" checkstyle --module module-a --verbose >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name UserRepositoryTest >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name UserRepositoryTest,OrderRepositoryTest >/dev/null
  mkdir -p "${repo}/module-a/target/test-classes"
  selected_test_output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name UserRepositoryTest --fast)"
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name UserFlowIT >/dev/null
  local method_output
  method_output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name 'UserRepositoryTest#lookup,UserFlowIT#flow')"
  [[ "${method_output}" == *'Test evidence: 1 executed, 0 failed, 0 skipped'* ]] || fail "expected fresh method counts"
  [[ "${method_output}" == *'Maven build cache warning:'* ]] || fail "expected build cache warning"
  [[ "${method_output}" == *'Test selections: 2 attempted, 2 succeeded, 0 failed'* ]] || fail "expected unit and integration method success"
  for selector in 'UserRepositoryTest#nested' 'UserRepositoryTest$ReadModel#shared'; do
    method_output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name "${selector}")"
    [[ "${method_output}" == *'Test evidence: 1 executed, 0 failed, 0 skipped'* ]] || fail "expected one nested method"
  done
  if method_output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name 'UserRepositoryTest#shared' 2>&1)"; then
    fail "ambiguous nested methods should not report success"
  fi
  [[ "${method_output}" == *'UserRepositoryTest$ReadModel#shared'* ]] || fail "expected exact nested alternative"
  if PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name 'UserRepositoryTest#missing' >/dev/null 2>&1; then
    fail "a missing test method should not succeed without fresh evidence"
  fi
  if PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" test --name 'UserRepositoryTest#' >/dev/null 2>&1; then
    fail "an empty method selector should be rejected"
  fi
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" run >/dev/null
  [[ "${build_output}" == *"[ok] "* ]] || fail "expected build output to include success summary"
  [[ "${package_output}" == *"[ok] "* ]] || fail "expected package output to include success summary"
  [[ "${selected_test_output}" == *"[ok] "* ]] || fail "expected test fast output to include success summary"
  assert_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_MAVEN_CLI_FLAGS=-B\ -nsu'
  assert_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_BUILD_PRE_GOALS=clean'
  assert_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_BUILD_PROP_FLAGS=-Dformat.skip=true'
  assert_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_TEST_PROP_FLAGS=-Dsurefire.failIfNoSpecifiedTests=false'
  assert_not_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_VERIFY_PRE_GOALS=clean'
  assert_contains "${repo}/.makevn/profile.env" 'MAKEVN_PROFILE_VERIFY_PROP_FLAGS=-DfailIfNoTests=false'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml clean package -Dformat\.skip=true -DskipTests$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml test-compile$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml validate$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml clean package -Dformat\.skip=true -DskipTests -Dmaven\.build\.cache\.enabled=false$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml clean$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml test -Dsurefire\.failIfNoSpecifiedTests=false$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml com\.example\.format:custom-javaformat-maven-plugin:apply$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml -pl module-a org\.apache\.maven\.plugins:maven-checkstyle-plugin:check -Dcheckstyle\.consoleOutput=true$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml -pl module-a -am test -Dsurefire\.failIfNoSpecifiedTests=false -Dtest=com\.example\.UserRepositoryTest -Dfailsafe\.failIfNoSpecifiedTests=false -Dmaven\.build\.cache\.enabled=false -Dsurefire\.testFailureIgnore=false$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml -pl module-a -am test -Dsurefire\.failIfNoSpecifiedTests=false -Dtest=com\.example\.UserRepositoryTest,com\.example\.OrderRepositoryTest -Dfailsafe\.failIfNoSpecifiedTests=false -Dmaven\.build\.cache\.enabled=false -Dsurefire\.testFailureIgnore=false$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml -pl module-a -am surefire:test -Dsurefire\.failIfNoSpecifiedTests=false -Dtest=com\.example\.UserRepositoryTest -Dfailsafe\.failIfNoSpecifiedTests=false -Dmaven\.build\.cache\.enabled=false -Dsurefire\.testFailureIgnore=false$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml -pl module-a -am test-compile failsafe:integration-test -Dsurefire\.failIfNoSpecifiedTests=false -Dit\.test=com\.example\.UserFlowIT -Dfailsafe\.failIfNoSpecifiedTests=false -Dmaven\.build\.cache\.enabled=false$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml verify -DfailIfNoTests=false -Dmaven\.build\.cache\.enabled=false$'
  assert_contains "${repo}/.mvnw.log" "JAVA_HOME=${java_home}"
  assert_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS="
  assert_not_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS=TRUE"
  assert_contains "${repo}/run.out" "run-ok"
  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_nested_single_maven_project_routing() {
  local repo="${TMP_ROOT}/nested-single-maven-project-routing"
  local java_home

  mkdir -p "${repo}/cataloger-cli/src/test/java/com/example"
  java_home="$(detect_java_home)"
  cat > "${repo}/cataloger-cli/pom.xml" <<'EOF'
<project>
  <build>
    <plugins>
      <plugin>
        <groupId>org.apache.maven.plugins</groupId>
        <artifactId>maven-checkstyle-plugin</artifactId>
      </plugin>
    </plugins>
  </build>
</project>
EOF
  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
MAKEVN_FORMAT_CHECK_GOAL=""
MAKEVN_FORMAT_APPLY_GOAL=""
MAKEVN_CHECKSTYLE_GOAL=""
EOF
  cat > "${repo}/cataloger-cli/src/test/java/com/example/NestedTest.java" <<'EOF'
package com.example;

class NestedTest {}
EOF
  cat > "${repo}/cataloger-cli/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[[ -f .mvn/wrapper/maven-wrapper.properties ]] || exit 42
printf 'CWD=%s\n' "$PWD" >> .mvnw.log
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
mkdir -p target/site/jacoco
printf '<report/>\n' > target/site/jacoco/jacoco.xml
EOF
  chmod +x "${repo}/cataloger-cli/mvnw"
  mkdir -p "${repo}/cataloger-cli/.mvn/wrapper"
  printf 'distributionUrl=unused\n' > "${repo}/cataloger-cli/.mvn/wrapper/maven-wrapper.properties"

  ${CLI} --repo "${repo}" test --name NestedTest >/dev/null
  ${CLI} --repo "${repo}" checkstyle --module cataloger-cli --verbose >/dev/null

  assert_matches "${repo}/cataloger-cli/.mvnw.log" '^CWD=.*/nested-single-maven-project-routing/cataloger-cli$'
  assert_matches "${repo}/cataloger-cli/.mvnw.log" '^ARGS=-nsu -f .*/cataloger-cli/pom\.xml test -Dtest=com\.example\.NestedTest -Dfailsafe\.failIfNoSpecifiedTests=false -Dsurefire\.failIfNoSpecifiedTests=false -Dmaven\.build\.cache\.enabled=false -Dsurefire\.testFailureIgnore=false$'
  assert_matches "${repo}/cataloger-cli/.mvnw.log" '^ARGS=-f .*/cataloger-cli/pom\.xml org\.apache\.maven\.plugins:maven-checkstyle-plugin:check -Dcheckstyle\.consoleOutput=true$'
  assert_not_contains "${repo}/cataloger-cli/.mvnw.log" '-pl cataloger-cli'
  assert_contains "${repo}/cataloger-cli/.mvnw.log" "JAVA_HOME=${java_home}"
}

test_docker_commands() {
  local repo="${TMP_ROOT}/docker-commands"
  local output

  mkdir -p "${repo}/code/boot/src/main/resources"
  mkdir -p "${repo}/code/boot/src/main/java/com/example"
  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq db" ) printf 'abc123def456\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"

  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "volume" && "${2:-}" == "prune" && "${3:-}" == "-f" ]]; then
  exit 0
fi
  if [[ "$1" == "ps" && "${2:-}" == "-aq" ]]; then
    printf 'abc123def456\n'
    exit 0
  fi
if [[ "$1" == "stats" && "${2:-}" == "--no-stream" ]]; then
  printf 'NAME\tCPU %%\tMEM USAGE / LIMIT\tMEM %%\n'
  printf 'fake-db\t0.39%%\t250.8MiB / 5.772GiB\t4.24%%\n'
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" init >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" docker-up >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" docker-down >/dev/null
  output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" docker-ps)"
  stats_output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" docker-stats)"

  assert_matches "${repo}/.docker-compose.log" '^docker-compose -f .*/code/boot/src/test/resources/compose/docker-compose\.yml -f .*/code/boot/src/test/resources/compose/docker-compose\.override\.yml down$'
  assert_matches "${repo}/.docker-compose.log" '^docker-compose -f .*/code/boot/src/test/resources/compose/docker-compose\.yml -f .*/code/boot/src/test/resources/compose/docker-compose\.override\.yml up --detach$'
  assert_not_contains "${repo}/.docker.log" "docker volume prune"
  assert_contains "${repo}/.docker.log" "docker stats --no-stream --format table {{.Name}}\\t{{.CPUPerc}}\\t{{.MemUsage}}\\t{{.MemPerc}}"
  [[ "${output}" == *"fake-db"* ]] || fail "expected docker ps output to include fake container name"
  [[ "${stats_output}" == *"fake-db"* ]] || fail "expected docker stats output to include fake container name"
  [[ "${stats_output}" == *"CPU %"* ]] || fail "expected docker stats output to include CPU header"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_docker_service_extraction_ignores_non_services() {
  local repo="${TMP_ROOT}/docker-service-extraction"
  local output

  mkdir -p "${repo}"
  cat > "${repo}/docker-compose.yml" <<'EOF'
name: example

networks:
  app-network:

volumes:
  postgres-data:

services:
  postgres:
    image: postgres:16
    volumes:
      - postgres-data:/var/lib/postgresql/data
    networks:
      - app-network
  backend:
    image: backend:local
    profiles: [backend]
  redis-cache:
    image: redis:7

configs:
  app-config:
    file: ./config.yml
EOF

  output="$(bash "${ROOT_DIR}/libexec/makevn/docker/extract_services.sh" "${repo}/docker-compose.yml")"

  [[ " ${output} " == *" postgres "* ]] || fail "expected postgres service to be extracted"
  [[ " ${output} " == *" redis-cache "* ]] || fail "expected redis-cache service to be extracted"
  [[ " ${output} " != *" backend "* ]] || fail "expected profiled backend service to be skipped"
  [[ " ${output} " != *" app-network "* ]] || fail "expected network to be ignored"
  [[ " ${output} " != *" postgres-data "* ]] || fail "expected volume to be ignored"
  [[ " ${output} " != *" app-config "* ]] || fail "expected config to be ignored"
}

test_docker_up_missing_compose_writes_log() {
  local repo="${TMP_ROOT}/docker-up-missing-compose"
  local install_prefix="${TMP_ROOT}/docker-up-missing-compose-install"
  local fail_cli="${install_prefix}/bin/makevn"
  local output_file="${repo}/docker-up.out"

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0
  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null

  mkdir -p "${repo}"

  set +e
  run_makevn_pty_command "${fail_cli}" "${repo}" docker-up "${output_file}"
  local status=$?
  set -e

  [[ ${status} -ne 0 ]] || fail "expected docker-up without compose to fail"
  assert_contains "${output_file}" "docker-up"
  assert_contains "${output_file}" ".makevn/logs/docker-up.log"
  assert_contains "${repo}/.makevn/logs/docker-up.log" "Error: Docker compose selection failed."
  assert_contains "${repo}/.makevn/logs/docker-up.log" "command: makevn docker-up"
}

test_docker_ps_required_wait_seconds() {
  local repo="${TMP_ROOT}/docker-ps-required-wait-seconds"
  local java_home
  local invalid_output_file="${repo}/docker-ps-required-invalid.out"

  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  java_home="$(detect_java_home)"

  ${CLI} --repo "${repo}" init >/dev/null
  ${CLI} --repo "${repo}" profile refresh >/dev/null

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq"|*" ps -aq db" ) printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"

  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  health=healthy
  count=0
  if [[ -f .docker-health-count ]]; then count="$(cat .docker-health-count)"; fi
  count=$((count + 1))
  printf '%s\n' "${count}" > .docker-health-count
  (( count >= 3 )) || health=starting
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"%s"}}}]\n' "${compose_dir}" "${compose_dir}" "${health}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      count_file=".docker-health-count"
      count=0
      if [[ -f "${count_file}" ]]; then
        count="$(cat "${count_file}")"
      fi
      count=$((count + 1))
      printf '%s\n' "${count}" > "${count_file}"
      if (( count < 3 )); then
        printf 'starting\n'
      else
        printf 'healthy\n'
      fi
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" docker-ps-required --wait-seconds 5 >/dev/null
  assert_contains "${repo}/.docker.log" "docker inspect fake-service-id"

  set +e
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" docker-ps-required --wait-seconds nope >"${invalid_output_file}" 2>&1
  local status=$?
  set -e

  [[ ${status} -ne 0 ]] || fail "expected docker-ps-required --wait-seconds nope to fail"
  assert_contains "${invalid_output_file}" "Invalid value for --wait-seconds: nope. Expected a non-negative integer."

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_karate_commands() {
  local repo="${TMP_ROOT}/karate-commands"
  local java_home
  local output

  mkdir -p "${repo}/code/boot/src/main/resources"
  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/code/boot/target"
  mkdir -p "${repo}/e2e/karate/src/test/resources/compose"
  mkdir -p "${repo}/fake-java-home/bin"
  mkdir -p "${repo}/fake-bin"
  cat > "${repo}/code/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example.parent</groupId>
  <artifactId>parent</artifactId>
  <version>1.0.0</version>
  <packaging>pom</packaging>
  <modules>
    <module>boot</module>
  </modules>
  <properties>
    <java.version>21</java.version>
  </properties>
  <dependencies>
    <dependency>
      <groupId>org.springframework.boot</groupId>
      <artifactId>spring-boot-starter-actuator</artifactId>
    </dependency>
  </dependencies>
  <build>
    <plugins>
      <plugin>
        <groupId>org.springframework.boot</groupId>
        <artifactId>spring-boot-maven-plugin</artifactId>
      </plugin>
    </plugins>
  </build>
  <groupId>com.example.productsample</groupId>
</project>
EOF
  cat > "${repo}/code/boot/src/main/resources/application-standalone.yml" <<'EOF'
server:
  context-path: /products
  port: 18080
security:
  ignored-paths: /internal/**
EOF
  printf '<project/>\n' > "${repo}/code/boot/pom.xml"
  printf '<project/>\n' > "${repo}/e2e/karate/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/e2e/karate/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/e2e/karate/src/test/resources/compose/docker-compose.override.yml"
  java_home="$(detect_java_home)"

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
for arg in "$@"; do
  if [[ "${arg}" == "package" ]]; then
    mkdir -p code/boot/target
    printf 'not-a-real-jar\n' > code/boot/target/app.jar
  fi
done
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/fake-java-home/bin/java" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'JAVA_ARGS=%s\n' "$*" >> .java.log
printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS:-}" >> .java.log
if [[ "${1:-}" == "-jar" ]]; then
  trap 'exit 0' TERM INT
  while true; do
    sleep 1
  done
fi
EOF
  chmod +x "${repo}/fake-java-home/bin/java"

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq"|*" ps -aq db" ) printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"

  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "volume" && "${2:-}" == "prune" && "${3:-}" == "-f" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  health=healthy
  compose_dir="${PWD}/e2e/karate/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"%s"}}}]\n' "${compose_dir}" "${compose_dir}" "${health}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  cat > "${repo}/fake-bin/curl" <<EOF
#!/usr/bin/env bash
set -euo pipefail
printf 'curl %s\n' "\$*" >> "${repo}/.curl.log"
printf 200
exit 0
EOF
  chmod +x "${repo}/fake-bin/curl"

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME="${repo}/fake-java-home"
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" karate-docker-up >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" karate-docker-down >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" docker-ps-required --compose karate >/dev/null
  printf 'not-a-real-jar\n' > "${repo}/code/boot/target/app.jar"
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" run-app-bg >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" stop-app >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" karate-test --tag @smoke >/dev/null
  output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" karate-all --tag @smoke)"

  assert_matches "${repo}/.docker-compose.log" '^docker-compose -f .*/e2e/karate/src/test/resources/compose/docker-compose\.yml -f .*/e2e/karate/src/test/resources/compose/docker-compose\.override\.yml down$'
  assert_matches "${repo}/.docker-compose.log" '^docker-compose -f .*/e2e/karate/src/test/resources/compose/docker-compose\.yml -f .*/e2e/karate/src/test/resources/compose/docker-compose\.override\.yml up --detach$'
  assert_matches "${repo}/.docker-compose.log" '^docker-compose -f .*/e2e/karate/src/test/resources/compose/docker-compose\.yml -f .*/e2e/karate/src/test/resources/compose/docker-compose\.override\.yml ps -aq$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-nsu -f .*/e2e/karate/pom\.xml test -Dkarate\.env=local -Dkarate\.report\.options=--showLog true -Dkarate\.options=-t@smoke$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/code/pom\.xml package -DskipTests -Dmaven\.build\.cache\.enabled=false$'
  assert_contains "${repo}/.mvnw.log" "JAVA_HOME=${java_home}"
  assert_matches "${repo}/.java.log" '^JAVA_ARGS=-jar .*/code/boot/target/app\.jar$'
  assert_contains "${repo}/.curl.log" "http://localhost:18080/products/actuator/health"
  assert_not_exists "${repo}/.makevn/app/app.pid"
  [[ "${output}" == *"[ok] "* ]] || fail "expected karate-all output to include success summary"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_run_app_bg_reports_early_process_exit() {
  local repo="${TMP_ROOT}/run-app-bg-exit"
  local java_home="${repo}/fake-java-home"
  local output=""

  mkdir -p "${repo}/code/boot/src/main/java/com/example"
  mkdir -p "${repo}/code/boot/target"
  mkdir -p "${repo}/fake-java-home/bin"
  mkdir -p "${repo}/fake-bin"
  cat > "${repo}/code/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sampleapp</artifactId>
  <version>1.0.0</version>
</project>
EOF
  cat > "${repo}/code/boot/src/main/java/com/example/Application.java" <<'EOF'
package com.example;

public class Application {
  public static void main(String[] args) {
  }
}
EOF
  printf 'fake jar\n' > "${repo}/code/boot/target/app.jar"

  cat > "${repo}/fake-java-home/bin/java" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'startup failed\n' >&2
exit 42
EOF
  chmod +x "${repo}/fake-java-home/bin/java"

  cat > "${repo}/fake-bin/curl" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
exit 7
EOF
  chmod +x "${repo}/fake-bin/curl"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME="${java_home}"
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" run-app-bg 2>&1 || true)"

  [[ "${output}" == *"Application process exited during startup"* ]] \
    || fail "expected run-app-bg to report early process exit"
  [[ "${output}" == *"Check the log: "*".makevn/app/app.log"* ]] \
    || fail "expected run-app-bg failure to point to app log"
  [[ "${output}" == *"startup failed"* ]] \
    || fail "expected run-app-bg failure to print an app log excerpt"
  assert_contains "${repo}/.makevn/app/app.log" "startup failed"
  assert_contains "${repo}/.makevn/app/app.log" "java_home: ${java_home}"
  assert_matches "${repo}/.makevn/app/app.log" 'jar: .*/code/boot/target/app\.jar$'
  assert_not_exists "${repo}/.makevn/app/app.pid"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_run_app_tail_shows_application_log() {
  local repo="${TMP_ROOT}/run-app-tail"
  local install_prefix="${TMP_ROOT}/run-app-tail-install"
  local tail_cli="${install_prefix}/bin/makevn"
  local java_home="${repo}/fake-java-home"
  local output_file="${TMP_ROOT}/run-app-tail.out"
  local rc=0

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0
  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null

  mkdir -p "${repo}/code/boot/src/main/java/com/example"
  mkdir -p "${repo}/code/boot/target"
  mkdir -p "${java_home}/bin"
  cat > "${repo}/code/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sampleapp</artifactId>
  <version>1.0.0</version>
</project>
EOF
  cat > "${repo}/code/boot/src/main/java/com/example/Application.java" <<'EOF'
package com.example;

public class Application {
  public static void main(String[] args) {
  }
}
EOF
  make_test_jar_with_manifest "${repo}/code/boot/target/app.jar" "com.example.Application"

  cat > "${java_home}/bin/java" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" != "-jar" ]]; then
  printf '    java.home = %s\n' "$(dirname "$(dirname "$0")")" >&2
  printf 'openjdk version "21.0.0"\n' >&2
  exit 0
fi
printf 'fake app log line\n'
while true; do
  sleep 1
done
EOF
  chmod +x "${java_home}/bin/java"

  "${tail_cli}" --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME="${java_home}"
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  set +e
  run_makevn_pty_run_app_tail_interrupt "${tail_cli}" "${repo}" "${output_file}"
  rc=$?
  set -e

  [[ ${rc} -eq 0 || ${rc} -eq 130 ]] || fail "expected run-app --tail interrupt to exit 0 or 130, got ${rc}: $(tr -d '\r' < "${output_file}" 2>/dev/null || true) app-log: $(tr -d '\r' < "${repo}/.makevn/app/app.log" 2>/dev/null || true)"
  [[ "$(tr -d '\r' < "${output_file}")" == *"tailing log: .makevn/app/app.log"* ]] \
    || fail "expected run-app --tail output to show app log path"
  [[ "$(tr -d '\r' < "${output_file}")" == *"fake app log line"* ]] \
    || fail "expected run-app --tail output to include application log line"
  assert_contains "${repo}/.makevn/app/app.log" "fake app log line"
  assert_not_exists "${repo}/.makevn/app/app.pid"

  "${tail_cli}" --repo "${repo}" uninstall >/dev/null
}

test_run_app_bg_packages_when_jar_missing() {
  local repo="${TMP_ROOT}/run-app-bg-packages-missing-jar"
  local java_home="${repo}/fake-java-home"
  local output=""

  mkdir -p "${repo}/code/boot/src/main/java/com/example"
  mkdir -p "${repo}/fake-java-home/bin"
  mkdir -p "${repo}/fake-bin"
  cat > "${repo}/code/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sampleapp</artifactId>
  <version>1.0.0</version>
</project>
EOF
  cat > "${repo}/code/boot/src/main/java/com/example/Application.java" <<'EOF'
package com.example;

public class Application {
  public static void main(String[] args) {
  }
}
EOF

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
mkdir -p code/boot/target
repo_root="$(pwd)"
tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/makevn-jar.XXXXXX")"
mkdir -p "${tmp_dir}/META-INF"
cat > "${tmp_dir}/META-INF/MANIFEST.MF" <<'MANIFEST'
Manifest-Version: 1.0
Main-Class: org.springframework.boot.loader.launch.JarLauncher
Start-Class: com.example.Application

MANIFEST
(cd "${tmp_dir}" && zip -qr "${repo_root}/code/boot/target/app.jar" META-INF)
rm -rf "${tmp_dir}"
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/fake-java-home/bin/java" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'JAVA_ARGS=%s\n' "$*" >> .java.log
sleep 30
EOF
  chmod +x "${repo}/fake-java-home/bin/java"

  cat > "${repo}/fake-bin/curl" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
exit 7
EOF
  chmod +x "${repo}/fake-bin/curl"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME="${java_home}"
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" run-app-bg 2>&1)"

  [[ "${output}" == *"No packaged application jar found; running 'makevn package' first."* ]] \
    || fail "expected run-app-bg to announce packaging when jar is missing"
  [[ "${output}" == *"ok application started without health check"* ]] \
    || fail "expected run-app-bg to start after packaging"
  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/code/pom\.xml package -DskipTests -Dmaven\.build\.cache\.enabled=false$'
  assert_matches "${repo}/.java.log" '^JAVA_ARGS=-jar .*/code/boot/target/app\.jar$'
  assert_contains "${repo}/.makevn/app/app.log" "start_class: com.example.Application"

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" stop-app >/dev/null
  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_run_app_bg_prefers_executable_jar_candidate() {
  local repo="${TMP_ROOT}/run-app-bg-executable-jar"
  local java_home="${repo}/fake-java-home"

  mkdir -p "${repo}/code/boot/target"
  mkdir -p "${repo}/fake-java-home/bin"
  mkdir -p "${repo}/fake-bin"
  cat > "${repo}/code/pom.xml" <<'EOF'
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.example</groupId>
  <artifactId>sampleapp</artifactId>
  <version>1.0.0</version>
</project>
EOF
  make_test_jar_with_manifest "${repo}/code/boot/target/aaa-plain.jar" ""
  make_test_jar_with_manifest "${repo}/code/boot/target/zzz-app.jar" "org.springframework.boot.loader.launch.JarLauncher" "com.example.Application"

  cat > "${repo}/fake-java-home/bin/java" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'JAVA_ARGS=%s\n' "$*" >> .java.log
sleep 30
EOF
  chmod +x "${repo}/fake-java-home/bin/java"

  cat > "${repo}/fake-bin/curl" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 200
exit 0
EOF
  chmod +x "${repo}/fake-bin/curl"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME="${java_home}"
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" run-app-bg >/dev/null

  for _ in 1 2 3 4 5; do
    [[ -f "${repo}/.java.log" ]] && break
    sleep 1
  done
  assert_matches "${repo}/.java.log" '^JAVA_ARGS=-jar .*/code/boot/target/zzz-app\.jar$'
  assert_contains "${repo}/.makevn/app/app.log" "main_class: org.springframework.boot.loader.launch.JarLauncher"
  assert_contains "${repo}/.makevn/app/app.log" "start_class: com.example.Application"

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" stop-app >/dev/null
  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_run_app_bg_uses_tool_versions_jdk_before_global_fallback() {
  local repo="${TMP_ROOT}/run-app-bg-tool-versions-jdk"
  local output=""

  mkdir -p "${repo}/code/boot/src/main/resources"
  mkdir -p "${repo}/code/boot/src/main/java/com/example"
  mkdir -p "${repo}/code/boot/target"
  mkdir -p "${repo}/fake-code-java-home/bin"
  mkdir -p "${repo}/wrong-java-home/bin"
  mkdir -p "${repo}/fake-bin"

  printf '<project/>\n' > "${repo}/code/pom.xml"
  cat > "${repo}/code/boot/src/main/java/com/example/Application.java" <<'EOF'
package com.example;

public class Application {
  public static void main(String[] args) {
  }
}
EOF
  printf 'ivm-java zulu-21.0.1\n' > "${repo}/code/.tool-versions"
  printf 'server:\n  port: 18082\n' > "${repo}/code/boot/src/main/resources/application.yml"
  printf 'fake jar\n' > "${repo}/code/boot/target/app.jar"

  cat > "${repo}/fake-code-java-home/bin/java" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" == "-version" ]]; then
  printf 'openjdk version "21.0.1"\n' >&2
  exit 0
fi
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .java.log
printf 'JAVA_ARGS=%s\n' "$*" >> .java.log
if [[ "${1:-}" == "-jar" ]]; then
  trap 'exit 0' TERM INT
  while true; do
    sleep 1
  done
fi
EOF
  chmod +x "${repo}/fake-code-java-home/bin/java"

  cat > "${repo}/wrong-java-home/bin/java" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" == "-version" ]]; then
  printf 'openjdk version "17.0.1"\n' >&2
  exit 0
fi
printf 'wrong java selected\n' >> .java.log
exit 64
EOF
  chmod +x "${repo}/wrong-java-home/bin/java"

  cat > "${repo}/fake-bin/curl" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 200
exit 0
EOF
  chmod +x "${repo}/fake-bin/curl"

  JAVA_HOME="${repo}/fake-code-java-home" ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${repo}/wrong-java-home"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  output="$(JAVA_HOME="${repo}/fake-code-java-home" PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" run-app-bg 2>&1)"

  assert_contains "${repo}/.java.log" "JAVA_HOME=${repo}/fake-code-java-home"
  assert_matches "${repo}/.java.log" '^JAVA_ARGS=-jar .*/code/boot/target/app\.jar$'
  [[ "${output}" == *"ok application started without health check"* ]] || fail "expected run-app-bg to start with the tool-versions JDK"

  JAVA_HOME="${repo}/fake-code-java-home" ${CLI} --repo "${repo}" stop-app >/dev/null
  JAVA_HOME="${repo}/fake-code-java-home" ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_karate_all_rust_frontend_reports_run_app_bg_failure() {
  local repo="${TMP_ROOT}/karate-all-run-app-bg-failure"
  local install_prefix="${TMP_ROOT}/karate-all-run-app-bg-failure-install"
  local rust_cli="${install_prefix}/bin/makevn"
  local output_file="${TMP_ROOT}/karate-all-run-app-bg-failure.out"
  local clean_output_file="${TMP_ROOT}/karate-all-run-app-bg-failure.clean.out"

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0
  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null

  mkdir -p "${repo}/code/boot/src/main/resources"
  mkdir -p "${repo}/code/boot/src/main/java/com/example"
  mkdir -p "${repo}/code/boot/target"
  mkdir -p "${repo}/e2e/karate/src/test/resources/compose"
  mkdir -p "${repo}/fake-java-home/bin"
  mkdir -p "${repo}/fake-bin"

  printf '<project/>\n' > "${repo}/code/pom.xml"
  cat > "${repo}/code/boot/src/main/java/com/example/Application.java" <<'EOF'
package com.example;

public class Application {
  public static void main(String[] args) {
  }
}
EOF
  printf '<project/>\n' > "${repo}/e2e/karate/pom.xml"
  printf 'server:\n  port: 18081\n' > "${repo}/code/boot/src/main/resources/application.yml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/e2e/karate/src/test/resources/compose/docker-compose.yml"
  printf 'fake jar\n' > "${repo}/code/boot/target/app.jar"

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
for arg in "$@"; do
  if [[ "${arg}" == "package" ]]; then
    mkdir -p code/boot/target
    printf 'fake jar\n' > code/boot/target/app.jar
  fi
done
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/fake-java-home/bin/java" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'app startup failed\n' >&2
exit 42
EOF
  chmod +x "${repo}/fake-java-home/bin/java"

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq") printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"

  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" == "volume" ]]; then
  exit 0
fi
if [[ "${1:-}" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  compose_dir="${PWD}/e2e/karate/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"healthy"}}}]\n' "${compose_dir}" "${compose_dir}"
  exit 0
fi
if [[ "${1:-}" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
  esac
fi
EOF
  chmod +x "${repo}/fake-bin/docker"

  cat > "${repo}/fake-bin/curl" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
exit 7
EOF
  chmod +x "${repo}/fake-bin/curl"

  "${rust_cli}" --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${repo}/fake-java-home"
MAKEVN_CODE_JAVA_HOME="${repo}/fake-java-home"
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
MAKEVN_APP_HEALTH_TIMEOUT=5
MAKEVN_APP_HEALTH_URL="http://localhost:18081/health"
EOF

  PATH="${repo}/fake-bin:${PATH}" run_pty_command "${output_file}" "${rust_cli}" --repo "${repo}" karate-all || true
  tr -d '\r' < "${output_file}" > "${clean_output_file}"

  assert_contains "${clean_output_file}" "run-app-bg"
  assert_contains "${clean_output_file}" ".makevn/app/app.log"
  assert_not_contains "${clean_output_file}" "[x] karate-docker-up"
  assert_contains "${repo}/.makevn/app/app.log" "app startup failed"
  assert_not_exists "${repo}/.makevn/app/app.pid"

  "${rust_cli}" --repo "${repo}" uninstall >/dev/null
}

test_verify_split_commands() {
  local repo="${TMP_ROOT}/verify-split"
  local java_home
  local output
  local pr_output

  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"
  java_home="$(detect_java_home)"

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
mkdir -p target/site/jacoco
printf '<report/>\n' > target/site/jacoco/jacoco.xml
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq"|*" ps -aq db" ) printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"

  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  health=healthy
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"%s"}}}]\n' "${compose_dir}" "${compose_dir}" "${health}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-ut >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-ut-coverage >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-it >/dev/null
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-it-coverage >/dev/null
  output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-ut)"
  pr_output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" pr-verify)"
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" docker-ps-required >/dev/null

  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/pom\.xml verify -Djacoco\.skip=false -DskipITs -DfailIfNoTests=false -Dmaven\.test\.failure\.ignore=false$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/pom\.xml verify -Djacoco\.skip=false -DskipUTs -Dskip\.unit\.tests=true -DfailIfNoTests=false -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml clean verify -Djacoco\.skip=false -DskipITs -DfailIfNoTests=false -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'
  assert_contains "${repo}/.mvnw.log" "JAVA_HOME=${java_home}"
  assert_matches "${repo}/.docker-compose.log" '^docker-compose -f .*/code/boot/src/test/resources/compose/docker-compose\.yml -f .*/code/boot/src/test/resources/compose/docker-compose\.override\.yml ps -aq$'
  [[ "${output}" == *"[ok] "* ]] || fail "expected verify-ut output to include success summary"
  [[ "${pr_output}" == *"[ok] "* ]] || fail "expected pr-verify output to include success summary"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_it_requires_running_services() {
  local repo="${TMP_ROOT}/verify-it-missing-services"
  local java_home
  local output

  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"
  java_home="$(detect_java_home)"

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"

  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  output="$(PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-it 2>&1 || true)"

  [[ "${output}" == *"db"* ]] || fail "expected verify-it failure output to mention missing db service"
  [[ "${output}" == *"Required Docker services are not running or healthy"* ]] || fail "expected verify-it to fail on missing required services"
  [[ ! -f "${repo}/.mvnw.log" ]] || fail "expected verify-it not to invoke Maven when services are missing"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_skips_docker_preflight_without_repo_signal() {
  local repo="${TMP_ROOT}/verify-dev-compose-no-docker-preflight"
  local java_home

  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/docker-compose.yml"
  java_home="$(detect_java_home)"

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
exit 7
EOF
  chmod +x "${repo}/fake-bin/docker-compose"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify >/dev/null

  assert_contains "${repo}/.mvnw.log" "ARGS="
  assert_contains "${repo}/.mvnw.log" " verify"
  assert_not_exists "${repo}/.docker-compose.log"

  # Fresh profile generation must keep workflow expressions out of full verify.
  mkdir -p "${repo}/.github/workflows"
  cat > "${repo}/.github/workflows/verify.yml" <<'EOF'
jobs:
  verify:
    steps:
      - run: mvn -B verify -Damiga-javaformat.baseBranch=${{ github.base_ref }} -Dworkflow-safe=true
EOF
  ${CLI} --repo "${repo}" profile refresh >/dev/null
  : > "${repo}/.mvnw.log"
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify >/dev/null
  assert_contains "${repo}/.mvnw.log" ' verify'
  assert_not_contains "${repo}/.mvnw.log" '-Damiga-javaformat.baseBranch='

  # Existing installations may still have the fragments in a saved profile.
  cat >> "${repo}/.makevn/profile.env" <<'EOF'
MAKEVN_PROFILE_MAVEN_PROP_FLAGS='-Dglobal-safe=true -Dglobal-expression=${{'
MAKEVN_PROFILE_VERIFY_PROP_FLAGS='-Dverify-safe=true -Damiga-javaformat.baseBranch=${{'
EOF
  : > "${repo}/.mvnw.log"
  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify -- -Damiga-javaformat.baseBranch=release/1.x >/dev/null
  assert_contains "${repo}/.mvnw.log" '-Dglobal-safe=true'
  assert_contains "${repo}/.mvnw.log" '-Dverify-safe=true'
  assert_contains "${repo}/.mvnw.log" '-Damiga-javaformat.baseBranch=release/1.x'
  assert_not_contains "${repo}/.mvnw.log" '-Dglobal-expression='
  assert_not_contains "${repo}/.mvnw.log" '${{'
  assert_not_exists "${repo}/.docker-compose.log"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_it_uses_verify_lifecycle_when_verify_workflow_skips_it() {
  local repo="${TMP_ROOT}/verify-it-lifecycle"
  local java_home

  mkdir -p "${repo}/.github/workflows"
  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"
  java_home="$(detect_java_home)"

  cat > "${repo}/.github/workflows/verify.yml" <<'EOF'
jobs:
  verify:
    steps:
      - run: mvn -B -nsu clean verify -DskipITs -DfailIfNoTests=false -Dformat.skip=true
EOF

  ${CLI} --repo "${repo}" init >/dev/null
  ${CLI} --repo "${repo}" profile refresh >/dev/null

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq") printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"
  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"healthy"}}}]\n' "${compose_dir}" "${compose_dir}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-it >/dev/null

  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml verify -DfailIfNoTests=false -Dformat\.skip=true -Djacoco\.skip=false -DskipUTs -Dskip\.unit\.tests=true -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'
  assert_contains "${repo}/.mvnw.log" "JAVA_HOME=${java_home}"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_it_prefers_integration_workflow_when_available() {
  local repo="${TMP_ROOT}/verify-it-workflow"
  local java_home

  mkdir -p "${repo}/.github/workflows"
  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project>\n  <dependencies>\n    <dependency>\n      <groupId>org.testcontainers</groupId>\n      <artifactId>testcontainers</artifactId>\n    </dependency>\n  </dependencies>\n</project>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"
  java_home="$(detect_java_home)"

  cat > "${repo}/.github/workflows/unit.yml" <<'EOF'
jobs:
  unit:
    steps:
      - run: mvn -B clean verify -DskipITs -DfailIfNoTests=false
EOF

  cat > "${repo}/.github/workflows/integration.yml" <<'EOF'
jobs:
  integration:
    steps:
      - run: mvn -B -nsu install -Djacoco.skip=false -Dcoverage.profile=true -DskipUTs -Dskip.unit.tests=true -DfailIfNoTests=false -Dmaven.test.failure.ignore=false
EOF

  ${CLI} --repo "${repo}" init >/dev/null
  ${CLI} --repo "${repo}" profile refresh >/dev/null

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq") printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"
  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
case "$1 ${2:-}" in
  'context show') printf 'testcontainers-fixture\n'; exit 0 ;;
  'context inspect') printf 'unix:///tmp/makevn-fixture.sock\n'; exit 0 ;;
  'info --format')
    [[ "${DOCKER_HOST:-}" == unix:///tmp/makevn-fixture.sock ]]
    printf '28\n'
    exit 0
    ;;
esac
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"healthy"}}}]\n' "${compose_dir}" "${compose_dir}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  DOCKER_HOST= DOCKER_CONTEXT=testcontainers-fixture PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-it >/dev/null

  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/pom\.xml -B -nsu verify -Djacoco\.skip=false -Dcoverage\.profile=true -DskipUTs -Dskip\.unit\.tests=true -DfailIfNoTests=false -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'
  assert_contains "${repo}/.mvnw.log" "JAVA_HOME=${java_home}"
  assert_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS=TRUE"

  cat > "${repo}/.github/workflows/integration.yml" <<'EOF'
jobs:
  integration:
    steps:
      - run: mvn -B verify -DskipUTs -Damiga-javaformat.baseBranch=${{ github.base_ref }} -Dci-only=true
EOF
  ${CLI} --repo "${repo}" profile refresh >/dev/null
  assert_not_contains "${repo}/.makevn/profile.env" '${{'
  cat >> "${repo}/.makevn/profile.env" <<'EOF'
MAKEVN_PROFILE_VERIFY_PROP_FLAGS='-Dkeep-local=true -Damiga-javaformat.baseBranch=${{'
MAKEVN_PROFILE_COVERAGE_PROP_FLAGS='-Djacoco.skip=${{'
EOF
  : > "${repo}/.mvnw.log"
  DOCKER_HOST= DOCKER_CONTEXT=testcontainers-fixture PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify-it >/dev/null
  assert_contains "${repo}/.mvnw.log" '-Dkeep-local=true'
  assert_contains "${repo}/.mvnw.log" '-Djacoco.skip=false'
  assert_not_contains "${repo}/.mvnw.log" '-Damiga-javaformat.baseBranch='
  assert_not_contains "${repo}/.mvnw.log" '-Dci-only=true'
  assert_not_contains "${repo}/.mvnw.log" '${{'

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_respects_local_containers_config() {
  local repo="${TMP_ROOT}/verify-local-containers-config"
  local java_home

  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  java_home="$(detect_java_home)"

  ${CLI} --repo "${repo}" init >/dev/null

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
MAKEVN_LOCAL_CONTAINERS=""
EOF

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq") printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"
  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"healthy"}}}]\n' "${compose_dir}" "${compose_dir}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify >/dev/null
  assert_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS="
  assert_not_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS=TRUE"

  rm -f "${repo}/.mvnw.log"
  LOCAL_CONTAINERS=FALSE PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify >/dev/null
  assert_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS=FALSE"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_leaves_local_containers_unset_without_repo_signal() {
  local repo="${TMP_ROOT}/verify-local-containers-unset"
  local java_home

  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  java_home="$(detect_java_home)"

  ${CLI} --repo "${repo}" init >/dev/null

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"

  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq") printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"
  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"healthy"}}}]\n' "${compose_dir}" "${compose_dir}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  PATH="${repo}/fake-bin:${PATH}" ${CLI} --repo "${repo}" verify >/dev/null
  assert_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS="
  assert_not_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS=TRUE"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_command() {
  local repo="${TMP_ROOT}/verify-changes"
  local java_home
  local output

  mkdir -p "${repo}/module-a/src/test/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"

  cat > "${repo}/module-a/src/test/java/com/example/ChangedTest.java" <<'EOF'
package com.example;

class ChangedTest {}
EOF

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  printf '// local change\n' >> "${repo}/module-a/src/test/java/com/example/ChangedTest.java"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS-unset}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
MAKEVN_LOCAL_CONTAINERS="TRUE"
EOF

  output="$(${CLI} --repo "${repo}" verify-changes --exhaustive)"

  [[ "${output}" == *"[ok] "* ]] || fail "expected verify-changes output to include success summary"
  assert_matches "${repo}/.mvnw.log" '^ARGS=-nsu -f .*/pom\.xml -pl module-a -am verify -Djacoco\.skip=false -DskipTests=false -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'
  assert_contains "${repo}/.mvnw.log" "JAVA_HOME=${java_home}"
  assert_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS=TRUE"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_preview_command() {
  local repo="${TMP_ROOT}/verify-changes-preview"
  local java_home
  local output

  mkdir -p "${repo}/module-a/src/test/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"

  cat > "${repo}/module-a/src/test/java/com/example/ChangedTest.java" <<'EOF'
package com.example;

class ChangedTest {}
EOF

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  printf '// local change\n' >> "${repo}/module-a/src/test/java/com/example/ChangedTest.java"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"

  [[ "${output}" == *"strategy: run verify for affected modules"* ]] || fail "expected preview output to describe selected-test strategy"
  [[ "${output}" == *"tests: com.example.ChangedTest"* ]] || fail "expected preview output to include selected tests"
  [[ -f "${repo}/.makevn/verify-changes-plan.env" ]] || fail "expected preview to persist a verify-changes plan"
  [[ ! -f "${repo}/.mvnw.log" ]] || fail "preview must not invoke Maven"

  cp "${repo}/.makevn/verify-changes-plan.env" "${TMP_ROOT}/preview-plan-before-inspection"
  cp "${repo}/.makevn/impact.json" "${TMP_ROOT}/preview-impact-before-inspection"
  MAKEVN_MCP_INSPECTION=1 ${CLI} --repo "${repo}" verify-changes-preview --exhaustive >/dev/null
  MAKEVN_MCP_INSPECTION=1 ${CLI} --repo "${repo}" doctor --compact >/dev/null
  cmp "${TMP_ROOT}/preview-plan-before-inspection" "${repo}/.makevn/verify-changes-plan.env" || fail "inspection replaced the verification plan"
  cmp "${TMP_ROOT}/preview-impact-before-inspection" "${repo}/.makevn/impact.json" || fail "inspection replaced impact state"

  ${CLI} --repo "${repo}" verify-changes --exhaustive >/dev/null

  [[ ! -f "${repo}/.makevn/verify-changes-plan.env" ]] || fail "expected verify-changes to clear the cached preview plan"
  assert_matches "${repo}/.mvnw.log" '^ARGS=-nsu -f .*/pom\.xml -pl module-a -am verify -Djacoco\.skip=false -DskipTests=false -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_excludes_checked_out_release_candidate() {
  local repo="${TMP_ROOT}/verify-changes-release-candidate"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Baseline {}\n' > "${repo}/module-a/src/main/java/com/example/Baseline.java"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main baseline' >/dev/null
  git -C "${repo}" checkout -b release/1.0 >/dev/null
  printf 'class ReleaseOnly {}\n' > "${repo}/module-a/src/main/java/com/example/ReleaseOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'release work' >/dev/null

  ${CLI} --repo "${repo}" init >/dev/null
  output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"

  [[ "${output}" == *"compare against: main...HEAD"* ]] \
    || fail "expected checked-out release branch to use main as its parent, got: ${output}"
  [[ "${output}" == *"production files: 1"* && "${output}" == *"ReleaseOnly"* ]] \
    || fail "expected committed release changes to be selected, got: ${output}"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_detached_worktree_scope() {
  local repo="${TMP_ROOT}/verify-changes-detached"
  local worktree="${TMP_ROOT}/verify-changes-detached-worktree"
  local output

  mkdir -p "${repo}/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Baseline {}\n' > "${repo}/src/main/java/com/example/Baseline.java"
  git init --initial-branch=develop "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'baseline' >/dev/null
  git -C "${repo}" checkout -b feature >/dev/null
  printf 'class Feature {}\n' > "${repo}/src/main/java/com/example/Feature.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'feature' >/dev/null
  git -C "${repo}" worktree add --detach "${worktree}" HEAD >/dev/null
  ${CLI} --repo "${worktree}" init >/dev/null
  output="$(${CLI} --repo "${worktree}" verify-changes-preview --exhaustive)"
  [[ "${output}" == *"compare against: develop...HEAD"* && "${output}" == *"production files: 1"* ]] \
    || fail "expected detached worktree to include committed feature change: ${output}"

  git -C "${repo}" branch -D develop >/dev/null
  if output="$(${CLI} --repo "${worktree}" verify-changes-preview --exhaustive 2>&1)"; then
    fail "expected detached worktree without parent ref to reject unknown scope: ${output}"
  fi
  [[ "${output}" == *"Cannot determine changed-code scope"* ]] \
    || fail "expected unknown detached scope diagnostic: ${output}"
}

test_verify_changes_uses_hotfix_parent_branch() {
  local repo="${TMP_ROOT}/verify-changes-hotfix-parent"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Baseline {}\n' > "${repo}/module-a/src/main/java/com/example/Baseline.java"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main baseline' >/dev/null

  git -C "${repo}" checkout -b develop >/dev/null
  printf 'class DevelopOnly {}\n' > "${repo}/module-a/src/main/java/com/example/DevelopOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'develop work' >/dev/null

  git -C "${repo}" checkout main >/dev/null
  git -C "${repo}" checkout -b hotfix/issue-123 >/dev/null
  printf 'class HotfixOnly {}\n' > "${repo}/module-a/src/main/java/com/example/HotfixOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'hotfix work' >/dev/null

  ${CLI} --repo "${repo}" init >/dev/null
  output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"

  [[ "${output}" == *"compare against: main...HEAD"* ]] \
    || fail "expected a hotfix to compare against main, got: ${output}"
  [[ "${output}" == *"production files: 1"* ]] \
    || fail "expected only the feature production file, got: ${output}"
  [[ "${output}" == *"HotfixOnly"* ]] \
    || fail "expected hotfix class in selection, got: ${output}"
  [[ "${output}" != *"DevelopOnly"* ]] \
    || fail "develop-only work must not be selected for a hotfix: ${output}"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_uses_develop_after_it_advances() {
  local repo="${TMP_ROOT}/verify-changes-develop-parent"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Baseline {}\n' > "${repo}/module-a/src/main/java/com/example/Baseline.java"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main baseline' >/dev/null

  git -C "${repo}" checkout -b develop >/dev/null
  printf 'class DevelopBase {}\n' > "${repo}/module-a/src/main/java/com/example/DevelopBase.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'develop base' >/dev/null

  git -C "${repo}" checkout -b feature/issue-456
  printf 'class FeatureOnly {}\n' > "${repo}/module-a/src/main/java/com/example/FeatureOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'feature work' >/dev/null

  git -C "${repo}" checkout develop >/dev/null
  printf 'class DevelopAfterFork {}\n' > "${repo}/module-a/src/main/java/com/example/DevelopAfterFork.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'develop after fork' >/dev/null
  git -C "${repo}" checkout feature/issue-456 >/dev/null

  ${CLI} --repo "${repo}" init >/dev/null
  output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"

  [[ "${output}" == *"compare against: develop...HEAD"* ]] \
    || fail "expected a feature to retain develop as its parent, got: ${output}"
  [[ "${output}" == *"production files: 1"* ]] \
    || fail "expected only the feature production file, got: ${output}"
  [[ "${output}" == *"FeatureOnly"* ]] \
    || fail "expected feature class in selection, got: ${output}"
  [[ "${output}" != *"DevelopBase"* && "${output}" != *"DevelopAfterFork"* ]] \
    || fail "develop work must not be selected for the feature: ${output}"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_preserves_first_parent_after_sync_merge() {
  local repo="${TMP_ROOT}/verify-changes-first-parent-after-sync"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Baseline {}\n' > "${repo}/module-a/src/main/java/com/example/Baseline.java"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main baseline' >/dev/null
  git -C "${repo}" checkout -b develop >/dev/null
  printf 'class DevelopBase {}\n' > "${repo}/module-a/src/main/java/com/example/DevelopBase.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'develop base' >/dev/null
  git -C "${repo}" checkout -b feature/issue-789 >/dev/null
  printf 'class FeatureOnly {}\n' > "${repo}/module-a/src/main/java/com/example/FeatureOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'feature work' >/dev/null
  git -C "${repo}" checkout main >/dev/null
  printf 'class MainSyncOnly {}\n' > "${repo}/module-a/src/main/java/com/example/MainSyncOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main sync work' >/dev/null
  git -C "${repo}" checkout feature/issue-789 >/dev/null
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' merge --no-ff main -m 'Merge main into feature' >/dev/null

  ${CLI} --repo "${repo}" init >/dev/null
  output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"

  grep -Fq 'compare against: develop...HEAD' <<< "${output}" \
    || fail "expected the first-parent develop base after sync merge, got: ${output}"
  [[ "${output}" == *"FeatureOnly"* && "${output}" != *"MainSyncOnly"* ]] \
    || fail "merged main work must not be selected for the feature: ${output}"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_ignores_reverted_first_parent_paths() {
  local repo="${TMP_ROOT}/verify-changes-reverted-first-parent-paths"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Baseline {}\n' > "${repo}/module-a/src/main/java/com/example/Baseline.java"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main baseline' >/dev/null
  git -C "${repo}" checkout -b develop >/dev/null
  printf 'class DevelopOnly {}\n' > "${repo}/module-a/src/main/java/com/example/DevelopOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'develop work' >/dev/null
  git -C "${repo}" checkout -b feature/issue-901 >/dev/null
  printf 'class RevertedFeature {}\n' > "${repo}/module-a/src/main/java/com/example/RevertedFeature.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'feature work' >/dev/null
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' revert --no-edit HEAD >/dev/null

  ${CLI} --repo "${repo}" init >/dev/null
  output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"

  [[ "${output}" == *"compare against: develop...HEAD"* ]] \
    || fail "expected develop as the parent, got: ${output}"
  [[ "${output}" == *"strategy: skip"* ]] \
    || fail "expected reverted first-parent paths to be excluded, got: ${output}"
  [[ "${output}" != *"RevertedFeature"* ]] \
    || fail "reverted feature path must not be selected: ${output}"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_keeps_post_merge_first_parent_edits() {
  local repo="${TMP_ROOT}/verify-changes-post-merge-edits"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Baseline {}\n' > "${repo}/module-a/src/main/java/com/example/Baseline.java"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main baseline' >/dev/null
  git -C "${repo}" checkout -b develop >/dev/null
  printf 'class DevelopOnly {}\n' > "${repo}/module-a/src/main/java/com/example/DevelopOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'develop work' >/dev/null
  git -C "${repo}" checkout -b feature/issue-903 >/dev/null
  git -C "${repo}" checkout main >/dev/null
  printf 'class Imported {}\n' > "${repo}/module-a/src/main/java/com/example/Imported.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main import' >/dev/null
  git -C "${repo}" checkout feature/issue-903 >/dev/null
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' merge --no-ff main -m 'Merge main into feature' >/dev/null
  printf '// feature edit\n' >> "${repo}/module-a/src/main/java/com/example/Imported.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'feature edits import' >/dev/null

  ${CLI} --repo "${repo}" init >/dev/null
  output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"

  [[ "${output}" == *"production files: 1"* && "${output}" == *"Imported"* ]] \
    || fail "expected post-merge first-parent edit to be selected, got: ${output}"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_keeps_merge_resolution_paths() {
  local repo="${TMP_ROOT}/verify-changes-merge-resolution"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Shared { int value() { return 0; } }\n' > "${repo}/module-a/src/main/java/com/example/Shared.java"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main baseline' >/dev/null
  git -C "${repo}" checkout -b develop >/dev/null
  printf 'class DevelopOnly {}\n' > "${repo}/module-a/src/main/java/com/example/DevelopOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'develop work' >/dev/null
  git -C "${repo}" checkout -b feature/issue-904 >/dev/null
  perl -0pi -e 's/return 0/return 1/' "${repo}/module-a/src/main/java/com/example/Shared.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'feature work' >/dev/null
  git -C "${repo}" checkout main >/dev/null
  perl -0pi -e 's/return 0/return 2/' "${repo}/module-a/src/main/java/com/example/Shared.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main work' >/dev/null
  git -C "${repo}" checkout feature/issue-904 >/dev/null
  git -C "${repo}" merge --no-ff main -m 'Merge main into feature' >/dev/null 2>&1 || true
  printf 'class Shared { int value() { return 3; } }\n' > "${repo}/module-a/src/main/java/com/example/Shared.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'Resolve merge' >/dev/null

  ${CLI} --repo "${repo}" init >/dev/null
  output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"

  [[ "${output}" == *"production files: 1"* && "${output}" == *"Shared"* ]] \
    || fail "expected merge resolution path to be selected, got: ${output}"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_verify_changes_modules_local_containers() (
  unset LOCAL_CONTAINERS MAKEVN_LOCAL_CONTAINERS
  local repo="${TMP_ROOT}/verify-changes-local-containers"
  local java_home
  local scenario expected

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'class Changed {}\n' > "${repo}/module-a/src/main/java/com/example/Changed.java"
  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  printf '// change\n' >> "${repo}/module-a/src/main/java/com/example/Changed.java"
  ${CLI} --repo "${repo}" doctor >/dev/null
  ${CLI} --repo "${repo}" init >/dev/null
  java_home="$(detect_java_home)"
  printf 'MAKEVN_JAVA_HOME="%s"\n' "${java_home}" > "${repo}/.makevn/config"
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ ${LOCAL_CONTAINERS+x} ]]; then
  printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS}" > .mvnw.log
else
  printf 'LOCAL_CONTAINERS=__UNSET__\n' > .mvnw.log
fi
printf 'ARGS=%s\n' "$*" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"

  for scenario in profile config override empty_config empty_override unset cached_override cached_config; do
    unset LOCAL_CONTAINERS
    printf 'MAKEVN_JAVA_HOME="%s"\n' "${java_home}" > "${repo}/.makevn/config"
    printf 'MAKEVN_PROFILE_VERIFY_IT_LOCAL_CONTAINERS=TRUE\n' > "${repo}/.makevn/profile.env"
    expected=TRUE
    case "${scenario}" in
      config)
        printf 'MAKEVN_LOCAL_CONTAINERS=FALSE\n' >> "${repo}/.makevn/config"
        expected=FALSE ;;
      override)
        export LOCAL_CONTAINERS=FALSE
        expected=FALSE ;;
      empty_config)
        printf 'MAKEVN_LOCAL_CONTAINERS=""\n' >> "${repo}/.makevn/config"
        expected=__UNSET__ ;;
      empty_override)
        export LOCAL_CONTAINERS=""
        expected="" ;;
      unset)
        printf 'MAKEVN_PROFILE_VERIFY_IT_LOCAL_CONTAINERS=""\n' > "${repo}/.makevn/profile.env"
        expected=__UNSET__ ;;
      cached_override)
        ${CLI} --repo "${repo}" verify-changes-preview --exhaustive >/dev/null
        export LOCAL_CONTAINERS=FALSE
        expected=FALSE ;;
      cached_config)
        ${CLI} --repo "${repo}" verify-changes-preview --exhaustive >/dev/null
        printf 'MAKEVN_LOCAL_CONTAINERS=FALSE\n' >> "${repo}/.makevn/config"
        expected=FALSE ;;
    esac
    ${CLI} --repo "${repo}" verify-changes --exhaustive >/dev/null
    assert_contains "${repo}/.mvnw.log" "LOCAL_CONTAINERS=${expected}"
    assert_contains "${repo}/.mvnw.log" "-pl module-a -am verify"
  done
)

test_verify_changes_focused_command() {
  local repo="${TMP_ROOT}/verify-changes-focused" java_home output
  mkdir -p "${repo}/client/src/main/java/example" "${repo}/boot/src/test/java/example"
  printf '<project><groupId>example</groupId><artifactId>root</artifactId><version>1</version><packaging>pom</packaging><modules><module>client</module><module>boot</module></modules></project>\n' > "${repo}/pom.xml"
  printf '<project><parent><groupId>example</groupId><artifactId>root</artifactId><version>1</version></parent><artifactId>client</artifactId></project>\n' > "${repo}/client/pom.xml"
  printf '<project><parent><groupId>example</groupId><artifactId>root</artifactId><version>1</version></parent><artifactId>boot</artifactId></project>\n' > "${repo}/boot/pom.xml"
  printf 'class Owner {}\n' > "${repo}/client/src/main/java/example/Owner.java"
  printf 'class OwnersIT {}\n' > "${repo}/boot/src/test/java/example/OwnersIT.java"
  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name=Test -c user.email=test@example.com commit -qm base
  printf '// changed\n' >> "${repo}/client/src/main/java/example/Owner.java"
  printf '// changed\n' >> "${repo}/boot/src/test/java/example/OwnersIT.java"
  ${CLI} --repo "${repo}" init >/dev/null
  java_home="$(detect_java_home)"
  printf 'MAKEVN_JAVA_HOME="%s"\n' "${java_home}" > "${repo}/.makevn/config"
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> .mvnw.log
if [[ "$*" == *' package '* ]]; then touch .fresh-artifacts; fi
if [[ "$*" == *' verify '* ]]; then [[ -f .fresh-artifacts ]] || exit 44; fi
if [[ "$*" == *'-pl boot,client -am verify '* && ! -f .missing-reports ]]; then
  mkdir -p boot/target/failsafe-reports
  printf '<testsuite><testcase classname="example.OwnersIT" name="works"/></testsuite>' > boot/target/failsafe-reports/TEST-example.OwnersIT.xml
fi
EOF
  chmod +x "${repo}/mvnw"
  output="$(${CLI} --repo "${repo}" verify-changes-preview)"
  [[ "${output}" == *'mode: focused'* ]] || fail 'missing focused preview label'
  [[ "${output}" == *'complete suites in selected modules and dependencies together with -am'* ]] || fail 'missing reactor suite scope'
  [[ "${output}" == *'boot,client plus dependencies: package without UT/IT'* ]] || fail 'missing production suite'
  [[ ! -f "${repo}/.mvnw.log" ]] || fail 'focused preview executed Maven'
  mkdir -p "${repo}/.makevn/logs"
  printf 'previous prepare diagnostic\n' > "${repo}/.makevn/logs/verify-changes-1.log"
  chmod 444 "${repo}/.makevn/logs/verify-changes-1.log"
  ${CLI} --repo "${repo}" verify-changes >/dev/null
  assert_contains "${repo}/.mvnw.log" '-pl boot,client -am package -DskipTests=true -DskipUTs=true -DskipITs=true'
  assert_contains "${repo}/.mvnw.log" '-pl boot,client -am verify -DskipTests=false -DskipUTs=false -DskipITs=false'
  assert_contains "${repo}/.makevn/logs/verify-changes-1.log.previous" 'previous prepare diagnostic'
  local before_log_failure
  before_log_failure="$(wc -l < "${repo}/.mvnw.log")"
  rm "${repo}/.makevn/logs/verify-changes-1.log"
  mkdir "${repo}/.makevn/logs/verify-changes-1.log"
  if output="$(${CLI} --repo "${repo}" verify-changes 2>&1)"; then
    fail 'nonregular log accepted'
  fi
  [[ "${output}" == *'Cannot prepare log'* ]] || fail 'missing prepare log diagnostic'
  [[ "${output}" != *'test prepare dependencies'* ]] || fail 'wrong fallback phase title'
  [[ "$(wc -l < "${repo}/.mvnw.log")" == "${before_log_failure}" ]] || fail 'Maven launched after log failure'
  rmdir "${repo}/.makevn/logs/verify-changes-1.log"
  touch "${repo}/.missing-reports"
  if output="$(${CLI} --repo "${repo}" verify-changes 2>&1)"; then
    fail 'stale test evidence accepted'
  fi
  [[ "${output}" == *'No fresh executed-test evidence'* ]] || fail 'missing report diagnostic'
  local before
  before="$(wc -l < "${repo}/.mvnw.log")"
  printf '<project><properties><unknown.version>2</unknown.version></properties><modules><module>client</module><module>boot</module></modules></project>\n' > "${repo}/pom.xml"
  if output="$(${CLI} --repo "${repo}" verify-changes 2>&1)"; then
    fail 'unknown focused impact silently broadened'
  fi
  [[ "${output}" == *'use --exhaustive'* ]] || fail 'missing explicit exhaustive recommendation'
  [[ "$(wc -l < "${repo}/.mvnw.log")" == "${before}" ]] || fail 'unknown impact executed Maven'
  ${CLI} --repo "${repo}" verify-changes --exhaustive >/dev/null
}

test_verify_changes_nested_maven_base_strips_git_prefix() {
  local repo="${TMP_ROOT}/verify-changes-nested-maven-base"
  local code_repo="${repo}/code"
  local java_home

  mkdir -p "${code_repo}/boot/src/main/java/com/example"
  mkdir -p "${code_repo}/jacoco-report-aggregate"
  printf '<project/>\n' > "${code_repo}/pom.xml"
  java_home="$(detect_java_home)"

  cat > "${code_repo}/boot/src/main/java/com/example/Changed.java" <<'EOF'
package com.example;

class Changed {}
EOF

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  printf '// local change\n' >> "${code_repo}/boot/src/main/java/com/example/Changed.java"

  ${CLI} --repo "${repo}" init >/dev/null
  cat > "${code_repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[[ -f .mvn/wrapper/maven-wrapper.properties ]] || exit 42
printf 'CWD=%s\n' "$PWD" >> .mvnw.log
printf 'LOCAL_CONTAINERS=%s\n' "${LOCAL_CONTAINERS:-}" >> .mvnw.log
printf 'ARGS=%s\n' "$*" >> .mvnw.log
EOF
  chmod +x "${code_repo}/mvnw"
  mkdir -p "${code_repo}/.mvn/wrapper"
  printf 'distributionUrl=unused\n' > "${code_repo}/.mvn/wrapper/maven-wrapper.properties"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
MAKEVN_LOCAL_CONTAINERS="TRUE"
EOF

  ${CLI} --repo "${code_repo}" verify-changes --exhaustive >/dev/null

  assert_matches "${code_repo}/.mvnw.log" '^CWD=.*/verify-changes-nested-maven-base/code$'
  assert_contains "${code_repo}/.mvnw.log" 'LOCAL_CONTAINERS=TRUE'
  assert_matches "${code_repo}/.mvnw.log" '^ARGS=-nsu -f .*/code/pom\.xml -pl boot -am verify -Djacoco\.skip=false -DskipTests=false -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_coverage_changes_ignores_reverted_first_parent_paths() {
  local repo="${TMP_ROOT}/coverage-changes-reverted-first-parent-paths"
  local output
  local verify_output
  local coverage_script="${ROOT_DIR}/libexec/makevn/coverage/changes.sh"
  local feature_commit=""

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  mkdir -p "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate"
  printf '<project/>\n' > "${repo}/pom.xml"
  cat > "${repo}/module-a/src/main/java/com/example/Shared.java" <<'EOF'
package com.example;

// baseline
class Shared {
  int value() { return 0; }
}
EOF
  printf '<html></html>\n' > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/index.html"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main baseline' >/dev/null
  git -C "${repo}" checkout -b develop >/dev/null
  printf 'class DevelopOnly {}\n' > "${repo}/module-a/src/main/java/com/example/DevelopOnly.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'develop work' >/dev/null
  git -C "${repo}" checkout -b feature/issue-902 >/dev/null
  printf '\nclass RevertedFeature {}\n' >> "${repo}/module-a/src/main/java/com/example/Shared.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'feature work' >/dev/null
  feature_commit="$(git -C "${repo}" rev-parse HEAD)"
  git -C "${repo}" checkout main >/dev/null
  perl -0pi -e 's#// baseline#// secondary-one#' "${repo}/module-a/src/main/java/com/example/Shared.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main secondary work one' >/dev/null
  git -C "${repo}" checkout feature/issue-902 >/dev/null
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' merge --no-ff main -m 'Merge main into feature one' >/dev/null
  git -C "${repo}" checkout main >/dev/null
  perl -0pi -e 's#class Shared \{#// secondary-two\nclass Shared {#' "${repo}/module-a/src/main/java/com/example/Shared.java"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'main secondary work two' >/dev/null
  git -C "${repo}" checkout feature/issue-902 >/dev/null
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' merge --no-ff main -m 'Merge main into feature two' >/dev/null
  if ! git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' revert --no-edit "${feature_commit}" >/dev/null 2>&1; then
    printf 'class Shared { // secondary-one\n// secondary two\n' > "${repo}/module-a/src/main/java/com/example/Shared.java"
    git -C "${repo}" add .
    git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'revert feature work' >/dev/null
  fi

  ${CLI} --repo "${repo}" init >/dev/null
  verify_output="$(${CLI} --repo "${repo}" verify-changes-preview --exhaustive)"
  output="$(cd "${repo}" && BASE_PATH=. MAKEVN_COVERAGE_FIRST_PARENT_ONLY=1 bash "${coverage_script}" jacoco-report-aggregate/target/site/jacoco-aggregate develop...HEAD 90 2>&1)"

  [[ "${verify_output}" == *"strategy: skip"* ]] \
    || fail "expected reverted first-parent path to be excluded from verify-changes, got: ${verify_output}"
  [[ "${output}" == *"No modified production Java files"* ]] \
    || fail "expected reverted first-parent path to be excluded from coverage, got: ${output}"
}

test_unclassified_build_change_requires_explicit_exhaustive() {
  local repo="${TMP_ROOT}/unknown-build-change" java_home output
  mkdir -p "${repo}/.mvn"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'initial\n' > "${repo}/.mvn/maven.config"
  git init -q "${repo}"
  git -C "${repo}" add .
  git -C "${repo}" -c user.name=Test -c user.email=test@example.com commit -qm base
  printf 'changed\n' >> "${repo}/.mvn/maven.config"
  ${CLI} --repo "${repo}" init >/dev/null
  java_home="$(detect_java_home)"
  printf 'MAKEVN_JAVA_HOME="%s"\n' "${java_home}" > "${repo}/.makevn/config"
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"
  if output="$(${CLI} --repo "${repo}" verify-changes 2>&1)"; then fail 'unclassified build change skipped'; fi
  [[ "${output}" == *'use --exhaustive'* ]] || fail 'missing broad-run recommendation'
  [[ ! -f "${repo}/.mvnw.log" ]] || fail 'unknown focus executed Maven'
  ${CLI} --repo "${repo}" verify-changes --exhaustive >/dev/null
  assert_contains "${repo}/.mvnw.log" 'verify'
}

test_coverage_rejects_old_global_after_scoped_verification() {
  local repo="${TMP_ROOT}/coverage-stale-global" report output
  report="${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate"
  mkdir -p "${report}" "${repo}/.makevn"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf '<html/>\n' > "${report}/index.html"
  cat > "${report}/jacoco.csv" <<'EOF'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,example,Owner,0,10,0,0,0,1,0,1,0,1
EOF
  touch "${repo}/.makevn/verify-changes-started"
  python3 - "${report}/jacoco.csv" <<'PY'
import os, sys
os.utime(sys.argv[1], (1, 1))
PY
  if output="$(${CLI} --repo "${repo}" coverage 2>&1)"; then fail 'stale global report passed'; fi
  [[ "${output}" == *'Global coverage is older'* ]] || fail 'missing freshness diagnostic'
  [[ "${output}" != *'Quality gate conditions met'* ]] || fail 'stale global gate evaluated'
  touch "${report}/jacoco.csv"
  output="$(${CLI} --repo "${repo}" coverage)"
  [[ "${output}" == *'Quality gate conditions met'* ]] || fail 'fresh global report rejected'
}

test_coverage_changes_command() {
  local repo="${TMP_ROOT}/coverage-changes"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  mkdir -p "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/com.example"
  printf '<project/>\n' > "${repo}/pom.xml"

  cat > "${repo}/module-a/src/main/java/com/example/Changed.java" <<'EOF'
package com.example;

class Changed {
  int value() {
    return 0;
  }
}
EOF

  cat > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/com.example/Changed.java.html" <<'EOF'
<html><body>
<span class="fc" id="L5">    return 1;</span>
</body></html>
EOF

  cat > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/jacoco.csv" <<'EOF'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,com.example,Changed,0,10,0,0,0,1,0,1,0,1
EOF
  printf '<html></html>\n' > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/index.html"

  git init --initial-branch=main --object-format=sha256 "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  perl -0pi -e 's/return 0;/return 1;/' "${repo}/module-a/src/main/java/com/example/Changed.java"

  output="$(${CLI} --repo "${repo}" coverage-changes --threshold 90)"

  [[ "${output}" == *"✓  changed lines    100.00%  1/1"* ]] \
    || fail "expected coverage-changes output to pass incremental coverage"
  [[ "${output}" == *"Quality gate conditions met"* ]] \
    || fail "expected coverage-changes output to include overall quality gate"
}

test_coverage_changes_root_module() {
  local repo="${TMP_ROOT}/coverage-changes-root" output report
  report="${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate"
  mkdir -p "${repo}/src/main/java/com/example" "${report}/com.example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'package com.example;\nclass Root {\n  int value() { return 0; }\n}\n' > "${repo}/src/main/java/com/example/Root.java"
  printf '<span class="fc" id="L3">  int value() { return 1; }</span>\n' > "${report}/com.example/Root.java.html"
  printf 'GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED\nmakevn,com.example,Root,0,10,0,0,0,1,0,1,0,1\n' > "${report}/jacoco.csv"
  printf 'class DefaultRoot {\n  int value() { return 0; }\n}\n' > "${repo}/src/main/java/DefaultRoot.java"
  printf '<span class="fc" id="L2">  int value() { return 1; }</span>\n' > "${report}/DefaultRoot.java.html"
  printf 'makevn,,DefaultRoot,0,10,0,0,0,1,0,1,0,1\n' >> "${report}/jacoco.csv"
  printf '<html></html>\n' > "${report}/index.html"
  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m init >/dev/null
  perl -0pi -e 's/return 0;/return 1;/' "${repo}/src/main/java/com/example/Root.java"
  perl -0pi -e 's/return 0;/return 1;/' "${repo}/src/main/java/DefaultRoot.java"
  output="$(${CLI} --repo "${repo}" coverage-changes --threshold 90)"
  [[ "${output}" == *"✓  changed lines    100.00%  2/2"* ]] || fail "expected coverage for root module changed lines"
  [[ "${output}" == *"classes 2"* ]] || fail "expected coverage for both packaged and default-package classes"
}

test_coverage_changes_fails_changed_module_gate() {
  local repo="${TMP_ROOT}/coverage-changes-module-gate"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  mkdir -p "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/com.example"
  printf '<project/>\n' > "${repo}/pom.xml"

  cat > "${repo}/module-a/src/main/java/com/example/Changed.java" <<'EOF'
package com.example;

class Changed {
  int value() {
    int oldUntouchedLine = 0;
    return 0;
  }
}
EOF

  cat > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/com.example/Changed.java.html" <<'EOF'
<html><body>
<span class="nc" id="L5">    int oldUntouchedLine = 0;</span>
<span class="fc" id="L6">    return 1;</span>
</body></html>
EOF

  cat > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/jacoco.csv" <<'EOF'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
root/module-a,com.example,Changed,50,50,0,0,1,1,0,1,0,1
EOF
  printf '<html></html>\n' > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/index.html"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  perl -0pi -e 's/return 0;/return 1;/' "${repo}/module-a/src/main/java/com/example/Changed.java"

  output="$(${CLI} --repo "${repo}" coverage-changes --threshold 90 2>&1 || true)"

  [[ "${output}" == *"✓  changed lines    100.00%  1/1"* ]] \
    || fail "expected line-level incremental coverage to pass"
  [[ "${output}" == *"✗  module-a"* && "${output}" == *"50.00%"* ]] \
    || fail "expected changed module coverage to report failing module"
  [[ "${output}" == *"├  Top offenders"* ]] \
    || fail "expected changed module coverage to include top offenders"
  [[ "${output}" == *"changed module coverage gate not met"* ]] \
    || fail "expected coverage-changes to fail the changed module gate"
}

test_coverage_changes_fails_empty_jacoco_report() {
  local repo="${TMP_ROOT}/coverage-changes-empty-report"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  mkdir -p "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate"
  printf '<project/>\n' > "${repo}/pom.xml"
  cat > "${repo}/module-a/src/main/java/com/example/Changed.java" <<'EOF'
package com.example;

class Changed {}
EOF
  printf '<html></html>\n' > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/index.html"
  cat > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/jacoco.csv" <<'EOF'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
EOF

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  printf '// local change\n' >> "${repo}/module-a/src/main/java/com/example/Changed.java"

  output="$(${CLI} --repo "${repo}" coverage-changes 2>&1 || true)"

  [[ "${output}" == *"JaCoCo report contains no classes or execution data"* ]] \
    || fail "expected coverage-changes to fail with empty JaCoCo report message"
  [[ "${output}" == *"makevn profile refresh"* ]] \
    || fail "expected coverage-changes empty report message to recommend profile refresh"
  [[ "${output}" != *"Coverage: 0.00 %"* ]] \
    || fail "expected coverage-changes not to report an empty JaCoCo report as 0 percent coverage"
}

test_coverage_changes_report_generation_uses_coverage_flags() {
  local repo="${TMP_ROOT}/coverage-changes-report-flags"
  local java_home
  local output

  mkdir -p "${repo}/.github/workflows"
  mkdir -p "${repo}/module-a/src/main/java/com/example"
  mkdir -p "${repo}/jacoco-report-aggregate/target"
  printf '<project/>\n' > "${repo}/pom.xml"
  cat > "${repo}/.github/workflows/test.yml" <<'EOF'
jobs:
  test:
    steps:
      - run: mvn -B clean verify -Djacoco.skip=false -Damiga.jacoco -DskipITs
EOF
  cat > "${repo}/module-a/src/main/java/com/example/Changed.java" <<'EOF'
package com.example;

class Changed {
  int value() {
    return 0;
  }
}
EOF
  java_home="$(detect_java_home)"
  mkdir -p "${repo}/.makevn"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
mkdir -p jacoco-report-aggregate/target/site/jacoco-aggregate/com.example
printf '<html></html>\n' > jacoco-report-aggregate/target/site/jacoco-aggregate/index.html
cat > jacoco-report-aggregate/target/site/jacoco-aggregate/com.example/Changed.java.html <<'HTML'
<html><body>
<span class="fc" id="L5">    return 1;</span>
</body></html>
HTML
cat > jacoco-report-aggregate/target/site/jacoco-aggregate/jacoco.csv <<'CSV'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,com.example,Changed,0,10,0,0,0,1,0,1,0,1
CSV
EOF
  chmod +x "${repo}/mvnw"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  perl -0pi -e 's/return 0;/return 1;/' "${repo}/module-a/src/main/java/com/example/Changed.java"

  ${CLI} --repo "${repo}" doctor >/dev/null
  output="$(${CLI} --repo "${repo}" coverage-changes --threshold 90)"

  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -nsu -f .*/pom\.xml jacoco:report-aggregate -pl jacoco-report-aggregate -Djacoco\.skip=false -Damiga\.jacoco -Dmaven\.build\.cache\.enabled=false$'
  [[ "${output}" == *"Coverage report not found; attempting jacoco:report-aggregate"* ]] \
    || fail "expected coverage-changes to generate the missing aggregate report"
  [[ "${output}" == *"Quality gate conditions met"* ]] \
    || fail "expected coverage-changes to pass after generating report with coverage flags"
}

test_coverage_changes_ignores_diff_context_lines() {
  local repo="${TMP_ROOT}/coverage-changes-context-lines"
  local output

  mkdir -p "${repo}/module-a/src/main/java/com/example"
  mkdir -p "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/com.example"
  printf '<project/>\n' > "${repo}/pom.xml"

  cat > "${repo}/module-a/src/main/java/com/example/Changed.java" <<'EOF'
package com.example;

class Changed {
  int value() {
    int missedContext = 0;
    return 0;
  }
}
EOF

  cat > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/com.example/Changed.java.html" <<'EOF'
<html><body>
<span class="nc" id="L5">    int missedContext = 0;</span>
<span class="fc" id="L6">    return 1;</span>
</body></html>
EOF

  cat > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/jacoco.csv" <<'EOF'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,com.example,Changed,1,10,0,0,1,1,0,1,0,1
EOF
  printf '<html></html>\n' > "${repo}/jacoco-report-aggregate/target/site/jacoco-aggregate/index.html"

  git init --initial-branch=main "${repo}" >/dev/null
  git -C "${repo}" add .
  git -C "${repo}" -c user.name='Smoke Test' -c user.email='smoke@example.com' commit -m 'init' >/dev/null
  perl -0pi -e 's/return 0;/return 1;/' "${repo}/module-a/src/main/java/com/example/Changed.java"

  output="$(${CLI} --repo "${repo}" coverage-changes --threshold 50)"

  [[ "${output}" == *"✓  changed lines    100.00%  1/1"* ]] \
    || fail "expected coverage-changes to ignore uncovered diff context lines"
}

test_coverage_accepts_decimal_above_threshold() {
  local repo="${TMP_ROOT}/coverage-decimal-threshold"
  local output

  mkdir -p "${repo}/target/site/jacoco"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf '<html></html>\n' > "${repo}/target/site/jacoco/index.html"
  cat > "${repo}/target/site/jacoco/jacoco.csv" <<'EOF'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,com.example,Changed,2239,7820,0,0,0,1,0,1,0,1
EOF
  mkdir -p "${repo}/.makevn"
  cat > "${repo}/.makevn/config" <<'EOF'
MAKEVN_MIN_COVERAGE_THRESHOLD="70 (from config)"
EOF

  output="$(${CLI} --repo "${repo}" coverage)"

  [[ "${output}" == *"Coverage: 77.74 %"* ]] || fail "expected coverage output to report decimal coverage"
  [[ "${output}" == *"Quality gate conditions met"* ]] || fail "expected coverage to pass when decimal coverage is above threshold"
}

test_coverage_combines_module_reports() {
  local repo="${TMP_ROOT}/coverage-module-reports"
  local output

  mkdir -p "${repo}/module-a/target/site/jacoco" "${repo}/module-b/target/site/jacoco"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf '<html></html>\n' > "${repo}/module-a/target/site/jacoco/index.html"
  printf '<html></html>\n' > "${repo}/module-b/target/site/jacoco/index.html"
  cat > "${repo}/module-a/target/site/jacoco/jacoco.csv" <<'EOF'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,com.example,A,20,80,0,0,0,1,0,1,0,1
EOF
  cat > "${repo}/module-b/target/site/jacoco/jacoco.csv" <<'EOF'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,com.example,B,30,70,0,0,0,1,0,1,0,1
EOF

  output="$(${CLI} --repo "${repo}" coverage --threshold 74)"

  [[ "${output}" == *"Coverage: 75.00 %"* ]] || fail "expected coverage output to combine module CSV reports"
  [[ "${output}" == *"Quality gate conditions met"* ]] || fail "expected combined module coverage to pass"
}

test_coverage_generates_module_reports_when_missing() {
  local repo="${TMP_ROOT}/coverage-generate-module-reports"
  local java_home
  local output

  mkdir -p "${repo}"
  cat > "${repo}/pom.xml" <<'EOF'
<project>
  <build>
    <plugins>
      <plugin>
        <groupId>org.jacoco</groupId>
        <artifactId>jacoco-maven-plugin</artifactId>
      </plugin>
    </plugins>
  </build>
</project>
EOF
  java_home="$(detect_java_home)"
  mkdir -p "${repo}/.makevn"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
mkdir -p module-a/target/site/jacoco
printf '<html></html>\n' > module-a/target/site/jacoco/index.html
cat > module-a/target/site/jacoco/jacoco.csv <<'CSV'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,com.example,A,20,80,0,0,0,1,0,1,0,1
CSV
EOF
  chmod +x "${repo}/mvnw"

  output="$(${CLI} --repo "${repo}" coverage --threshold 80)"

  assert_matches "${repo}/.mvnw.log" '^ARGS=-nsu -f .*/pom\.xml jacoco:report -Dmaven\.build\.cache\.enabled=false$'
  [[ "${output}" == *"Coverage report not found; attempting jacoco:report"* ]] || fail "expected coverage to generate missing Jacoco report"
  [[ "${output}" == *"Quality gate conditions met"* ]] || fail "expected generated module coverage to pass"
}

test_coverage_uses_detected_activation_profile() {
  local repo="${TMP_ROOT}/coverage-activation-profile"
  local java_home
  local output

  mkdir -p "${repo}/.github/workflows"
  printf '<project><profiles><profile><id>jacoco</id></profile></profiles></project>\n' > "${repo}/pom.xml"
  cat > "${repo}/.github/workflows/test.yml" <<'EOF'
jobs:
  test:
    steps:
      - run: ./mvnw -B install -Pjacoco
EOF
  java_home="$(detect_java_home)"
  mkdir -p "${repo}/.makevn"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
case "$*" in
  *" verify "*)
    mkdir -p target/site/jacoco
    printf '<html></html>\n' > target/site/jacoco/index.html
    cat > target/site/jacoco/jacoco.csv <<'CSV'
GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED,BRANCH_MISSED,BRANCH_COVERED,LINE_MISSED,LINE_COVERED,COMPLEXITY_MISSED,COMPLEXITY_COVERED,METHOD_MISSED,METHOD_COVERED
makevn,com.example,A,20,80,0,0,0,1,0,1,0,1
CSV
    ;;
esac
EOF
  chmod +x "${repo}/mvnw"

  ${CLI} --repo "${repo}" doctor >/dev/null
  output="$(${CLI} --repo "${repo}" coverage --threshold 80)"

  assert_matches "${repo}/.mvnw.log" '^ARGS=-B -f .*/pom\.xml verify -Pjacoco -Djacoco\.skip=false -DskipITs -DfailIfNoTests=false -Dmaven\.test\.failure\.ignore=false$'
  [[ "${output}" == *"Quality gate conditions met"* ]] || fail "expected coverage to pass with detected activation profile"
}

test_coverage_fails_early_without_jacoco_strategy() {
  local repo="${TMP_ROOT}/coverage-no-jacoco-strategy"
  local java_home
  local output

  mkdir -p "${repo}/.makevn"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"

  output="$(${CLI} --repo "${repo}" coverage 2>&1 || true)"

  [[ ! -f "${repo}/.mvnw.log" ]] || fail "expected coverage not to invoke Maven without a detectable JaCoCo strategy"
  [[ "${output}" == *"No JaCoCo activation or jacoco-maven-plugin declaration detected"* ]] \
    || fail "expected coverage to fail early with a clear JaCoCo strategy message"
  [[ "${output}" == *"makevn profile refresh"* ]] \
    || fail "expected missing JaCoCo strategy message to recommend profile refresh"
}

test_verify_coverage_fails_when_maven_produces_no_report() {
  local repo="${TMP_ROOT}/verify-coverage-no-report"
  local java_home
  local output
  local rc=0

  mkdir -p "${repo}/.makevn" "${repo}/target/site/jacoco"
  printf '<stale-report/>\n' > "${repo}/target/site/jacoco/jacoco.xml"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
MAKEVN_COVERAGE_PROP_FLAGS="-Djacoco.skip=false"
EOF
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"

  set +e
  output="$(${CLI} --repo "${repo}" verify-ut-coverage 2>&1)"
  rc=$?
  set -e

  [[ ${rc} -eq 1 ]] || fail "expected coverage verification without XML to exit 1, got ${rc}"
  [[ "${output}" == *"without finding a JaCoCo XML report under target"* ]] \
    || fail "expected missing JaCoCo XML explanation"
  [[ "${output}" == *"Ensure jacoco:report runs during or before verify"* ]] \
    || fail "expected guidance to run the JaCoCo report goal"
  [[ "${output}" == *"enables instrumentation but does not generate the XML report"* ]] \
    || fail "expected explanation that the skip property does not generate a report"
}

test_verify_coverage_accepts_custom_jacoco_output_path() {
  local repo="${TMP_ROOT}/verify-coverage-custom-report"
  local java_home

  mkdir -p "${repo}/.makevn"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
MAKEVN_COVERAGE_PROP_FLAGS="-Djacoco.skip=false"
EOF
  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
mkdir -p target/coverage
printf '<report/>\n' > target/coverage/jacoco.xml
EOF
  chmod +x "${repo}/mvnw"

  ${CLI} --repo "${repo}" verify-ut-coverage >/dev/null

  assert_file_exists "${repo}/target/coverage/jacoco.xml"
}

test_verify_coverage_fails_without_maven_project() {
  local repo="${TMP_ROOT}/verify-coverage-no-maven"
  local command=""
  local output=""
  local rc=0

  mkdir -p "${repo}"
  git init --initial-branch=main "${repo}" >/dev/null

  for command in verify-ut-coverage verify-it-coverage; do
    set +e
    output="$(${CLI} --repo "${repo}" "${command}" 2>&1)"
    rc=$?
    set -e

    [[ ${rc} -ne 0 ]] || fail "expected ${command} without Maven to fail"
    [[ "${output}" == *"No Maven project detected"* ]] \
      || fail "expected ${command} to explain that no Maven project was detected"
  done
}

test_verify_rejects_skip_flags() {
  local repo="${TMP_ROOT}/verify-rejects-skip-flags"
  local output=""

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"

  output="$(${CLI} --repo "${repo}" verify -- -DskipITs 2>&1 || true)"

  [[ "${output}" == *"verify does not accept UT/IT skip flags; use verify-ut or verify-it instead"* ]] \
    || fail "expected verify to reject IT/UT skip flags"
}

test_verify_split_commands_reject_wrong_skip_flags() {
  local repo="${TMP_ROOT}/verify-split-reject-skips"
  local output=""

  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"

  ${CLI} --repo "${repo}" init >/dev/null

  output="$(${CLI} --repo "${repo}" verify-ut -- -DskipUTs 2>&1 || true)"
  [[ "${output}" == *"verify-ut must not skip unit tests"* ]] \
    || fail "expected verify-ut to reject UT skip flags"

  output="$(${CLI} --repo "${repo}" verify-it -- -DskipITs 2>&1 || true)"
  [[ "${output}" == *"verify-it must not skip integration tests"* ]] \
    || fail "expected verify-it to reject IT skip flags"

  ${CLI} --repo "${repo}" uninstall >/dev/null
}

test_sequential_commands() {
  local repo="${TMP_ROOT}/sequential-commands"
  local install_prefix="${TMP_ROOT}/sequential-install"
  local seq_cli="${install_prefix}/bin/makevn"
  local java_home

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0
  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null

  mkdir -p "${repo}"
  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"
  java_home="$(detect_java_home)"

  "${seq_cli}" --repo "${repo}" init >/dev/null

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker-compose %s\n' "$*" >> .docker-compose.log
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq") printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"
  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'docker %s\n' "$*" >> .docker.log
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"healthy"}}}]\n' "${compose_dir}" "${compose_dir}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  PATH="${repo}/fake-bin:${PATH}" "${seq_cli}" --repo "${repo}" clean verify-it >/dev/null

  assert_file_exists "${repo}/.makevn/logs/clean.log"
  assert_file_exists "${repo}/.makevn/logs/verify-it.log"
  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/pom\.xml clean$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/pom\.xml verify -Djacoco\.skip=false -DskipUTs -Dskip\.unit\.tests=true -DfailIfNoTests=false -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'
  assert_contains "${repo}/.mvnw.log" "JAVA_HOME=${java_home}"

  "${seq_cli}" --repo "${repo}" uninstall >/dev/null
}

test_legacy_shell_entrypoint_sequential_commands() {
  local repo="${TMP_ROOT}/shell-sequential-commands"
  local install_prefix="${TMP_ROOT}/shell-sequential-install"
  local seq_cli="${install_prefix}/bin/makevn"
  local java_home

  mkdir -p "${install_prefix}/bin" "${install_prefix}/libexec/makevn"
  cp "${ROOT_DIR}/bin/makevn" "${seq_cli}"
  cp "${ROOT_DIR}/libexec/makevn/cli.sh" "${install_prefix}/libexec/makevn/cli.sh"
  cp "${ROOT_DIR}/libexec/makevn/backend.sh" "${install_prefix}/libexec/makevn/backend.sh"
  cp "${ROOT_DIR}/libexec/makevn/common.sh" "${install_prefix}/libexec/makevn/common.sh"
  cp -R "${ROOT_DIR}/libexec/makevn/commands" "${install_prefix}/libexec/makevn/commands"
  cp -R "${ROOT_DIR}/libexec/makevn/common" "${install_prefix}/libexec/makevn/common"
  cp -R "${ROOT_DIR}/libexec/makevn/coverage" "${install_prefix}/libexec/makevn/coverage"
  cp -R "${ROOT_DIR}/libexec/makevn/docker" "${install_prefix}/libexec/makevn/docker"
  cp -R "${ROOT_DIR}/libexec/makevn/jdk" "${install_prefix}/libexec/makevn/jdk"
  cp -R "${ROOT_DIR}/libexec/makevn/compat" "${install_prefix}/libexec/makevn/compat"
  chmod +x "${seq_cli}" "${install_prefix}/libexec/makevn/cli.sh" "${install_prefix}/libexec/makevn/backend.sh" "${install_prefix}/libexec/makevn/common.sh"
  find "${install_prefix}/libexec/makevn/commands" "${install_prefix}/libexec/makevn/coverage" "${install_prefix}/libexec/makevn/docker" "${install_prefix}/libexec/makevn/jdk" "${install_prefix}/libexec/makevn/compat" -type f -name '*.sh' -exec chmod +x {} +

  mkdir -p "${repo}"
  mkdir -p "${repo}/code/boot/src/test/resources/compose"
  mkdir -p "${repo}/fake-bin"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'services:\n  db:\n    image: postgres:16\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.yml"
  printf 'services:\n  db:\n    environment:\n      FOO: bar\n' > "${repo}/code/boot/src/test/resources/compose/docker-compose.override.yml"
  java_home="$(detect_java_home)"

  "${seq_cli}" --repo "${repo}" init >/dev/null

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s\n' "$*" >> .mvnw.log
printf 'JAVA_HOME=%s\n' "${JAVA_HOME:-}" >> .mvnw.log
EOF
  chmod +x "${repo}/mvnw"
  cat > "${repo}/fake-bin/docker-compose" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$*" in
  *" config --services") printf 'db\n' ;;
  *" ps -aq") printf 'fake-service-id\n' ;;
esac
EOF
  chmod +x "${repo}/fake-bin/docker-compose"
  cat > "${repo}/fake-bin/docker" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "$1" == "compose" && "${2:-}" == "version" ]]; then
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "fake-service-id" ]]; then
  compose_dir="${PWD}/code/boot/src/test/resources/compose"
  printf '[{"Id":"fake-service-id","Config":{"Labels":{"com.docker.compose.project.working_dir":"%s","com.docker.compose.project.config_files":"%s/docker-compose.yml","com.docker.compose.service":"db"}},"State":{"Status":"running","Health":{"Status":"healthy"}}}]\n' "${compose_dir}" "${compose_dir}"
  exit 0
fi
if [[ "$1" == "inspect" && "${2:-}" == "-f" ]]; then
  case "$3" in
    '{{.State.Status}}')
      printf 'running\n'
      ;;
    '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}')
      printf 'healthy\n'
      ;;
    '{{.Name}}')
      printf '/fake-db\n'
      ;;
    *)
      exit 1
      ;;
  esac
  exit 0
fi
exit 0
EOF
  chmod +x "${repo}/fake-bin/docker"

  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  PATH="${repo}/fake-bin:${PATH}" "${seq_cli}" --repo "${repo}" clean verify-it >/dev/null

  assert_file_exists "${repo}/.makevn/logs/clean.log"
  assert_file_exists "${repo}/.makevn/logs/verify-it.log"
  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/pom\.xml clean$'
  assert_matches "${repo}/.mvnw.log" '^ARGS=-f .*/pom\.xml verify -Djacoco\.skip=false -DskipUTs -Dskip\.unit\.tests=true -DfailIfNoTests=false -Dmaven\.test\.failure\.ignore=false -Dmaven\.build\.cache\.enabled=false$'
}

test_command_typo_rejected_before_backend() {
  local repo="${TMP_ROOT}/command-typo"
  local install_prefix="${TMP_ROOT}/command-typo-install"
  local typo_cli="${install_prefix}/bin/makevn"
  local output=""

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0
  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"

  output="$("${typo_cli}" --repo "${repo}" --tail compile verity-ut 2>&1 || true)"

  [[ "${output}" == *"Unknown command: verity-ut"* ]] || fail "expected command typo to be rejected by frontend"
  [[ "${output}" == *"Did you mean 'verify-ut'?"* ]] || fail "expected command typo to suggest verify-ut"
  [[ "${output}" != *"check the log"* ]] || fail "expected command typo not to look like a backend run failure"
  assert_not_exists "${repo}/.makevn/logs/compile.log"
}

test_command_failure_summary_omits_duplicate_elapsed() {
  local repo="${TMP_ROOT}/command-failure-summary"
  local install_prefix="${TMP_ROOT}/command-failure-summary-install"
  local fail_cli="${install_prefix}/bin/makevn"
  local java_home
  local output=""

  [[ -x "${ROOT_DIR}/target/release/makevn" ]] || return 0
  PREFIX="${install_prefix}" "${ROOT_DIR}/install.sh" --no-build --rust >/dev/null

  mkdir -p "${repo}"
  printf '<project/>\n' > "${repo}/pom.xml"
  java_home="$(detect_java_home)"

  "${fail_cli}" --repo "${repo}" init >/dev/null
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_JAVA_HOME="${java_home}"
MAKEVN_CODE_JAVA_HOME=""
MAKEVN_KARATE_JAVA_HOME=""
MAKEVN_CODE_TOOL_VERSIONS=""
MAKEVN_KARATE_TOOL_VERSIONS=""
MAKEVN_RUN_CMD=""
EOF

  cat > "${repo}/mvnw" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
exit 7
EOF
  chmod +x "${repo}/mvnw"

  output="$("${fail_cli}" --repo "${repo}" compile 2>&1 || true)"

  [[ "${output}" != *"Worked  for "* ]] || fail "non-TTY failure must not include a dashboard"
  [[ "${output}" != *$'\033['* ]] || fail "non-TTY failure must not include ANSI"
  [[ "${output}" =~ \[fail\]\ exit\ 7\ \|\ [0-9]+s\ \|\ check\ the\ log ]] || fail "expected plain failure with elapsed once"

  local output_file="${repo}/failure-tty.out"
  TERM=xterm-256color NO_COLOR=1 run_pty_command "${output_file}" "${fail_cli}" --repo "${repo}" compile || true
  output="$(tr -d '\r' < "${output_file}")"
  [[ "${output}" == *"Worked  for "* ]] || fail "expected human TTY dashboard elapsed"
  [[ "${output}" == *"[fail] exit 7 | check the log"* ]] || fail "expected TTY failure without duplicate elapsed"
  if [[ "${output}" =~ \[fail\]\ exit\ 7\ \|\ [0-9]+s\ \|\ check\ the\ log ]]; then
    fail "expected failure summary not to repeat elapsed after dashboard"
  fi
}

setup_crap_fixture() {
  local repo="$1"
  local java_home="${repo}/fake-java"

  mkdir -p "${repo}/.git" "${repo}/.makevn" "${repo}/module-a/target/site/jacoco" \
    "${repo}/module-b/target/site/jacoco" "${java_home}/bin" \
    "${repo}/module-a/src/main/java/example" "${repo}/module-b/src/main/java/example"
  printf '<project/>\n' > "${repo}/pom.xml"
  printf 'package example; class High {}\n' > "${repo}/module-a/src/main/java/example/High.java"
  printf 'package example; class HighB {}\n' > "${repo}/module-b/src/main/java/example/HighB.java"
  printf '<report name="a"/>\n' > "${repo}/module-a/target/site/jacoco/jacoco.xml"
  printf '<report name="b"/>\n' > "${repo}/module-b/target/site/jacoco/jacoco.xml"
  printf 'fixture jar\n' > "${repo}/crap4java.jar"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_CODE_JAVA_HOME="${java_home}"
MAKEVN_CRAP4JAVA_JAR="${repo}/crap4java.jar"
MAKEVN_CRAP_THRESHOLD="8"
MAKEVN_CRAP_MAX_WARNINGS=""
EOF
  cat > "${java_home}/bin/java" <<EOF
#!/usr/bin/env bash
set -euo pipefail
if [[ "\${1:-}" == "-version" ]]; then
  printf 'openjdk version "17.0.1"\n' >&2
  exit 0
fi
printf '%s\n' "\$*" >> "${repo}/java.log"
suffix=""
[[ "\$*" != *"/module-b/"* ]] || suffix="B"
cat <<JSON
{
  "entries": [
    {"file":"src/main/java/example/High\${suffix}.java","line":5,"end_line":9,"class":"High\${suffix}","method":"risk","complexity":4,"coverage_percent":50,"crap":9.0,"status":"measured"},
    {"file":"src/main/java/example/Low\${suffix}.java","line":2,"end_line":3,"class":"Low\${suffix}","method":"safe","complexity":2,"coverage_percent":100,"crap":2.0,"status":"measured"}
  ],
  "summary": {"methods":2}
}
JSON
EOF
  chmod +x "${java_home}/bin/java"
}

test_crap_command_uses_existing_jacoco_and_writes_reports() {
  local repo="${TMP_ROOT}/crap-command"
  local output=""

  setup_crap_fixture "${repo}"
  output="$(${CLI} --repo "${repo}" crap --max-warnings 2)"

  [[ "${output}" == *"Gate: PASSED (2/2 warnings)"* ]] || fail "expected CRAP ratchet summary"
  assert_file_exists "${repo}/.makevn/reports/crap/report.json"
  assert_file_exists "${repo}/.makevn/reports/crap/report.md"
  assert_file_exists "${repo}/.makevn/reports/crap/report.sarif"
  assert_file_exists "${repo}/.makevn/reports/crap/summary.txt"
  [[ "$(wc -l < "${repo}/java.log" | tr -d '[:space:]')" == "2" ]] || fail "expected one crap4java run per module-local JaCoCo XML"
  python3 - "${repo}/.makevn/reports/crap/report.json" <<'PY'
import json, sys
report = json.load(open(sys.argv[1]))
assert report["gate"] == {"mode": "ratchet", "max_warnings": 2, "warnings": 2, "status": "passed"}
assert report["diagnostics"]["java_methods"] == 4
PY
}

test_crap_command_falls_back_to_jacoco_html_without_analyzer() {
  local repo="${TMP_ROOT}/crap-html-fallback"
  local output=""
  setup_crap_fixture "${repo}"
  rm -f "${repo}/module-a/target/site/jacoco/jacoco.xml" "${repo}/module-b/target/site/jacoco/jacoco.xml" "${repo}/crap4java.jar"
  cat > "${repo}/module-a/src/main/java/example/High.java" <<'JAVA'
package example;
class High {
  void risky() {
    if (true) { work(); }
  }
  void work() {}
}
JAVA
  mkdir -p "${repo}/module-a/target/site/jacoco-ut/example"
  cat > "${repo}/module-a/target/site/jacoco-ut/index.html" <<'HTML'
<html><body>JaCoCo</body></html>
HTML
  cat > "${repo}/module-a/target/site/jacoco-ut/example/High.html" <<'HTML'
<table id="coveragetable"><tbody><tr>
<td><a href="High.java.html#L3">risky()</a></td>
<td><img src="../jacoco-resources/redbar.gif" title="2 of 5 instructions missed"/><img src="../jacoco-resources/greenbar.gif" title="3 of 5 instructions covered"/></td>
<td>60%</td><td></td><td>100%</td><td>0</td><td>4</td><td>0</td><td>3</td><td>0</td><td>1</td>
</tr></tbody></table>
HTML
  output="$(${CLI} --repo "${repo}" crap)"
  [[ "${output}" == *"Methods: 1"* ]] || fail "expected HTML fallback to calculate method CRAP"
  mkdir -p "${repo}/compat-bin"
  ln -s /bin/bash "${repo}/compat-bin/bash"
  output="$(PATH="${repo}/compat-bin:${PATH}" ${CLI} --repo "${repo}" crap)"
  [[ "${output}" == *"Methods: 1"* ]] || fail "HTML fallback must work with system Bash"
  [[ "${output}" == *"Warnings: 0"* ]] || fail "expected HTML fallback summary"
  [[ ! -s "${repo}/java.log" ]] || fail "HTML fallback must not invoke Java/crap4java"
  assert_file_exists "${repo}/.makevn/reports/crap/raw/report-1.json"
  python3 - "${repo}/.makevn/reports/crap/report.json" <<'PY'
import json,sys
r=json.load(open(sys.argv[1]))
assert len(r['entries']) == 1
assert r['entries'][0]['symbol'] == 'example.High#risky()'
assert abs(r['entries'][0]['crap'] - 5.024) < 0.001
PY
}

test_crap_command_explains_csv_only_coverage() {
  local repo="${TMP_ROOT}/crap-csv-only"
  local output=""
  local rc=0
  setup_crap_fixture "${repo}"
  rm -f "${repo}/module-a/target/site/jacoco/jacoco.xml" "${repo}/module-b/target/site/jacoco/jacoco.xml"
  rm -f "${repo}/module-a/target/site/jacoco/index.html" "${repo}/module-b/target/site/jacoco/index.html"
  printf 'GROUP,PACKAGE,CLASS,INSTRUCTION_MISSED,INSTRUCTION_COVERED\n,example,High,2,3\n' > "${repo}/module-a/target/site/jacoco/jacoco.csv"
  set +e
  output="$(${CLI} --repo "${repo}" crap 2>&1)"
  rc=$?
  set -e
  [[ ${rc} -eq 2 ]] || fail "CSV-only JaCoCo should fail with configuration exit 2"
  [[ "${output}" == *"jacoco.csv"* && "${output}" == *"class-level totals"* ]] || fail "expected precise CSV-only CRAP diagnostic"
  [[ "${output}" == *"does not run tests automatically"* ]] || fail "expected no-implicit-tests guidance"
}

test_crap_changes_uses_jacoco_html_for_changed_method() {
  local repo="${TMP_ROOT}/crap-changes-html"
  local output=""
  setup_crap_fixture "${repo}"
  rm -f "${repo}/module-a/target/site/jacoco/jacoco.xml" "${repo}/module-b/target/site/jacoco/jacoco.xml"
  cat > "${repo}/module-a/src/main/java/example/High.java" <<'JAVA'
package example;
class High {
  void risky() {
    if (true) { work(); }
  }
  void work() {}
}
JAVA
  mkdir -p "${repo}/module-a/target/site/jacoco/example"
  cat > "${repo}/module-a/target/site/jacoco/index.html" <<'HTML'
<html><body>JaCoCo</body></html>
HTML
  cat > "${repo}/module-a/target/site/jacoco/example/High.html" <<'HTML'
<table id="coveragetable"><tbody><tr>
<td><a href="High.java.html#L3">risky()</a></td>
<td><img src="../jacoco-resources/redbar.gif" title="2 of 5 instructions missed"/><img src="../jacoco-resources/greenbar.gif" title="3 of 5 instructions covered"/></td>
<td>60%</td><td></td><td>100%</td><td>0</td><td>4</td><td>0</td><td>3</td><td>0</td><td>1</td>
</tr></tbody></table>
HTML
  git -C "${repo}" init -q
  git -C "${repo}" add module-a/src/main/java/example/High.java module-b/src/main/java/example/HighB.java
  git -C "${repo}" -c user.name=Test -c user.email=test@example.com commit -qm base
  sed -i.bak 's/work();/work(); work();/' "${repo}/module-a/src/main/java/example/High.java"
  rm -f "${repo}/module-a/src/main/java/example/High.java.bak"
  output="$(${CLI} --repo "${repo}" crap-changes --base HEAD)"
  [[ "${output}" == *"Methods: 1"* ]] || fail "expected HTML fallback for one changed method"
  python3 - "${repo}/.makevn/reports/crap-changes/report.json" <<'PY'
import json,sys
r=json.load(open(sys.argv[1]))
assert r['scope']=='changes' and len(r['entries'])==1
assert r['entries'][0]['symbol']=='example.High#risky()'
PY
}

test_crap_changes_skips_unrelated_html_and_keeps_errors_brief() {
  local repo="${TMP_ROOT}/crap-changes-unrelated-html"
  local output=""
  local rc=0
  setup_crap_fixture "${repo}"
  rm -f "${repo}/module-a/target/site/jacoco/jacoco.xml" "${repo}/module-b/target/site/jacoco/jacoco.xml"
  mkdir -p "${repo}/module-a/target/site/jacoco/com.example"
  printf '<html>JaCoCo</html>\n' > "${repo}/module-a/target/site/jacoco/index.html"
  cat > "${repo}/module-a/target/site/jacoco/com.example/Unknown.html" <<'HTML'
<table id="coveragetable"><tr><td><a href="Unknown.java.html#L1">missing()</a></td></tr></table>
HTML
  git -C "${repo}" init -q
  git -C "${repo}" add module-a/src/main/java module-b/src/main/java
  git -C "${repo}" -c user.name=Test -c user.email=test@example.com commit -qm base
  output="$(${CLI} --repo "${repo}" crap-changes --base HEAD)"
  [[ "${output}" == *"Methods: 0"* ]] || fail "unchanged Java must not require unrelated HTML source mapping"
  mkdir -p "${repo}/compat-bin"
  ln -s /bin/bash "${repo}/compat-bin/bash"
  output="$(PATH="${repo}/compat-bin:${PATH}" ${CLI} --repo "${repo}" crap-changes --base HEAD)"
  [[ "${output}" == *"Methods: 0"* ]] || fail "unchanged Java must work with system Bash"
  set +e
  output="$(${CLI} --repo "${repo}" crap 2>&1)"
  rc=$?
  set -e
  [[ ${rc} -eq 2 ]] || fail "unmapped HTML source should fail full CRAP analysis"
  [[ "${output}" == *"Details: "* && "${output}" != *"Unknown.java in"* ]] || fail "HTML extraction failure must be brief and point to log"
  grep -q 'cannot map HTML source Unknown.java' "${repo}/.makevn/reports/crap/raw/report-1.log" || fail "HTML extraction detail missing from analyzer log"
}

test_crap_command_gate_and_explicit_xml() {
  local repo="${TMP_ROOT}/crap-gate"
  local output=""
  local rc=0

  setup_crap_fixture "${repo}"
  set +e
  output="$(${CLI} --repo "${repo}" crap --jacoco-xml module-a/target/site/jacoco/jacoco.xml --max-warnings 0 2>&1)"
  rc=$?
  set -e

  [[ ${rc} -eq 1 ]] || fail "expected CRAP gate to exit 1, got ${rc}"
  [[ "${output}" == *"Gate: FAILED (1/0 warnings)"* ]] || fail "expected failed CRAP gate summary"
  [[ "$(wc -l < "${repo}/java.log" | tr -d '[:space:]')" == "1" ]] || fail "expected explicit JaCoCo XML to run once"
}

test_crap_changes_filters_methods_and_includes_worktree() {
  local repo="${TMP_ROOT}/crap-changes"
  local output=""
  setup_crap_fixture "${repo}"
  printf '%s\n' 'package example;' 'class High {' '{' '}' 'void risk() {' 'int x = 1;' '}' '}' > "${repo}/module-a/src/main/java/example/High.java"
  git -C "${repo}" init -q
  git -C "${repo}" add pom.xml module-a/src/main/java/example/High.java
  git -C "${repo}" -c user.name=Test -c user.email=test@example.com commit -qm base
  sed -i.bak 's/int x = 1/int x = 2/' "${repo}/module-a/src/main/java/example/High.java"
  rm -f "${repo}/module-a/src/main/java/example/High.java.bak"
  output="$(${CLI} --repo "${repo}" crap-changes --base HEAD)"
  [[ "${output}" == *"Methods: 1"* ]] || fail "expected only the changed Java method"
  [[ "${output}" != *"Artifacts:"* ]] || fail "successful crap-changes should omit the redundant artifacts path"
  python3 - "${repo}/.makevn/reports/crap-changes/report.json" <<'PY'
import json,sys
r=json.load(open(sys.argv[1]))
assert r['scope']=='changes' and len(r['entries'])==1
assert r['entries'][0]['symbol']=='High#risk'
PY
  printf 'package example; class New {}\n' > "${repo}/module-a/src/main/java/example/New.java"
  set +e
  output="$(${CLI} --repo "${repo}" crap-changes --base HEAD 2>&1)"
  local rc=$?
  set -e
  [[ ${rc} -eq 2 && "${output}" == *"New.java"* ]] || fail "expected an untracked uncompiled Java source to fail visibly"
}

test_crap_command_uses_maven_root_for_custom_xml_path() {
  local repo="${TMP_ROOT}/crap-custom-xml"

  setup_crap_fixture "${repo}"
  mkdir -p "${repo}/coverage/custom"
  printf '<report name="custom"/>\n' > "${repo}/coverage/custom/jacoco.xml"
  ${CLI} --repo "${repo}" crap --jacoco-xml coverage/custom/jacoco.xml >/dev/null

  local invocation
  local analyzer_source
  invocation="$(cat "${repo}/java.log")"
  [[ "${invocation}" == *"--jacoco-xml "*"/crap-custom-xml/coverage/custom/jacoco.xml"* ]] \
    || fail "expected custom JaCoCo XML path in analyzer invocation"
  analyzer_source="${invocation##* }"
  [[ "${analyzer_source}" == */module-b/src/main/java/example/HighB.java ]] \
    || fail "expected custom JaCoCo XML to analyze Maven production sources"
}

test_crap_command_discovers_custom_xml_path() {
  local repo="${TMP_ROOT}/crap-discover-custom-xml"

  setup_crap_fixture "${repo}"
  rm -f "${repo}/module-a/target/site/jacoco/jacoco.xml" "${repo}/module-b/target/site/jacoco/jacoco.xml"
  mkdir -p "${repo}/target/coverage"
  printf '<report name="custom"/>\n' > "${repo}/target/coverage/jacoco.xml"
  ${CLI} --repo "${repo}" crap >/dev/null

  [[ "$(wc -l < "${repo}/java.log" | tr -d '[:space:]')" == "1" ]] \
    || fail "expected one discovered custom JaCoCo XML invocation"
  grep -q -- '/target/coverage/jacoco.xml' "${repo}/java.log" \
    || fail "expected custom JaCoCo XML discovery"
}

test_crap_command_scopes_module_custom_xml_to_its_sources() {
  local repo="${TMP_ROOT}/crap-module-custom-xml"
  local invocation=""

  setup_crap_fixture "${repo}"
  rm -f "${repo}/module-a/target/site/jacoco/jacoco.xml" "${repo}/module-b/target/site/jacoco/jacoco.xml"
  mkdir -p "${repo}/module-a/target/coverage"
  printf '<report name="custom"/>\n' > "${repo}/module-a/target/coverage/jacoco.xml"
  ${CLI} --repo "${repo}" crap >/dev/null

  invocation="$(cat "${repo}/java.log")"
  [[ "${invocation}" == *"/module-a/target/coverage/jacoco.xml"* ]] \
    || fail "expected module custom JaCoCo XML to be discovered"
  [[ "${invocation}" == *"/module-a/src/main/java/example/High.java"* ]] \
    || fail "expected module custom JaCoCo XML to analyze its own sources"
  [[ "${invocation}" != *"/module-b/src/main/java/example/HighB.java"* ]] \
    || fail "module custom JaCoCo XML must not analyze other modules"
}

test_crap_command_prefers_aggregate_jacoco() {
  local repo="${TMP_ROOT}/crap-aggregate"

  setup_crap_fixture "${repo}"
  mkdir -p "${repo}/coverage/target/site/jacoco-aggregate"
  printf '<report name="aggregate"/>\n' > "${repo}/coverage/target/site/jacoco-aggregate/jacoco.xml"
  ${CLI} --repo "${repo}" crap >/dev/null

  [[ "$(wc -l < "${repo}/java.log" | tr -d '[:space:]')" == "1" ]] || fail "expected aggregate JaCoCo XML to be preferred"
  grep -q -- '/coverage/target/site/jacoco-aggregate/jacoco.xml' "${repo}/java.log" || fail "expected aggregate JaCoCo XML invocation"
  grep -q -- '/module-a/src/main/java/example/High.java' "${repo}/java.log" || fail "expected aggregate analysis to include module-a production sources"
  grep -q -- '/module-b/src/main/java/example/HighB.java' "${repo}/java.log" || fail "expected aggregate analysis to include module-b production sources"
}

test_crap_command_reports_empty_analyzer_json_path() {
  local repo="${TMP_ROOT}/crap-empty-analyzer"
  local output=""
  local rc=0

  setup_crap_fixture "${repo}"
  cat > "${repo}/fake-java/bin/java" <<'EOF'
#!/usr/bin/env bash
printf '{"entries":[],"summary":{"functions":0}}\n'
EOF
  chmod +x "${repo}/fake-java/bin/java"
  set +e
  output="$(${CLI} --repo "${repo}" crap 2>&1)"
  rc=$?
  set -e
  [[ ${rc} -eq 2 ]] || fail "expected empty analyzer report to fail with exit 2"
  [[ "${output}" == *"crap-empty-analyzer/.makevn/reports/crap/raw/report-1.json"* ]] \
    || fail "expected CRAP failure to point to raw analyzer reports"
}

test_crap_dashboard_logs_output_below_prior_steps() {
  local repo="${TMP_ROOT}/crap-dashboard"
  local metadata="${TMP_ROOT}/crap-dashboard-metadata"
  local details="${TMP_ROOT}/crap-dashboard-details"
  local output=""
  local rc=0

  setup_crap_fixture "${repo}"
  cat > "${repo}/fake-java/bin/java" <<'EOF'
#!/usr/bin/env bash
printf '{"entries":[],"summary":{"functions":0}}\n'
EOF
  chmod +x "${repo}/fake-java/bin/java"
  set +e
  output="$(MAKEVN_FRONTEND=rust MAKEVN_FRONTEND_OWNS_LOADER=1 MAKEVN_BACKEND_DETAIL_OUT="${details}" \
    bash "${BACKEND}" crap --repo "${repo}" --metadata-out "${metadata}" 2>&1)"
  rc=$?
  set -e

  [[ ${rc} -eq 2 ]] || fail "expected dashboard CRAP failure to exit 2"
  [[ -z "${output}" ]] || fail "dashboard CRAP must not write over the previous command's display"
  assert_contains "${metadata}" "crap-dashboard/.makevn/logs/crap.log"
  assert_contains "${repo}/.makevn/logs/crap.log" "Error: CRAP report contains no measured Java methods."
  assert_contains "${details}" "Analyzer JSON: "
  assert_contains "${details}" "Error: CRAP report contains no measured Java methods."
}

test_crap_command_fails_closed_without_analyzer() {
  local repo="${TMP_ROOT}/crap-missing-analyzer"
  local output=""
  local rc=0

  setup_crap_fixture "${repo}"
  cat > "${repo}/.makevn/config" <<EOF
MAKEVN_CODE_JAVA_HOME="${repo}/fake-java"
MAKEVN_CRAP4JAVA_JAR=""
EOF
  set +e
  output="$(XDG_CACHE_HOME="${repo}/empty-cache" ${CLI} --repo "${repo}" crap 2>&1)"
  rc=$?
  set -e

  [[ ${rc} -eq 2 ]] || fail "expected missing analyzer to exit 2, got ${rc}"
  [[ "${output}" == *"makevn crap install-analyzer"* ]] || fail "expected analyzer installation remediation"
}

test_crap_install_analyzer_verifies_pinned_download() {
  local repo="${TMP_ROOT}/crap-install"
  local fake_bin="${repo}/fake-bin"
  local cache="${repo}/cache"
  local output=""

  mkdir -p "${repo}/.git" "${fake_bin}"
  cat > "${fake_bin}/curl" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
out=""
while [[ $# -gt 0 ]]; do
  if [[ "$1" == "-o" ]]; then out="$2"; shift 2; else shift; fi
done
printf 'downloaded jar\n' > "${out}"
EOF
  cat > "${fake_bin}/sha256sum" <<'EOF'
#!/usr/bin/env bash
printf 'b996434078d560d52a058e3d9ffb0d07a9469ecdc57c8b4fa241fa70252bf68e  %s\n' "$1"
EOF
  chmod +x "${fake_bin}/curl" "${fake_bin}/sha256sum"

  output="$(PATH="${fake_bin}:${PATH}" XDG_CACHE_HOME="${cache}" ${CLI} --repo "${repo}" crap install-analyzer)"
  [[ "${output}" == *"Installed crap4java"* ]] || fail "expected successful analyzer installation"
  assert_file_exists "${cache}/makevn/crap4java/0.1.0/crap4java-0.1.0.jar"
}

test_crap_install_analyzer_requires_cache_home() {
  local repo="${TMP_ROOT}/crap-no-cache-home"
  local output=""
  local rc=0

  mkdir -p "${repo}/.git"
  set +e
  output="$(env -u HOME -u XDG_CACHE_HOME ${CLI} --repo "${repo}" crap install-analyzer 2>&1)"
  rc=$?
  set -e
  [[ ${rc} -eq 2 ]] || fail "expected missing cache home to exit 2, got ${rc}"
  [[ "${output}" == *"HOME or XDG_CACHE_HOME is required"* ]] \
    || fail "expected missing cache home error"
}

main() {
  python3 "${ROOT_DIR}/test/smoke/docker_ps_scope_test.py"
  python3 "${ROOT_DIR}/test/smoke/reactor_verification_test.py"
  bash "${ROOT_DIR}/test/repo-sweep/results_test.sh"
  test_unclassified_build_change_requires_explicit_exhaustive
  test_coverage_rejects_old_global_after_scoped_verification
  test_verify_changes_focused_command
  test_doctor_unsupported
  test_backend_doctor_json
  test_doctor_detects_checkstyle_capability
  test_doctor_counts_custom_jacoco_xml_path
  test_doctor_resolves_java_version_from_pom
  test_doctor_resolves_java_version_from_pom_property_reference
  test_doctor_resolves_java_version_from_compiler_plugin_source
  test_doctor_does_not_invent_health_check
  test_doctor_detects_actuator_health_check
  test_doctor_missing_health_prompt
  test_doctor_default_profile_requires_http_health
  test_doctor_managed_and_test_dependencies_do_not_require_http_health
  test_doctor_http_server_signals
  test_doctor_console_main_does_not_require_http_health
  test_doctor_health_skip_and_noninteractive
  test_doctor_health_invalid_and_explicit_url
  test_doctor_health_confirms_suggested_default
  test_doctor_health_readline_fallback
  test_doctor_health_config_roundtrip
  test_init_returns_post_write_doctor_snapshot
  test_doctor_local_containers_prompt_also_prompts_health
  test_doctor_compose_prompt_does_not_chain_local_containers_prompt
  test_doctor_shows_progress_in_tty
  test_doctor_reports_compatible_newer_java_homes
  test_doctor_reports_compatible_newer_tool_versions_java_home
  test_run_app_bg_disabled_without_executable_app
  test_standalone_mode
  test_strict_commands_require_git_root
  test_profile_refresh_runs_from_git_root
  test_init_force_preserves_config
  test_format_requires_configured_formatter
  test_checkstyle_requires_configured_plugin
  test_installer
  python3 "${ROOT_DIR}/test/smoke/agent_skills_test.py"
  test_runtime_archive_includes_crap_reporter
  test_init_does_not_touch_existing_makefile
  test_profile_refresh
  test_interactive_pid_output
  test_interactive_ctrl_c_interrupt
  test_tail_degrades_without_tty
  test_non_tty_run_is_compact_and_keeps_full_log_in_file
  test_compact_tty_omits_color_and_loader
  test_loader_defers_backend_stderr_until_progress_is_cleared
  test_command_routing
  test_nested_single_maven_project_routing
  test_docker_commands
  test_docker_service_extraction_ignores_non_services
  test_docker_up_missing_compose_writes_log
  test_docker_ps_required_wait_seconds
  test_karate_commands
  test_run_app_bg_reports_early_process_exit
  test_run_app_tail_shows_application_log
  test_run_app_bg_packages_when_jar_missing
  test_run_app_bg_prefers_executable_jar_candidate
  test_run_app_bg_uses_tool_versions_jdk_before_global_fallback
  test_karate_all_rust_frontend_reports_run_app_bg_failure
  test_verify_split_commands
  test_verify_it_requires_running_services
  test_verify_skips_docker_preflight_without_repo_signal
  test_verify_it_uses_verify_lifecycle_when_verify_workflow_skips_it
  test_verify_it_prefers_integration_workflow_when_available
  test_verify_respects_local_containers_config
  test_verify_leaves_local_containers_unset_without_repo_signal
  test_verify_changes_preview_command
  test_verify_changes_excludes_checked_out_release_candidate
  test_verify_changes_detached_worktree_scope
  test_verify_changes_uses_hotfix_parent_branch
  test_verify_changes_uses_develop_after_it_advances
  test_verify_changes_preserves_first_parent_after_sync_merge
  test_verify_changes_ignores_reverted_first_parent_paths
  test_verify_changes_keeps_post_merge_first_parent_edits
  test_verify_changes_keeps_merge_resolution_paths
  test_verify_changes_command
  test_verify_changes_modules_local_containers
  test_verify_changes_nested_maven_base_strips_git_prefix
  test_coverage_changes_ignores_reverted_first_parent_paths
  test_coverage_changes_command
  test_coverage_changes_root_module
  test_coverage_changes_fails_changed_module_gate
  test_coverage_changes_fails_empty_jacoco_report
  test_coverage_changes_report_generation_uses_coverage_flags
  test_coverage_changes_ignores_diff_context_lines
  test_coverage_accepts_decimal_above_threshold
  test_coverage_combines_module_reports
  test_coverage_generates_module_reports_when_missing
  test_coverage_uses_detected_activation_profile
  test_coverage_fails_early_without_jacoco_strategy
  test_verify_coverage_fails_when_maven_produces_no_report
  test_verify_coverage_accepts_custom_jacoco_output_path
  test_verify_coverage_fails_without_maven_project
  test_crap_command_uses_existing_jacoco_and_writes_reports
  test_crap_command_falls_back_to_jacoco_html_without_analyzer
  test_crap_command_explains_csv_only_coverage
  test_crap_changes_uses_jacoco_html_for_changed_method
  test_crap_changes_skips_unrelated_html_and_keeps_errors_brief
  test_crap_command_gate_and_explicit_xml
  test_crap_changes_filters_methods_and_includes_worktree
  python3 -m unittest discover -s "${ROOT_DIR}/libexec/makevn/crap" -p 'test_*.py' >/dev/null
  python3 "${ROOT_DIR}/test/smoke/crap_constructors_test.py" >/dev/null
  python3 "${ROOT_DIR}/test/smoke/changes_summary_test.py" >/dev/null
  python3 -B "${ROOT_DIR}/test/smoke/test_failure_report_test.py" >/dev/null
  python3 "${ROOT_DIR}/test/smoke/jacoco_signal_test.py" >/dev/null
  python3 "${ROOT_DIR}/test/smoke/jacoco_effective_test.py" >/dev/null
  bash "${ROOT_DIR}/test/smoke/jacoco_inspect_test.sh"
  test_crap_command_uses_maven_root_for_custom_xml_path
  test_crap_command_discovers_custom_xml_path
  test_crap_command_scopes_module_custom_xml_to_its_sources
  test_crap_command_prefers_aggregate_jacoco
  test_crap_command_reports_empty_analyzer_json_path
  test_crap_dashboard_logs_output_below_prior_steps
  test_crap_command_fails_closed_without_analyzer
  test_crap_install_analyzer_verifies_pinned_download
  test_crap_install_analyzer_requires_cache_home
  test_verify_rejects_skip_flags
  test_verify_split_commands_reject_wrong_skip_flags
  test_sequential_commands
  test_legacy_shell_entrypoint_sequential_commands
  test_mcp_tool_listing
  test_removed_exec_rejected
  test_command_typo_rejected_before_backend
  test_command_failure_summary_omits_duplicate_elapsed
  python3 "${ROOT_DIR}/test/smoke/tail_metadata_pty_test.py" "${ROOT_DIR}/target/release/makevn"
  python3 "${ROOT_DIR}/test/smoke/docker_resources_pty_test.py" "${ROOT_DIR}/target/release/makevn"
  bash "${ROOT_DIR}/test/smoke/docker_resource_scope_test.sh"
  bash "${ROOT_DIR}/test/smoke/docker_service_recreate_test.sh"
  python3 "${ROOT_DIR}/test/smoke/docker_worktree_config_test.py"
  bash "${ROOT_DIR}/test/smoke/docker_runtime_hint_test.sh"
  python3 "${ROOT_DIR}/test/smoke/docker_api_diagnostics_test.py"
  bash "${ROOT_DIR}/test/smoke/docker_api_diagnostics_test.sh"
  bash "${ROOT_DIR}/test/smoke/testcontainers_test.sh"
  python3 "${ROOT_DIR}/test/smoke/testcontainers_test.py"
  bash "${ROOT_DIR}/test/smoke/karate_readiness_test.sh"
  MAKEVN_INSTALL_ROOT="${ROOT_DIR}" python3 "${ROOT_DIR}/test/smoke/karate_tags_test.py" "${ROOT_DIR}/target/release/makevn-mcp"
  bash "${ROOT_DIR}/test/smoke/karate_phase_records_test.sh"
  bash "${ROOT_DIR}/test/smoke/snapshot_freshness_test.sh"
  python3 "${ROOT_DIR}/test/smoke/karate_profiles_test.py"
  bash "${ROOT_DIR}/test/smoke/karate_profiles_test.sh"
  bash "${ROOT_DIR}/test/smoke/karate_profiles_doctor_test.sh"
  bash "${ROOT_DIR}/test/smoke/maven_resolution_test.sh"
  bash "${ROOT_DIR}/test/smoke/maven_system_test.sh"
  python3 "${ROOT_DIR}/test/smoke/maven_inspection_test.py"
  python3 "${ROOT_DIR}/test/smoke/maven_secrets_test.py"
python3 -B "${ROOT_DIR}/test/smoke/release_dry_run_test.py"
  bash "${ROOT_DIR}/test/smoke/maven_validation_test.sh"
  bash "${ROOT_DIR}/test/smoke/jdk_discovery_test.sh"
  bash "${ROOT_DIR}/test/smoke/jdk_brew_test.sh"
  python3 "${ROOT_DIR}/test/smoke/enforcer_test.py"
  python3 "${ROOT_DIR}/test/smoke/parent_properties_test.py"
  bash "${ROOT_DIR}/test/smoke/jdk_enforcer_test.sh"
  bash "${ROOT_DIR}/test/smoke/formatting_test.sh"
  bash "${ROOT_DIR}/test/smoke/formatting_recovery_test.sh"
  bash "${ROOT_DIR}/test/smoke/bash_crap_test.sh"
  bash "${ROOT_DIR}/test/smoke/test_empty_args_test.sh"
  if [[ "$(uname -s)" == Darwin ]]; then
    /bin/bash "${ROOT_DIR}/test/smoke/test_empty_args_test.sh"
  fi
  bash "${ROOT_DIR}/test/smoke/standalone_contract_test.sh"
  bash "${ROOT_DIR}/test/smoke/doctor_compact_test.sh"
  bash "${ROOT_DIR}/test/smoke/unsupported_init_test.sh"
  bash "${ROOT_DIR}/test/smoke/state_progress_test.sh"
  python3 "${ROOT_DIR}/test/smoke/interactive_doctor_test.py" "${ROOT_DIR}/target/release/makevn"
  printf 'Smoke tests passed\n'
}

test_removed_exec_rejected() {
  local output
  if output="$("${CLI}" --repo "${ROOT_DIR}" exec -- mvn -v 2>&1)"; then
    fail "removed command must fail"
  fi
  [[ "${output}" == *"Unknown command: exec"* ]] || fail "expected unknown command"
  if output="$(bash "${BACKEND}" exec --repo "${ROOT_DIR}" -- mvn -v 2>&1)"; then
    fail "removed backend command must fail"
  fi
  [[ "${output}" == *"Unknown backend command: exec"* ]] || fail "expected unknown backend command"
}

source "${ROOT_DIR}/test/smoke/doctor_health_test.sh"

bash "${ROOT_DIR}/test/smoke/multi_test_history_test.sh"
bash "${ROOT_DIR}/test/smoke/test_port_injection_test.sh"
python3 "${ROOT_DIR}/test/smoke/test_processes_test.py"
python3 "${ROOT_DIR}/test/smoke/bind_mounts_test.py"
bash "${ROOT_DIR}/test/smoke/doctor_pending_profiles_test.sh"
bash "${ROOT_DIR}/test/smoke/doctor_setup_fallback_test.sh"
bash "${ROOT_DIR}/test/smoke/compose_none_test.sh"
bash "${ROOT_DIR}/test/smoke/compose_diagnostics_test.sh"
bash "${ROOT_DIR}/test/smoke/init_presentation_test.sh"
python3 "${ROOT_DIR}/test/smoke/question_style_test.py"
python3 "${ROOT_DIR}/test/smoke/install_build_test.py"
bash "${ROOT_DIR}/test/smoke/reset_config_test.sh"
bash "${ROOT_DIR}/test/smoke/log_reuse_test.sh"
bash "${ROOT_DIR}/test/smoke/focused_changes_test.sh"
bash "${ROOT_DIR}/test/smoke/change_mode_decisions_test.sh"
  bash "${ROOT_DIR}/test/smoke/changed_tests_stage_test.sh"
bash "${ROOT_DIR}/test/smoke/focused_coverage_gate_test.sh"
python3 "${ROOT_DIR}/test/smoke/selected_test_reports_test.py"
python3 -B "${ROOT_DIR}/test/smoke/test_run_evidence_test.py"
python3 "${ROOT_DIR}/test/smoke/changes_base_test.py"
python3 "${ROOT_DIR}/test/smoke/changes_scope_test.py"
python3 "${ROOT_DIR}/test/smoke/reactor_impact_test.py"
bash "${ROOT_DIR}/test/smoke/impact_state_shell_test.sh"
python3 "${ROOT_DIR}/test/smoke/scoped_coverage_test.py"
python3 "${ROOT_DIR}/test/smoke/test_impact_test.py"
python3 "${ROOT_DIR}/test/smoke/progressive_impact_test.py"
python3 "${ROOT_DIR}/test/smoke/reactor_progressive_impact_test.py"
python3 "${ROOT_DIR}/test/smoke/test_inventory_test.py"
python3 "${ROOT_DIR}/test/smoke/pr_impact_diagram_test.py"
bash "${ROOT_DIR}/test/smoke/pr_impact_diagram_test.sh"
bash "${ROOT_DIR}/test/smoke/test_impact_shell_test.sh"
bash "${ROOT_DIR}/test/smoke/test_impact_init_test.sh"
bash "${ROOT_DIR}/test/smoke/test_impact_replay_test.sh"
bash "${ROOT_DIR}/test/smoke/scoped_coverage_shell_test.sh"
bash "${ROOT_DIR}/test/smoke/crap_cwd_test.sh"
python3 "${ROOT_DIR}/test/smoke/crap_non_executable_test.py"
bash "${ROOT_DIR}/test/smoke/coverage_awk_test.sh"
python3 "${ROOT_DIR}/test/smoke/coverage_html_archive_test.py"
main "$@"
