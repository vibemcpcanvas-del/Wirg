# Adaptive Runner v2 — Windows Release Test & Installer Build Script
$ErrorActionPreference = "Stop"

$DesktopRoot = Split-Path -Parent $PSScriptRoot
Push-Location $DesktopRoot
try {
    Write-Host "[1/4] Running Rust unit & integration tests (cargo test)..." -ForegroundColor Cyan
    Push-Location "src-tauri"
    cargo test
    Pop-Location

    Write-Host "[2/4] Installing frontend dependencies..." -ForegroundColor Cyan
    if (Test-Path "package-lock.json") {
        npm ci
    } else {
        npm install
    }

    Write-Host "[3/4] Type-checking & building Modern Black frontend..." -ForegroundColor Cyan
    npm run build

    Write-Host "[4/4] Packaging standalone Windows installers (.exe / .msi)..." -ForegroundColor Cyan
    npm run tauri build

    Write-Host "`nBuild complete! Installers are under:" -ForegroundColor Green
    Write-Host "  desktop\src-tauri\target\release\bundle\nsis\"
    Write-Host "  desktop\src-tauri\target\release\bundle\msi\"
} finally {
    Pop-Location
}
