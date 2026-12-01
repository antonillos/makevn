#!/usr/bin/env bash
# Snapshot freshness preflight: stale SNAPSHOT detection and karate-all warning.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

fail() {
  printf '%s\n' "FAIL: $*" >&2
  exit 1
}

work_root="$(mktemp -d "${TMPDIR:-/tmp}/makevn-snapshot-XXXXXX")"
trap 'rm -rf "${work_root}"' EXIT

# Reactor with one SNAPSHOT module producing a main JAR.
reactor="${work_root}/code"
mkdir -p "${reactor}/product-events/target"
cat > "${reactor}/pom.xml" <<'EOF'
<?xml version="1.0"?>
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>example</groupId>
  <artifactId>reactor</artifactId>
  <version>1.0.0-SNAPSHOT</version>
  <packaging>pom</packaging>
  <modules>
    <module>product-events</module>
  </modules>
</project>
EOF
cat > "${reactor}/product-events/pom.xml" <<'EOF'
<?xml version="1.0"?>
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>example</groupId>
  <artifactId>product-events</artifactId>
  <version>0.54.0-SNAPSHOT</version>
</project>
EOF
touch "${reactor}/product-events/target/product-events-0.54.0-SNAPSHOT.jar"

# Local repository cache holding an older snapshot of that module.
local_repo="${work_root}/m2"
snapdir="${local_repo}/example/product-events/0.54.0-SNAPSHOT"
mkdir -p "${snapdir}"
touch -t 200001010000 "${snapdir}/product-events-0.54.0-SNAPSHOT.jar"

# Consumer POM (the Karate module) depending on that same SNAPSHOT.
karate="${work_root}/e2e/karate"
mkdir -p "${karate}"
cat > "${karate}/pom.xml" <<'EOF'
<?xml version="1.0"?>
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>example</groupId>
  <artifactId>karate</artifactId>
  <version>1</version>
  <dependencies>
    <dependency>
      <groupId>example</groupId>
      <artifactId>product-events</artifactId>
      <version>0.54.0-SNAPSHOT</version>
    </dependency>
  </dependencies>
</project>
EOF

report="$(python3 -B "${ROOT_DIR}/libexec/makevn/common/snapshot_freshness.py" \
  "${karate}/pom.xml" "${reactor}/pom.xml" "${local_repo}")" && rc=0 || rc=$?
[[ "${rc}" == 3 ]] || fail "expected stale exit 3, got ${rc}"
[[ "${report}" == *'example:product-events:0.54.0-SNAPSHOT older'* ]] \
  || fail "expected stale entry, got: ${report}"

# Fresh cache: reactor output not newer than the resolved snapshot.
touch -t 209901010000 "${snapdir}/product-events-0.54.0-SNAPSHOT.jar"
python3 -B "${ROOT_DIR}/libexec/makevn/common/snapshot_freshness.py" \
  "${karate}/pom.xml" "${reactor}/pom.xml" "${local_repo}" >/dev/null \
  || fail "fresh snapshot must not be reported"
touch -t 200001010000 "${snapdir}/product-events-0.54.0-SNAPSHOT.jar"

# Missing resolved snapshot counts as stale too.
rm -rf "${local_repo}"
report="$(python3 -B "${ROOT_DIR}/libexec/makevn/common/snapshot_freshness.py" \
  "${karate}/pom.xml" "${reactor}/pom.xml" "${local_repo}")" && rc=0 || rc=$?
[[ "${rc}" == 3 ]] || fail "expected missing-snapshot exit 3, got ${rc}"
[[ "${report}" == *missing* ]] || fail "expected missing marker, got: ${report}"

# Another version and cyclic properties cannot match the built artifact.
cat > "${karate}/pom.xml" <<'EOF'
<project>
  <properties><loop>${loop}</loop></properties>
  <dependencies>
    <dependency><groupId>example</groupId><artifactId>product-events</artifactId><version>9.0-SNAPSHOT</version></dependency>
    <dependency><groupId>example</groupId><artifactId>product-events</artifactId><version>${loop}</version></dependency>
  </dependencies>
