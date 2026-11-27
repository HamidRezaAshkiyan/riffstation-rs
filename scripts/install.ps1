#Requires -Version 7.0
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Repo = 'HamidRezaAshkiyan/riffstation-rs'
Write-Host "Fetching latest Riffstation-rs release for Windows..." -ForegroundColor Cyan

$Release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest"
$Asset = $Release.assets | Where-Object { $_.name -match 'setup\.exe$' } | Select-Object -First 1
if (-not $Asset) {
    $Asset = $Release.assets | Where-Object { $_.name -match '\.msi$' } | Select-Object -First 1
}
if (-not $Asset) {
    throw "No Windows installer (.exe or .msi) found in the latest release of $Repo."
}

$InstallerPath = Join-Path ([System.IO.Path]::GetTempPath()) $Asset.name
Write-Host "Downloading $($Asset.name)..." -ForegroundColor Cyan
Invoke-WebRequest -Uri $Asset.browser_download_url -OutFile $InstallerPath

Write-Host "Launching Riffstation-rs installer..." -ForegroundColor Green
if ($InstallerPath.EndsWith('.msi')) {
    Start-Process -FilePath 'msiexec.exe' -ArgumentList "/i `"$InstallerPath`" /qb" -Wait
}
else {
    Start-Process -FilePath $InstallerPath -ArgumentList '/S' -Wait
}

Remove-Item -Path $InstallerPath -Force -ErrorAction SilentlyContinue
Write-Host 'Riffstation-rs installed successfully!' -ForegroundColor Green
