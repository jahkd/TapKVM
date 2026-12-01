# Project-local Rust for PowerShell — the Windows twin of scripts/rust-env.sh.
#   . scripts\rust-env.ps1        # dot-source: first run installs into .rust\, later just activates
#   cargo build --workspace
#   tapkvm_deactivate
# Nothing is written to %USERPROFILE%\.cargo or .rustup. Delete .rust\ to remove it.
$TapKvmRoot = Resolve-Path (Join-Path $PSScriptRoot '..')
$global:TAPKVM_OLD_PATH = $env:PATH
$global:TAPKVM_OLD_RUSTUP_HOME = $env:RUSTUP_HOME
$global:TAPKVM_OLD_CARGO_HOME = $env:CARGO_HOME
$env:RUSTUP_HOME = Join-Path $TapKvmRoot '.rust\rustup'
$env:CARGO_HOME = Join-Path $TapKvmRoot '.rust\cargo'
$env:PATH = (Join-Path $env:CARGO_HOME 'bin') + ';' + $env:PATH

if (-not (Test-Path (Join-Path $env:CARGO_HOME 'bin\rustup.exe'))) {
  Write-Host "tapkvm: installing a project-local rustup into $TapKvmRoot\.rust (one time)..."
  New-Item -ItemType Directory -Force -Path $env:RUSTUP_HOME, $env:CARGO_HOME | Out-Null
  $triple = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
  $init = Join-Path $env:TEMP 'rustup-init.exe'
  Invoke-WebRequest -UseBasicParsing -Uri "https://static.rust-lang.org/rustup/dist/$triple/rustup-init.exe" -OutFile $init
  & $init -y --no-modify-path --default-toolchain none --profile minimal
  Remove-Item $init -ErrorAction SilentlyContinue
}
Push-Location $TapKvmRoot
rustup show active-toolchain 2>$null | Out-Null
if ($LASTEXITCODE) { rustup toolchain install | Out-Null }
Write-Host "tapkvm: project Rust active: $(rustc --version)"
Pop-Location

function global:tapkvm_deactivate {
  $env:PATH = $global:TAPKVM_OLD_PATH
  $env:RUSTUP_HOME = $global:TAPKVM_OLD_RUSTUP_HOME
  $env:CARGO_HOME = $global:TAPKVM_OLD_CARGO_HOME
  Remove-Item function:tapkvm_deactivate
}
