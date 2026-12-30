<#
.SYNOPSIS
  TapKVM developer bootstrap for Windows (x64 / ARM64).            docs/DEV.md

.DESCRIPTION
  One command from a fresh clone to a verified dev environment. Re-runnable.
  Logs to %LOCALAPPDATA%\tapkvm\logs\bootstrap-<host>-<time>.log.

    powershell -ExecutionPolicy Bypass -File scripts\bootstrap.ps1
    powershell -ExecutionPolicy Bypass -File scripts\bootstrap.ps1 -Yes -NoVerify

  Steps:
    1. detect Windows version / CPU
    2. tools via winget (asks first): Visual Studio C++ Build Tools (MSVC linker +
       Windows SDK), Git, jq; optional: GStreamer (run the server's test backend),
       Docker Desktop (end-to-end tests, cross builds)
    3. Rust, pinned by rust-toolchain.toml, in the TapKVM cache folder outside the
       project (%LOCALAPPDATA%\tapkvm, DECISIONS.md D105; scripts\rust-env.ps1)
    4. git hooks (.githooks)
    5. verify: cargo build + cargo test
  The project folder holds only the project: builds, toolchain and logs live in
  the cache folder. The built admin page is committed, so Windows needs no
  Node.js. To change the page, use scripts/build-portal.sh (Linux, macOS or WSL).
#>
param(
  [switch]$Yes,
  [switch]$NoVerify
)
$ErrorActionPreference = 'Stop'
$Root = Resolve-Path (Join-Path $PSScriptRoot '..')
Set-Location $Root
if (-not $env:TAPKVM_CACHE) { $env:TAPKVM_CACHE = Join-Path $env:LOCALAPPDATA 'tapkvm' }
$LogDir = Join-Path $env:TAPKVM_CACHE 'logs'
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$Log = Join-Path $LogDir "bootstrap-$env:COMPUTERNAME-$(Get-Date -Format yyyyMMdd-HHmmss).log"
Start-Transcript -Path $Log -Append | Out-Null
$t0 = Get-Date
function Say($m) { Write-Host "`n==> $m" -ForegroundColor Cyan }
function Ask($q) { if ($Yes) { return $true }; $a = Read-Host "    $q [Y/n]"; return ($a -eq '' -or $a -match '^[Yy]') }
function Have($c) { return [bool](Get-Command $c -ErrorAction SilentlyContinue) }
# winget install, idempotent: skipped when the command is already there.
function WingetTool($cmd, $id, $what, [switch]$Optional) {
  if (Have $cmd) { Write-Host "    $what found"; return }
  if (-not (Have 'winget')) { Write-Warning "$what missing and winget not available: install it by hand ($id)"; return }
  $q = if ($Optional) { "Install $what (optional) with winget?" } else { "Install $what with winget?" }
  if (Ask $q) {
    winget install --id $id -e --accept-source-agreements --accept-package-agreements
  } elseif (-not $Optional) { Write-Warning "$what missing" }
}

try {
  Say '1/5 Detecting this machine'
  $arch = $env:PROCESSOR_ARCHITECTURE   # AMD64 or ARM64
  Write-Host "    Windows $([Environment]::OSVersion.Version)  arch $arch"
  Write-Host "    cache folder: $env:TAPKVM_CACHE"

  Say '2/5 Tools (winget)'
  $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
  $component = if ($arch -eq 'ARM64') { 'Microsoft.VisualStudio.Component.VC.Tools.ARM64' } else { 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64' }
  $hasMsvc = (Test-Path $vswhere) -and (& $vswhere -latest -products * -requires $component -property installationPath)
  if ($hasMsvc) { Write-Host '    MSVC C++ Build Tools found' }
  elseif (Ask 'Install Visual Studio 2022 Build Tools (C++ workload, ~3 GB) with winget?') {
    winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-source-agreements --accept-package-agreements `
      --override '--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
  } else { Write-Warning 'MSVC missing: Rust cannot link on Windows without it.' }
  WingetTool 'git' 'Git.Git' 'Git (with Git Bash, which runs the hooks and scripts)'
  WingetTool 'jq' 'jqlang.jq' 'jq'
  WingetTool 'gst-launch-1.0' 'GStreamer.GStreamer' 'GStreamer (server test backend)' -Optional
  WingetTool 'docker' 'Docker.DockerDesktop' 'Docker Desktop (end-to-end tests, cross builds)' -Optional

  Say '3/5 Rust (pinned by rust-toolchain.toml, in the cache folder)'
  . (Join-Path $PSScriptRoot 'rust-env.ps1')
  rustup component add rust-analyzer 2>$null | Out-Null
  Write-Host "    $(rustc --version)"

  Say '4/5 Git hooks'
  if (git rev-parse --git-dir 2>$null) {
    git config core.hooksPath .githooks
    Write-Host '    hooks active (.githooks; run under Git Bash)'
  }

  Say '5/5 Verify: build + unit tests'
  if (-not $NoVerify) {
    cargo build --workspace --locked
    if ($LASTEXITCODE) { throw 'cargo build failed' }
    cargo test --workspace --locked
    if ($LASTEXITCODE) { throw 'cargo test failed' }
  } else { Write-Host '    skipped' }

  $secs = [int]((Get-Date) - $t0).TotalSeconds
  Write-Host "`nDev environment ready in $secs s." -ForegroundColor Green
  Write-Host "  Activate Rust in a shell:  . scripts\rust-env.ps1"
  Write-Host "  Agents start with:         AGENTS.md"
  Write-Host "  Log of this run:           $Log"
}
catch {
  Write-Host "error: $_  (full log: $Log)" -ForegroundColor Red
  exit 1
}
finally { Stop-Transcript | Out-Null }
