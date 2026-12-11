# Project-pinned Rust for PowerShell — the Windows twin of scripts/rust-env.sh (x64 and ARM64).
#   . scripts\rust-env.ps1        # dot-source: first run installs, later just activates
#   cargo build --workspace
#   tapkvm_deactivate
# Everything lives outside the project, in the TapKVM cache folder (DECISIONS.md D105):
#   $env:TAPKVM_CACHE, default %LOCALAPPDATA%\tapkvm
#     rust\rustup   RUSTUP_HOME       toolchains (exactly rust-toolchain.toml)
#     rust\cargo    CARGO_HOME        cargo, crate download cache, cargo tools
#     target\       CARGO_TARGET_DIR  build output
#     logs\         bootstrap logs
# Nothing is written to %USERPROFILE%\.cargo or .rustup. Delete the cache folder to remove it.
$TapKvmRoot = Resolve-Path (Join-Path $PSScriptRoot '..')
$global:TAPKVM_OLD_PATH = $env:PATH
$global:TAPKVM_OLD_RUSTUP_HOME = $env:RUSTUP_HOME
$global:TAPKVM_OLD_CARGO_HOME = $env:CARGO_HOME
$global:TAPKVM_OLD_CARGO_TARGET_DIR = $env:CARGO_TARGET_DIR
if (-not $env:TAPKVM_CACHE) { $env:TAPKVM_CACHE = Join-Path $env:LOCALAPPDATA 'tapkvm' }
$env:TAPKVM_LOGS = Join-Path $env:TAPKVM_CACHE 'logs'
# Older versions kept the toolchain and builds inside the project: move them out once.
foreach ($m in @(@('.rust', 'rust'), @('target', 'target'))) {
  $old = Join-Path $TapKvmRoot $m[0]; $new = Join-Path $env:TAPKVM_CACHE $m[1]
  if ((Test-Path $old) -and -not (Test-Path $new)) {
    New-Item -ItemType Directory -Force -Path $env:TAPKVM_CACHE | Out-Null
    Move-Item $old $new
    Write-Host "tapkvm: moved $old -> $new"
  }
}
$env:RUSTUP_HOME = Join-Path $env:TAPKVM_CACHE 'rust\rustup'
$env:CARGO_HOME = Join-Path $env:TAPKVM_CACHE 'rust\cargo'
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $env:TAPKVM_CACHE 'target' }
$env:PATH = (Join-Path $env:CARGO_HOME 'bin') + ';' + $env:PATH

if (-not (Test-Path (Join-Path $env:CARGO_HOME 'bin\rustup.exe'))) {
  Write-Host "tapkvm: installing rustup into $env:TAPKVM_CACHE\rust (one time)..."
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
Write-Host "tapkvm: project Rust active: $(rustc --version); builds in $env:CARGO_TARGET_DIR"
Pop-Location

function global:tapkvm_deactivate {
  $env:PATH = $global:TAPKVM_OLD_PATH
  $env:RUSTUP_HOME = $global:TAPKVM_OLD_RUSTUP_HOME
  $env:CARGO_HOME = $global:TAPKVM_OLD_CARGO_HOME
  $env:CARGO_TARGET_DIR = $global:TAPKVM_OLD_CARGO_TARGET_DIR
  Remove-Item function:tapkvm_deactivate
}
