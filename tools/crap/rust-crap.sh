#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(CDPATH= cd -- "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT_DIR="${ROOT_DIR}/target/crap"
trap 'status=$?; if [[ ${status} -ne 0 ]]; then
  printf ">>> CRAP failure\nRust evidence collection failed (exit %s).\nSee preceding CI output and the crap-reports artifact (target/crap).\n<<<\n" "${status}" >&2
fi' EXIT

command -v cargo >/dev/null 2>&1 || { printf 'Error: cargo is required.\n' >&2; exit 2; }
cargo llvm-cov --version >/dev/null 2>&1 || { printf 'Error: cargo-llvm-cov is required.\n' >&2; exit 2; }
cargo crap --version >/dev/null 2>&1 || { printf 'Error: cargo-crap is required.\n' >&2; exit 2; }

mkdir -p "${OUT_DIR}"
cargo llvm-cov \
  --manifest-path "${ROOT_DIR}/rust/dispatcher/Cargo.toml" \
  --all-targets --lcov --output-path "${OUT_DIR}/rust-coverage.lcov" \
  -- --test-threads=1 \
  >"${OUT_DIR}/rust-coverage.log" 2>&1 || {
    tail -n 80 "${OUT_DIR}/rust-coverage.log" >&2
    exit 2
  }

cargo crap \
  --path "${ROOT_DIR}/rust/dispatcher" \
  --lcov "${OUT_DIR}/rust-coverage.lcov" \
  --threshold 8 --format json --output "${OUT_DIR}/rust-report.json" \
  >"${OUT_DIR}/rust-crap.log" 2>&1 || {
    rc=$?
    tail -n 80 "${OUT_DIR}/rust-crap.log" >&2
    [[ ${rc} -eq 1 && -s "${OUT_DIR}/rust-report.json" ]] || exit 2
  }

trap - EXIT
cargo run --quiet --locked --manifest-path "${ROOT_DIR}/rust/dispatcher/Cargo.toml" --bin makevn-crap -- validate-rust --rust "${OUT_DIR}/rust-report.json"
