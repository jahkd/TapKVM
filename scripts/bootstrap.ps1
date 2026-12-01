<#
.SYNOPSIS
  TapKVM developer bootstrap for Windows (x64 / ARM64).            docs/DEV.md

.DESCRIPTION
  One command from a fresh clone to a verified dev environment. Re-runnable.
  Logs to logs\bootstrap-<host>-<time>.log.

    powershell -ExecutionPolicy Bypass -File scripts\bootstrap.ps1
    powershell -ExecutionPolicy Bypass -File scripts\bootstrap.ps1 -Yes -NoVerify

  Steps:
    1. detect Windows version / CPU
    2. Visual Studio C++ Build Tools (MSVC linker + Windows SDK) via winget, if missing
    3. Rust, project-local in .rust\ (like a Python venv), exact toolchain from rust-toolchain.toml
    4. git hooks (.githooks)
    5. verify: cargo build + cargo test (server + GUI client)
  The server's *runtime* tools (GStreamer, v4l2) are Linux/Pi-centric; on Windows you
  build and run the client, and run the server with the test backend if GStreamer is
  installed (winget install GStreamer.GStreamer). For e2e tests use Docker Desktop.
#>
param(
  [switch]$Yes,
  [switch]$NoVerify
)
$ErrorActionPreference = 'Stop'
$Root = Resolve-Path (Join-Path $PSScriptRoot '..')
Set-Location $Root
New-Item -ItemType Directory -Force -Path logs | Out-Null
$Log = "logs\bootstrap-$env:COMPUTERNAME-$(Get-Date -Format yyyyMMdd-HHmmss).log"
Start-Transcript -Path $Log -Append | Out-Null
$t0 = Get-Date
function Say($m) { Write-Host "`n==> $m" -ForegroundColor Cyan }
function Ask($q) { if ($Yes) { return $true }; $a = Read-Host "    $q [Y/n]"; return ($a -eq '' -or $a -match '^[Yy]') }

try {
  Say '1/5 Detecting this machine'
  $arch = $env:PROCESSOR_ARCHITECTURE   # AMD64 or ARM64
  Write-Host "    Windows $([Environment]::OSVersion.Version)  arch $arch"

  Say '2/5 MSVC C++ Build Tools'
  $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
  $hasMsvc = (Test-Path $vswhere) -and (& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
  if ($hasMsvc) { Write-Host '    found' }
  elseif (Ask 'Install Visual Studio 2022 Build Tools (C++ workload, ~3 GB) with winget?') {
    winget install --id Microsoft.VisualStudio.2022.BuildTools --accept-source-agreements --accept-package-agreements `
      --override '--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
  } else { Write-Warning 'MSVC missing: Rust cannot link on Windows without it.' }

  Say '3/5 Rust (project-local .rust\, pinned by rust-toolchain.toml)'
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
