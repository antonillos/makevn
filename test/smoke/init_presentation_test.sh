#!/usr/bin/env bash
set -euo pipefail
ROOT="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "${tmp}"' EXIT
printf '<project><modelVersion>4.0.0</modelVersion><groupId>x</groupId><artifactId>x</artifactId><version>1</version></project>' > "${tmp}/pom.xml"
MAKEVN_FRONTEND_STATE_METADATA_OUT="${tmp}/state" MAKEVN_BACKEND_DETAIL_OUT="${tmp}/detail" "${ROOT}/bin/makevn" --repo "${tmp}" init > "${tmp}/output"
! grep -q 'makevn init' "${tmp}/output"
! grep -q 'makevn init' "${tmp}/detail"
grep -q 'created:' "${tmp}/detail"
grep -q 'Initialized makevn.' "${tmp}/output"
# Plain shell output keeps its standalone heading when there is no dashboard.
"${ROOT}/bin/makevn" --repo "${tmp}" init --force > "${tmp}/plain"
grep -q 'makevn init' "${tmp}/plain"

# The native state commands keep the same presentation contract through the
# installed Rust dispatcher: dashboard runs carry the items in the detail file
# without a duplicated title, and plain runs keep the standalone heading.
if [[ -x "${ROOT}/target/release/makevn" ]]; then
  native_tmp="$(mktemp -d)"
  mkdir -p "${native_tmp}/bin" "${native_tmp}/libexec/makevn" "${native_tmp}/repo/.git"
  cp "${ROOT}/target/release/makevn" "${native_tmp}/bin/makevn"
  # The dispatcher resolves the install root before routing the state
  # command and only requires the runtime file to exist; native state
  # commands never execute the Bash backend.
  : > "${native_tmp}/libexec/makevn/backend.sh"
  printf '<project><modelVersion>4.0.0</modelVersion></project>' > "${native_tmp}/repo/pom.xml"
  MAKEVN_FRONTEND_STATE_METADATA_OUT="${native_tmp}/state" \
    MAKEVN_BACKEND_DETAIL_OUT="${native_tmp}/detail" \
    MAKEVN_INSTALL_ROOT="${native_tmp}" \
    "${ROOT}/target/release/makevn" --repo "${native_tmp}/repo" init \
    > "${native_tmp}/output"
  ! grep -q 'makevn init' "${native_tmp}/output"
  grep -q 'created:' "${native_tmp}/detail"
  grep -q 'Initialized makevn.' "${native_tmp}/output"
  MAKEVN_INSTALL_ROOT="${native_tmp}" \
    "${ROOT}/target/release/makevn" --repo "${native_tmp}/repo" init --force \
    > "${native_tmp}/plain"
  grep -q 'makevn init' "${native_tmp}/plain"
  rm -rf "${native_tmp}"
fi
printf 'Init presentation tests passed\n'
