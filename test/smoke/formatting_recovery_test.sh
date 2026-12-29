#!/usr/bin/env bash
set -euo pipefail
ROOT="$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "${tmp}"' EXIT
python_bin="$(python3 -c 'import os, sys; print(os.path.dirname(sys.executable))')"
export PATH="${python_bin}:${PATH}" HOME="${tmp}"
mkdir -p "${tmp}/.makevn" "${tmp}/jdk/bin" "${tmp}/src/test/java"
cat > "${tmp}/pom.xml" <<'POM'
<project><modelVersion>4.0.0</modelVersion><groupId>fixture</groupId><artifactId>format</artifactId><version>1</version><build><plugins><plugin><groupId>com.inditex.libamfmt</groupId><artifactId>amiga-javaformat-maven-plugin</artifactId></plugin></plugins></build></project>
POM
printf 'package fixture;\nclass ExampleIT {}\n' > "${tmp}/src/test/java/ExampleIT.java"
printf 'package fixture;\nclass ExampleTest {}\n' > "${tmp}/src/test/java/ExampleTest.java"
printf '#!/bin/sh\necho java fixture\n' > "${tmp}/jdk/bin/java"
chmod +x "${tmp}/jdk/bin/java"
printf 'MAKEVN_CODE_JAVA_HOME="%s/jdk"\n' "${tmp}" > "${tmp}/.makevn/config"
cat > "${tmp}/mvnw" <<'MVN'
#!/bin/sh
case "$*" in
  *amiga-javaformat-maven-plugin:apply*) echo format-ok; exit 0;;
esac
echo '[ERROR] Failed to execute goal com.inditex.libamfmt:amiga-javaformat-maven-plugin:3.7.0:validate: AJF Formatter plugin failed.'
echo "[ERROR] File '$PWD/src/test/java/ExampleIT.java' has not been previously formatted. Please format file."
exit 7
MVN
chmod +x "${tmp}/mvnw"
mkdir "${tmp}/fixture-bin"
ln -s "${tmp}/mvnw" "${tmp}/fixture-bin/mvnd"
export PATH="${tmp}/fixture-bin:${PATH}"
for selection in all ExampleIT ExampleTest; do
  args=()
  [[ "${selection}" == all ]] || args=(--name "${selection}")
  set +e
  bash "${ROOT}/libexec/makevn/cli.sh" --repo "${tmp}" --compact test ${args[@]+"${args[@]}"} >"${tmp}/output" 2>&1
  rc=$?
  set -e
  [[ "${rc}" == 7 ]] || { cat "${tmp}/output"; echo "expected exit 7, got ${rc}"; exit 1; }
  grep -Fq 'makevn format --apply -- -pl :artifactId' "${tmp}/output" || { cat "${tmp}/output"; exit 1; }
  grep -Fq 'If the failing formatter is Spotless' "${tmp}/output"
  grep -Fq 'only if the failure requires it or the scope cannot be narrowed' "${tmp}/output"
  grep -Fq 'without --fast' "${tmp}/output"
  grep -Fq 'Do not add formatter skip flags' "${tmp}/output"
done
# The separate whole-project AMIGA command works.
bash "${ROOT}/libexec/makevn/cli.sh" --repo "${tmp}" --compact format --apply >"${tmp}/output" 2>&1
grep -Fq '[ok]' "${tmp}/output"

mkdir "${tmp}/fake-bin"
cat > "${tmp}/fake-bin/mvnd" <<'MVND'
#!/usr/bin/env bash
printf '%s\n' "$@" > .mvnd-arguments
MVND
chmod +x "${tmp}/fake-bin/mvnd"
for apply in check apply; do
  args=(--module :api,:core)
  expected=validate
  if [[ "${apply}" == apply ]]; then
    args+=(--apply)
    expected=custom-format:apply
    printf '%s\n' 'MAKEVN_FORMAT_APPLY_GOAL=custom-format:apply' >> "${tmp}/.makevn/config"
  fi
  PATH="${tmp}/fake-bin:${PATH}" bash "${ROOT}/libexec/makevn/cli.sh" --repo "${tmp}" --compact \
    format "${args[@]}" -- '-Dexample=two words' >"${tmp}/output" 2>&1
  grep -Eq "(^|:)${expected}$" "${tmp}/.mvnd-arguments"
  grep -Fxq -- ':api,:core' "${tmp}/.mvnd-arguments"
  grep -Fxq -- '-Dexample=two words' "${tmp}/.mvnd-arguments"
  grep -Fq -- '-Dmvnd.daemonStorage=' "${tmp}/.mvnd-arguments"
