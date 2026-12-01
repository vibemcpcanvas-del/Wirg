#!/usr/bin/env bash
set -euo pipefail

# Reproducible Linux VM bootstrap for Adaptive Runner v3.4.0
# Restores system Tauri v2 libs, Rust/Cargo toolchain, desktop/node_modules, and runs full 15/15 gates.

WITH_WIN_TARGET=0
SKIP_GATES=0

for arg in "$@"; do
  case "$arg" in
    --with-win-target) WITH_WIN_TARGET=1 ;;
    --skip-gates) SKIP_GATES=1 ;;
    *)
      echo "Unknown option: $arg" >&2
      echo "Usage: bash scripts/bootstrap_linux_vm.sh [--with-win-target] [--skip-gates]" >&2
      exit 2
      ;;
  esac
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir -p "$HOME/tmp"
export TMPDIR="$HOME/tmp"

echo "[1/4] Checking Linux Tauri v2 + native-io system dev libraries..."
if command -v apt-get >/dev/null 2>&1; then
  PKGS=(
    pkg-config
    build-essential
    libglib2.0-dev
    libgtk-3-dev
    libwebkit2gtk-4.1-dev
    libayatana-appindicator3-dev
    librsvg2-dev
    libssl-dev
    libudev-dev
    libxtst-dev
    libxdo-dev
    libxi-dev
  )
  MISSING=()
  for p in "${PKGS[@]}"; do
    if ! dpkg-query -W -f='${Status}\n' "$p" 2>/dev/null | grep -qx "install ok installed"; then
      MISSING+=("$p")
    fi
  done
  if [ "${#MISSING[@]}" -gt 0 ]; then
    echo "Installing missing apt packages: ${MISSING[*]}"
    sudo apt-get update -qq
    sudo apt-get -f install -y -qq
    sudo apt-get install -y -qq "${MISSING[@]}"
  else
    echo "All required apt packages already installed."
  fi
fi

echo "[2/4] Checking Rust / Cargo toolchain..."
if [ -f "/usr/local/cargo/env" ]; then
  # shellcheck disable=SC1091
  source "/usr/local/cargo/env"
elif [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "Installing rustup + stable toolchain..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
  if [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
  fi
fi

rustc --version
cargo --version

if [ "$WITH_WIN_TARGET" -eq 1 ]; then
  echo "Adding x86_64-pc-windows-gnu cross-check target..."
  rustup target add x86_64-pc-windows-gnu
fi

echo "[3/4] Installing desktop/node_modules..."
cd "$REPO_ROOT/desktop"
if [ -f package-lock.json ]; then
  npm ci --no-audit --no-fund || npm install --no-audit --no-fund
else
  npm install --no-audit --no-fund
fi

if [ "$SKIP_GATES" -eq 0 ]; then
  echo "[4/4] Running full unified verification gates (15/15)..."
  cd "$REPO_ROOT"
  python3 scripts/run_all_v3_gates.py --with-cargo --with-frontend
else
  echo "[4/4] Skipped unified gates (--skip-gates)."
fi

echo "[bootstrap_linux_vm] COMPLETE"
