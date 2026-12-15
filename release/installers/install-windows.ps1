<#
.SYNOPSIS
    Builds from source and installs A.U.R.A. Standard Edition (Rust) on Windows.

.DESCRIPTION
    Per-user installation into %LOCALAPPDATA%\Programs\AURA-Standard (no Administrator
    privileges required). Creates a Start Menu shortcut, optional Desktop shortcut,
    and Windows Installed Apps (Add/Remove Programs) entry.

.EXAMPLE
    .\release\installers\install-windows.ps1
    .\release\installers\install-windows.ps1 -DesktopShortcut
    .\release\installers\install-windows.ps1 -SkipBuild
    .\release\installers\install-windows.ps1 -Uninstall
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$DesktopShortcut,
    [switch]$Uninstall
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot   = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$CrateDir   = Join-Path $RepoRoot "Adaptive-Underworld-Recon-Array"
$CargoToml  = Join-Path $CrateDir "Cargo.toml"
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\AURA-Standard"
$StartLink  = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\A.U.R.A. Standard Edition.lnk"
$DeskLink   = Join-Path ([Environment]::GetFolderPath("Desktop")) "A.U.R.A. Standard Edition.lnk"
$RegKey     = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AURA-Standard-Edition"

if ($Uninstall) {
    Write-Host "=== Uninstalling A.U.R.A. Standard Edition (Windows) ===" -ForegroundColor Cyan
    if (Test-Path $StartLink)  { Remove-Item -Force $StartLink }
    if (Test-Path $DeskLink)   { Remove-Item -Force $DeskLink }
    if (Test-Path $InstallDir) { Remove-Item -Recurse -Force $InstallDir }
    if (Test-Path $RegKey)     { Remove-Item -Recurse -Force $RegKey }
    Write-Host "Removed installed files, shortcuts, and registry entry. User config was preserved." -ForegroundColor Green
    exit 0
}

Write-Host "=== A.U.R.A. Standard Edition — Windows Installer ===" -ForegroundColor Cyan

# Read version from Cargo.toml
$Version = "1.0.0-beta-2"
if (Test-Path $CargoToml) {
    $cargoText = Get-Content -Path $CargoToml -Raw
    if ($cargoText -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    }
}

$BuiltExe = Join-Path $CrateDir "target\release\aura.exe"

if (-not $SkipBuild) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "Rust toolchain (cargo) not found. Install Rust 1.100.1+ from https://rustup.rs and re-run."
    }
    Write-Host "[1/3] Building release binary (cargo build --release)..." -ForegroundColor Cyan
    Push-Location $CrateDir
    try {
        & cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path $BuiltExe)) {
    throw "Release binary not found at $BuiltExe. Run without -SkipBuild to compile first."
}

Write-Host "[2/3] Installing to $InstallDir..." -ForegroundColor Cyan
New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
Copy-Item -Path $BuiltExe -Destination (Join-Path $InstallDir "aura.exe") -Force

foreach ($doc in @("README.md", "USER_GUIDE.md", "CHANGELOG.md", "LICENSE", "LEGAL.md")) {
    $src = Join-Path $RepoRoot $doc
    if (Test-Path $src) {
        Copy-Item -Path $src -Destination (Join-Path $InstallDir $doc) -Force
    }
}

$InstalledExe = Join-Path $InstallDir "aura.exe"

# Create Start Menu (and optional Desktop) shortcuts
$WshShell = New-Object -ComObject WScript.Shell
$sc = $WshShell.CreateShortcut($StartLink)
$sc.TargetPath = $InstalledExe
$sc.WorkingDirectory = $InstallDir
$sc.Description = "Adaptive Underworld Recon Array (A.U.R.A.) Standard Edition"
$sc.Save()

if ($DesktopShortcut) {
    $dsc = $WshShell.CreateShortcut($DeskLink)
    $dsc.TargetPath = $InstalledExe
    $dsc.WorkingDirectory = $InstallDir
    $dsc.Description = "Adaptive Underworld Recon Array (A.U.R.A.) Standard Edition"
    $dsc.Save()
}

# Register per-user Add/Remove Programs entry
New-Item -Path $RegKey -Force | Out-Null
$UninstallCmd = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -Uninstall"
Set-ItemProperty -Path $RegKey -Name "DisplayName"      -Value "A.U.R.A. Standard Edition"
Set-ItemProperty -Path $RegKey -Name "DisplayVersion"   -Value $Version
Set-ItemProperty -Path $RegKey -Name "Publisher"        -Value "JeffTheNerdDev96"
Set-ItemProperty -Path $RegKey -Name "InstallLocation"  -Value $InstallDir
Set-ItemProperty -Path $RegKey -Name "DisplayIcon"      -Value $InstalledExe
Set-ItemProperty -Path $RegKey -Name "UninstallString"  -Value $UninstallCmd
Set-ItemProperty -Path $RegKey -Name "NoModify"         -Value 1 -Type DWord
Set-ItemProperty -Path $RegKey -Name "NoRepair"         -Value 1 -Type DWord

Write-Host "[3/3] Checking EVE Online log directory..." -ForegroundColor Cyan
$EveLogs = Join-Path ([Environment]::GetFolderPath("MyDocuments")) "EVE\logs"
if (Test-Path $EveLogs) {
    Write-Host "Detected EVE Online logs at: $EveLogs" -ForegroundColor Green
}

Write-Host ""
Write-Host "Installation complete!" -ForegroundColor Green
Write-Host "  Binary:     $InstalledExe"
Write-Host "  Start Menu: $StartLink"
if ($DesktopShortcut) {
    Write-Host "  Desktop:    $DeskLink"
}
