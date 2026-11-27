#Requires -Version 7.0
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RootDir = Split-Path -Parent $PSScriptRoot
Push-Location $RootDir
try {
    if (-not (Test-Path -Path 'node_modules')) {
        npm install
    }

    Write-Host 'Running frontend typecheck & build...' -ForegroundColor Cyan
    npm run build

    Write-Host 'Running Rust DSP & analysis test suite...' -ForegroundColor Cyan
    Push-Location 'src-tauri'
    try {
        cargo test
    }
    finally {
        Pop-Location
    }

    Write-Host 'Building native Riffstation-rs Windows installers...' -ForegroundColor Green
    npm run tauri:build -- @args
}
finally {
    Pop-Location
}
