# Make the setup program of the client from a release zip (D219). Needs Windows and Inno Setup 6.
#   packaging\windows\setup.ps1 -Zip tapkvm-client-1.6.0-windows-x64.zip -Out dist
param(
    [Parameter(Mandatory)][string]$Zip,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'
$name = [IO.Path]::GetFileNameWithoutExtension($Zip)
if ($name -notmatch '^tapkvm-client-(.+)-windows-(x64|arm64)$') { throw "$Zip is not a client zip for Windows" }
$version, $arch = $Matches[1], $Matches[2]
$work = Join-Path ([IO.Path]::GetTempPath()) "tapkvm-setup-$PID"
New-Item -ItemType Directory -Force $work, $Out | Out-Null
try {
    Expand-Archive -Path $Zip -DestinationPath $work
    $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    if (-not (Test-Path $iscc)) {
        choco install innosetup --version 6.7.1 -y --no-progress
        if ($LASTEXITCODE -ne 0) { throw 'Inno Setup could not be installed' }
    }
    $iss = Join-Path $PSScriptRoot 'tapkvm.iss'
    & $iscc /Qp "/DAppVersion=$version" "/DAppArch=$arch" "/DSourceDir=$(Join-Path $work $name)" "/O$((Resolve-Path $Out).Path)" $iss
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
} finally {
    Remove-Item -Recurse -Force $work
}