</project>
EOF
python3 -B "${ROOT_DIR}/libexec/makevn/common/snapshot_freshness.py" \
  "${karate}/pom.xml" "${reactor}/pom.xml" "${local_repo}" >/dev/null \
  || fail "different versions and cyclic properties must not be reported"

# Non-SNAPSHOT versions and unrelated dependencies are ignored.
cat > "${karate}/pom.xml" <<'EOF'
<?xml version="1.0"?>
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>example</groupId>
  <artifactId>karate</artifactId>
  <version>1</version>
  <dependencies>
    <dependency>
      <groupId>other</groupId>
      <artifactId>unrelated</artifactId>
      <version>0.54.0-SNAPSHOT</version>
    </dependency>
    <dependency>
      <groupId>example</groupId>
      <artifactId>product-events</artifactId>
      <version>1.0.0</version>
    </dependency>
  </dependencies>
</project>
EOF
python3 -B "${ROOT_DIR}/libexec/makevn/common/snapshot_freshness.py" \
  "${karate}/pom.xml" "${reactor}/pom.xml" "${local_repo}" >/dev/null \
  || fail "unrelated or non-snapshot dependencies must not be reported"

# karate-all integration: the warning surfaces after the package phase and never
# alters the run outcome.
karate_all="${work_root}/repo"
mkdir -p "${karate_all}/e2e/karate"
cp "${karate}/pom.xml" "${karate_all}/e2e/karate/pom.xml"
mkdir -p "${karate_all}/code/product-events"
cp "${reactor}/pom.xml" "${karate_all}/code/pom.xml"
cp "${reactor}/product-events/pom.xml" "${karate_all}/code/product-events/pom.xml"
cat > "${karate_all}/e2e/karate/pom.xml" <<'EOF'
<?xml version="1.0"?>
<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>example</groupId>
  <artifactId>karate</artifactId>
  <version>1</version>
  <dependencies>
    <dependency>
      <groupId>example</groupId>
      <artifactId>product-events</artifactId>
      <version>0.54.0-SNAPSHOT</version>
    </dependency>
  </dependencies>
</project>
EOF
mkdir -p "${karate_all}/code/product-events/target"
touch "${karate_all}/code/product-events/target/product-events-0.54.0-SNAPSHOT.jar"
mkdir -p "${karate_all}/.makevn"
printf 'MAKEVN_USE_MVND=false\n' > "${karate_all}/.makevn/config"
# Emulate the real dispatch context: a fresh bash -e process in which cmd_karate_all
# is invoked bare exactly like cli.sh's case branch. If the warn path aborts the
# function, the process exits nonzero and the warning never prints.
mkdir -p "${work_root}/maven-config"
printf '<settings><localRepository>%s</localRepository></settings>\n' "${local_repo}" \
  > "${work_root}/maven-config/settings.xml"
MAVEN_CONFIG="${work_root}/maven-config" MAVEN_ARGS= MAVEN_OPTS= bash -e -c "
  cd '${ROOT_DIR}'
  source libexec/makevn/common.sh
  source libexec/makevn/commands/run.sh
  source libexec/makevn/commands/karate.sh
  makevn_detect_maven_base_path() { echo '${karate_all}/code'; }
  makevn_detect_app_runnable() { return 0; }
  makevn_app_health_url() { echo http://localhost/health; }
  makevn_detect_karate_base_path() { echo '${karate_all}/e2e/karate'; }
  MAKEVN_LIBEXEC_DIR='${ROOT_DIR}/libexec/makevn'
  cmd_karate_docker_up() { :; }
  cmd_docker_ps_required() { :; }
  cmd_package() { :; }
  cmd_run_app_bg() { :; }
  cmd_stop_app() { :; }
  cmd_karate_test() { :; }
  cmd_karate_all '${karate_all}'
" > "${work_root}/out.log" 2>&1 || fail "karate-all aborted under errexit"
[[ "$(< "${work_root}/out.log")" == *'Missing or stale local SNAPSHOT JARs for Karate'* ]] \
  || fail "karate-all must warn on a stale snapshot"

echo "Snapshot freshness tests passed"
