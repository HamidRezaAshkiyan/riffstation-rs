#Requires -Version 7.0
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RootDir = Split-Path -Parent $PSScriptRoot
Push-Location $RootDir
try {
    if (-not (Test-Path -Path 'node_modules')) {
        Write-Host 'Installing frontend dependencies...' -ForegroundColor Cyan
        npm install
    }
    Write-Host 'Starting Riffstation-rs in development mode...' -ForegroundColor Emerald
    npm run tauri:dev
}
finally {
    Pop-Location
}
