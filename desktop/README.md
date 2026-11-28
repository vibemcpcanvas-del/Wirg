# Adaptive Runner v2 (Tauri Desktop)

Modern Black desktop app built with **Tauri v2 (Rust)** + **React / TypeScript / Tailwind CSS**, maintaining 100% compatibility with existing `.adaptive-runner/projects/` and `keymap.json` / `input_rules` files.

## Prerequisites (Windows)
- Rust toolchain (`rustup`, MSVC build tools)
- Node.js 18+ and `npm`
- Microsoft Edge WebView2 (pre-installed on Windows 11)

## Run Tests & Development Mode
```powershell
# 1. Rust unit + end-to-end integration tests
cd desktop\src-tauri
cargo test

# 2. Launch Tauri desktop app in dev mode
cd ..
npm install
npm run tauri dev
```

## Build Standalone Windows Installer (`.exe` / `.msi`)
```powershell
powershell -ExecutionPolicy Bypass -File desktop\scripts\build_windows_release.ps1
```
Output installers are generated under `desktop/src-tauri/target/release/bundle/nsis/` and `msi/`.
