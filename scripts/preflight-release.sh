#!/usr/bin/env bash
set -Eeuo pipefail

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$project_root"

echo "==> pnpm install --frozen-lockfile"
pnpm install --frozen-lockfile

echo "==> pnpm lint"
pnpm lint

echo "==> pnpm exec tsc --noEmit"
pnpm exec tsc --noEmit

echo "==> pnpm exec tsc --noEmit -p site"
pnpm exec tsc --noEmit -p site

echo "==> pnpm test"
pnpm test

echo "==> pnpm supply-chain"
pnpm supply-chain

echo "==> node --test scripts/release.test.mjs scripts/changelog.test.mjs scripts/license-rtf.test.mjs scripts/supply-chain.test.mjs"
node --test scripts/release.test.mjs scripts/changelog.test.mjs scripts/license-rtf.test.mjs scripts/supply-chain.test.mjs

echo "==> cargo fmt --all --check"
cargo fmt --all --check

echo "==> cargo fmt --all --check --manifest-path src-tauri/Cargo.toml"
cargo fmt --all --check --manifest-path src-tauri/Cargo.toml

echo "==> cargo test --locked --manifest-path src-tauri/Cargo.toml"
cargo test --locked --manifest-path src-tauri/Cargo.toml

echo "==> cargo test --locked --workspace"
cargo test --locked --workspace

echo "==> Release preflight passed"