done
printf 'MAKEVN_CODE_JAVA_HOME="%s/jdk"\n' "${tmp}" > "${tmp}/.makevn/config"

mcp_bin="${MAKEVN_FORMAT_SMOKE_MCP_BIN:-${ROOT}/target/release/makevn-mcp}"
if [[ -x "${mcp_bin}" ]]; then
  PYTHONPATH="${ROOT}/test/smoke" python3 - "${mcp_bin}" "${tmp}" "${ROOT}" <<'MCP'
import os, sys
from mcp_client import request
binary, repo, root = sys.argv[1:]
requests = [
    {"jsonrpc": "2.0", "id": 1, "method": "tools/list"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
     "params": {"name": "format", "arguments": {"repo": repo, "apply": True}}},
    {"jsonrpc": "2.0", "id": 3, "method": "tools/call",
     "params": {"name": "test", "arguments": {"repo": repo, "name": "ExampleIT"}}},
    {"jsonrpc": "2.0", "id": 4, "method": "tools/call",
     "params": {"name": "format", "arguments": {"repo": repo, "compact": True}}},
]
os.environ["MAKEVN_INSTALL_ROOT"] = root
responses = {message["id"]: request(binary, message) for message in requests}
tools = responses[1]["result"]["tools"]
formatter = next(t for t in tools if t["name"] == "format")
assert "file" not in formatter["inputSchema"]["properties"]
field = formatter["outputSchema"]["properties"]["untrustedData"]["properties"]["reportedFormatPaths"]
assert field["maxItems"] == 10, field
check = responses[4]["result"]
assert check["isError"], check
structured = check["structuredContent"]
assert structured["exitCode"] == 7, structured
assert [os.path.realpath(path) for path in structured["untrustedData"]["reportedFormatPaths"]] == [
    os.path.realpath(os.path.join(repo, "src/test/java/ExampleIT.java"))
], structured
assert structured["logPaths"], structured
assert not responses[2]["result"].get("isError", False), responses[2]
text = "\n".join(c.get("text", "") for c in responses[3]["result"]["content"])
assert "makevn format --apply -- -pl :artifactId" in text, text
assert "only if the failure requires it or the scope cannot be narrowed" in text, text
assert "exit code 7" in text, text
assert "without --fast" in text, text
MCP
fi
# A failed test in a project without a formatter must retain its own log and
# backend metadata, including selected tests whose log is not test.log.
cat > "${tmp}/pom.xml" <<'POM'
<project><modelVersion>4.0.0</modelVersion><groupId>fixture</groupId><artifactId>plain</artifactId><version>1</version></project>
POM
cat > "${tmp}/mvnw" <<'MVN'
#!/bin/sh
echo '[ERROR] Original test failure: PostgreSQL connection refused'
echo '[ERROR] Failed to execute goal org.apache.maven.plugins:maven-surefire-plugin:3.5.3:test'
exit 7
MVN
for selection in all ExampleIT ExampleTest; do
  args=()
  [[ "${selection}" == all ]] || args=(--name "${selection}")
  set +e
  bash "${ROOT}/libexec/makevn/backend.sh" test --repo "${tmp}" --compact \
    --metadata-out "${tmp}/metadata" ${args[@]+"${args[@]}"} >"${tmp}/output" 2>&1
  rc=$?
  set -e
  [[ "${rc}" == 7 ]] || { cat "${tmp}/output"; echo "expected exit 7, got ${rc}"; exit 1; }
  log_path="$(sed -n 's/^log_path=//p' "${tmp}/metadata")"
  grep -Fq 'Original test failure: PostgreSQL connection refused' "${log_path}"
  printf '%s\n' '[ERROR] Original test failure: PostgreSQL connection refused' \
    '[ERROR] Failed to execute goal org.apache.maven.plugins:maven-surefire-plugin:3.5.3:test' > "${tmp}/expected-log"
  cmp "${tmp}/expected-log" "${log_path}"
  grep -Fxq 'context=code' "${tmp}/metadata"
  if grep -Fq 'No formatting plugin configured' "${tmp}/output" "${log_path}"; then
    echo 'formatter diagnostic replaced the test failure'; exit 1
  fi
  if grep -Fq 'makevn format --apply' "${tmp}/output"; then
    echo 'unrelated test failure received a formatter hint'; exit 1
  fi
done
# Explicit format requests still report the missing optional capability.
if bash "${ROOT}/libexec/makevn/backend.sh" format --repo "${tmp}" --compact >"${tmp}/output" 2>&1; then
  echo 'format unexpectedly succeeded without a formatter'; exit 1
fi
grep -Fq 'No formatting plugin configured' "${tmp}/output"
echo 'formatting recovery integration tests passed'

