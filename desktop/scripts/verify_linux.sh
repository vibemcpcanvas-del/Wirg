#!/usr/bin/env bash
# Adaptive Runner v2 — Linux Native + Optional Windows Cross-Check Script
set -euo pipefail

DESKTOP_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$DESKTOP_ROOT"

echo "[1/4] Running Rust unit & integration tests on Linux (sandbox-safe)..."
(cd src-tauri && cargo test)

echo "[2/4] Type-checking native-io cross-platform feature (enigo + rdev)..."
(cd src-tauri && cargo check --features native-io)

echo "[3/4] Building Modern Black frontend..."
if [ -f package-lock.json ]; then
  npm ci
else
  npm install
fi
npm run build

echo "[4/4] Optional Windows target cross-check..."
if command -v cargo-xwin >/dev/null 2>&1; then
  (cd src-tauri && cargo xwin check --target x86_64-pc-windows-msvc)
else
  echo "  (skipped: install cargo-xwin to cross-check x86_64-pc-windows-msvc on Linux)"
fi

echo "Linux verification completed successfully."
