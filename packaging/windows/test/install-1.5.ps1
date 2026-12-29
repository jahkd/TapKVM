<#
.SYNOPSIS
  Per-user install of the TapKVM client (no admin rights, no third-party installer).

.DESCRIPTION
  Copies tapkvm-client.exe (and this script) to %LOCALAPPDATA%\Programs\TapKVM, adds a
  Start-menu shortcut and an "Apps & features" entry for the current user.
  Built into the release zip by scripts/package.sh windows (docs/BUILD.md).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\install.ps1              # install / upgrade
  powershell -ExecutionPolicy Bypass -File .\install.ps1 -AddToPath   # also put tapkvm-client on PATH
  powershell -ExecutionPolicy Bypass -File .\install.ps1 -Uninstall   # remove everything again
#>
[CmdletBinding()]
param(
    [switch]$Uninstall,
    [switch]$AddToPath,
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\TapKVM')
)
$ErrorActionPreference = 'Stop'
$Exe = 'tapkvm-client.exe'
$StartMenu = Join-Path ([Environment]::GetFolderPath('Programs')) 'TapKVM.lnk'
$UninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\TapKVM'

function Remove-FromUserPath([string]$Dir) {
    $p = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not $p) { return }
    $kept = $p.Split(';') | Where-Object { $_ -and ($_.TrimEnd('\') -ne $Dir.TrimEnd('\')) }
    [Environment]::SetEnvironmentVariable('Path', ($kept -join ';'), 'User')
}

if ($Uninstall) {
    Get-Process -Name 'tapkvm-client' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Remove-Item -Force -ErrorAction SilentlyContinue $StartMenu
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $UninstallKey
    Remove-FromUserPath $InstallDir
    if (Test-Path $InstallDir) {
        # This script may run from inside $InstallDir: delete the files, then the folder once we've exited.
        Get-ChildItem $InstallDir | Where-Object { $_.FullName -ne $PSCommandPath } | Remove-Item -Recurse -Force
        Start-Process -WindowStyle Hidden -FilePath 'cmd.exe' -ArgumentList "/c timeout /t 2 >nul & rmdir /s /q `"$InstallDir`""
    }
    Write-Host 'TapKVM removed. Your saved servers stay in %APPDATA%\tapkvm (delete that folder to forget them).'
    exit 0
}

$Src = Join-Path $PSScriptRoot $Exe
if (-not (Test-Path $Src)) { throw "$Exe not found next to install.ps1 ($PSScriptRoot)" }
Get-Process -Name 'tapkvm-client' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item -Force $Src (Join-Path $InstallDir $Exe)
if ($PSCommandPath -ne (Join-Path $InstallDir 'install.ps1')) {
    Copy-Item -Force $PSCommandPath (Join-Path $InstallDir 'install.ps1')
}
foreach ($extra in 'README.txt', 'SHA256SUMS', 'sbom.cdx.json', 'tapkvm.ico', 'THIRD_PARTY_NOTICES.txt', 'LICENSE.txt') {
    $f = Join-Path $PSScriptRoot $extra
    if (Test-Path $f) { Copy-Item -Force $f $InstallDir }
}

$shell = New-Object -ComObject WScript.Shell
$lnk = $shell.CreateShortcut($StartMenu)
$lnk.TargetPath = Join-Path $InstallDir $Exe
$lnk.WorkingDirectory = $InstallDir
$lnk.Description = 'TapKVM client'
$ico = Join-Path $InstallDir 'tapkvm.ico'
if (Test-Path $ico) { $lnk.IconLocation = "$ico,0" }
$lnk.Save()

$version = (& (Join-Path $InstallDir $Exe) --version 2>$null) -replace '^tapkvm-client\s*', ''
New-Item -Force -Path $UninstallKey | Out-Null
$props = @{
    DisplayName     = 'TapKVM client'
    DisplayVersion  = "$version"
    Publisher       = 'TapKVM'
    InstallLocation = $InstallDir
    DisplayIcon     = $(if (Test-Path (Join-Path $InstallDir 'tapkvm.ico')) { Join-Path $InstallDir 'tapkvm.ico' } else { Join-Path $InstallDir $Exe })
    UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$(Join-Path $InstallDir 'install.ps1')`" -Uninstall"
}
foreach ($k in $props.Keys) { New-ItemProperty -Force -Path $UninstallKey -Name $k -Value $props[$k] | Out-Null }
New-ItemProperty -Force -Path $UninstallKey -Name NoModify -Value 1 -PropertyType DWord | Out-Null
New-ItemProperty -Force -Path $UninstallKey -Name NoRepair -Value 1 -PropertyType DWord | Out-Null

if ($AddToPath) {
    Remove-FromUserPath $InstallDir
    $p = [Environment]::GetEnvironmentVariable('Path', 'User')
    [Environment]::SetEnvironmentVariable('Path', (@($p, $InstallDir) | Where-Object { $_ }) -join ';', 'User')
    Write-Host "Added $InstallDir to your PATH (open a new terminal)."
}
Write-Host "TapKVM $version installed to $InstallDir. Start it from the Start menu (TapKVM)."
Write-Host "Uninstall: Settings > Apps > TapKVM client, or install.ps1 -Uninstall"
