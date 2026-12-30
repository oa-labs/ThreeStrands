#!/usr/bin/env bash
set -Eeuo pipefail

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$project_root"

# Stage 1: fast checks run sequentially and fail fast before heavy test suites.
echo "==> pnpm install --frozen-lockfile"
pnpm install --frozen-lockfile

echo "==> pnpm lint"
pnpm lint

echo "==> pnpm exec tsc --noEmit"
pnpm exec tsc --noEmit

echo "==> pnpm exec tsc --noEmit -p site"
pnpm exec tsc --noEmit -p site

echo "==> pnpm supply-chain"
pnpm supply-chain

echo "==> cargo fmt --all --check"
cargo fmt --all --check

echo "==> cargo fmt --all --check --manifest-path src-tauri/Cargo.toml"
cargo fmt --all --check --manifest-path src-tauri/Cargo.toml

# Stage 2: run the frontend/script and Rust test chains concurrently. The two
# cargo commands stay sequential within their chain because they share
# CARGO_TARGET_DIR.
rust_log="$(mktemp "${TMPDIR:-/tmp}/threestrands-preflight-rust.XXXXXX")"
rust_pid=""
stop_rust() {
  if [[ -n "$rust_pid" ]]; then
    pkill -P "$rust_pid" 2>/dev/null || true
    kill "$rust_pid" 2>/dev/null || true
    wait "$rust_pid" 2>/dev/null || true
    rust_pid=""
  fi
}
cleanup() {
  stop_rust
  rm -f "$rust_log"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

(
  echo "==> cargo test --locked --manifest-path src-tauri/Cargo.toml" &&
  cargo test --locked --manifest-path src-tauri/Cargo.toml &&
  echo "==> cargo test --locked --workspace" &&
  cargo test --locked --workspace
) >"$rust_log" 2>&1 &
rust_pid=$!

js_status=0
(
  echo "==> pnpm test" &&
  pnpm test &&
  echo "==> pnpm lint:types" &&
  pnpm lint:types &&
  echo "==> node --test scripts/release.test.mjs scripts/changelog.test.mjs scripts/license-rtf.test.mjs scripts/supply-chain.test.mjs" &&
  node --test scripts/release.test.mjs scripts/changelog.test.mjs scripts/license-rtf.test.mjs scripts/supply-chain.test.mjs
) || js_status=$?

if [[ "$js_status" -ne 0 ]]; then
  stop_rust
  if [[ -s "$rust_log" ]]; then
    cat "$rust_log"
  fi
  exit "$js_status"
fi

rust_status=0
wait "$rust_pid" || rust_status=$?
rust_pid=""
cat "$rust_log"
if [[ "$rust_status" -ne 0 ]]; then
  exit "$rust_status"
fi

echo "==> Release preflight passed"
