# The setup program on a real Windows, as a user has it (D219): over an installation of
# install.ps1 (up to 1.5.1), again over itself while the client runs, after the client replaced
# its own program, and the uninstall. For CI: it changes the programs of the current user.
#   packaging\windows\test\test-setup.ps1 -Setup <setup.exe> -Zip <the zip it was made from>
param(
    [Parameter(Mandatory)][string]$Setup,
    [Parameter(Mandatory)][string]$Zip
)
$ErrorActionPreference = 'Stop'
$app = Join-Path $env:LOCALAPPDATA 'Programs\TapKVM'
$exe = Join-Path $app 'tapkvm-client.exe'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'TapKVM.lnk'
$apps = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$key = "$apps\{6B0C2F3E-7D0B-4E57-9A43-2C1F5B8E7A60}_is1"
$version = ([IO.Path]::GetFileName($Setup) -replace '^tapkvm-client-(.+)-windows-.*$', '$1')
# One run shows each check that fails, because a run on GitHub is slow.
$script:failed = @()
function Check([string]$what, [bool]$ok) {
    if ($ok) { Write-Host "  ok    $what" } else { Write-Host "  FAILED  $what"; $script:failed += $what }
}
function Install([string[]]$more) {
    $log = Join-Path ([IO.Path]::GetTempPath()) 'tapkvm-setup.log'
    $p = Start-Process -Wait -PassThru $Setup -ArgumentList (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$log") + $more)
    Check "the setup program ends well ($($p.ExitCode))" ($p.ExitCode -eq 0)
    if ($p.ExitCode -ne 0) { Get-Content $log | Select-Object -Last 40 | Write-Host; throw 'nothing more to test' }
}
# Start a program and read what it writes, as the updater of the client does (update.rs).
function Start-Piped([string]$arguments) {
    $i = New-Object Diagnostics.ProcessStartInfo $exe, $arguments
    $i.UseShellExecute = $false; $i.RedirectStandardOutput = $true; $i.RedirectStandardError = $true
    [Diagnostics.Process]::Start($i)
}
# A process that Windows made and that never runs. Its program file is in use all the same.
Add-Type -TypeDefinition @'
using System; using System.ComponentModel; using System.Runtime.InteropServices; using System.Text;
public static class Paused {
    [StructLayout(LayoutKind.Sequential)] struct Info { public IntPtr Process, Thread; public int Id, ThreadId; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string app, StringBuilder line, IntPtr pa, IntPtr ta, bool inherit, uint flags, IntPtr env, string dir, byte[] startup, out Info info);
    public static int Start(string exe) {
        byte[] startup = new byte[104];
        BitConverter.GetBytes(104).CopyTo(startup, 0);
        Info info;
        if (!CreateProcessW(exe, null, IntPtr.Zero, IntPtr.Zero, false, 4, IntPtr.Zero, null, startup, out info)) throw new Win32Exception();
        return info.Id;
    }
}
'@
# A client that runs: its window. A computer of GitHub may have no graphics for it.
function Start-Client {
    $p = Start-Piped ''
    if ($p.WaitForExit(8000)) {
        Write-Host "  no window here ($($p.ExitCode)): $($p.StandardError.ReadToEnd().Trim())"
        $p = [Diagnostics.Process]::GetProcessById([Paused]::Start($exe))
    }
    Check 'a client runs' (-not $p.HasExited)
    $p
}
function Check-Version([string]$what) {
    $p = Start-Piped '--version'
    $out = $p.StandardOutput.ReadToEnd().Trim(); $err = $p.StandardError.ReadToEnd().Trim()
    $p.WaitForExit()
    Check "$what runs and is $version" (($p.ExitCode -eq 0) -and ($out -eq "tapkvm-client $version"))
    if ($out -ne "tapkvm-client $version") { Write-Host "        it says '$out' '$err' ($($p.ExitCode))" }
}
if (Test-Path $app) { throw "$app exists: this test is for a computer without TapKVM" }

$work = Join-Path ([IO.Path]::GetTempPath()) "tapkvm-test-$PID"
Expand-Archive -Path $Zip -DestinationPath $work
$from = (Get-ChildItem $work)[0].FullName
$settings = Join-Path $env:APPDATA 'tapkvm'
New-Item -ItemType Directory -Force $settings | Out-Null
Set-Content (Join-Path $settings 'setup-test.txt') 'stays'
$pathBefore = [Environment]::GetEnvironmentVariable('Path', 'User')

Write-Host '== over an installation of install.ps1'
Copy-Item (Join-Path $PSScriptRoot 'install-1.5.ps1') (Join-Path $from 'install.ps1')
powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $from 'install.ps1') -AddToPath | Out-Null
Check 'the script installed the client' ((Test-Path $exe) -and (Test-Path "$apps\TapKVM"))
Install @('/TASKS=addtopath,desktopicon')
Check-Version 'the program'
Check 'the entry of the script is gone from the list of apps' (-not (Test-Path "$apps\TapKVM"))
Check 'its script is gone' (-not (Test-Path (Join-Path $app 'install.ps1')))
Check 'one entry with the version' ((Get-ItemProperty $key).DisplayVersion -eq $version)
Check 'the shortcut is there' (Test-Path $link)
$path = [Environment]::GetEnvironmentVariable('Path', 'User').Split(';')
Check 'the folder is in the PATH one time' (@($path | Where-Object { $_ -eq $app }).Count -eq 1)

Write-Host '== over itself, while a client runs'
$run = Start-Client
Install @()
Check-Version 'the program over itself'
Check 'the client that ran is closed' ($run.WaitForExit(5000))

Write-Host "== after the client's own update"
# As the update does it (update.rs): the program goes aside, the new one takes its name.
Move-Item -Force $exe "$exe.old"
Copy-Item "$exe.old" $exe
Set-ItemProperty $key DisplayVersion '0.0.1'
Check-Version 'the program after its update'
Check 'the list of apps shows the new version' ((Get-ItemProperty $key).DisplayVersion -eq $version)
New-Item -ItemType File -Force (Join-Path $app '.tapkvm-client.exe.lock') | Out-Null

Write-Host '== uninstall'
$run = Start-Client
$un = (Get-ItemProperty $key).UninstallString.Trim('"')
Start-Process -Wait $un -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
foreach ($i in 1..30) { if (-not (Test-Path $app)) { break }; Start-Sleep 1 }
Check 'the folder is gone' (-not (Test-Path $app))
Check 'the entry in the list of apps is gone' (-not (Test-Path $key))
Check 'the shortcut is gone' (-not (Test-Path $link))
Check 'the PATH is as before' ([Environment]::GetEnvironmentVariable('Path', 'User').TrimEnd(';') -eq "$pathBefore".TrimEnd(';'))
Check 'the saved boxes stay' (Test-Path (Join-Path $settings 'setup-test.txt'))
Remove-Item (Join-Path $settings 'setup-test.txt')
Remove-Item -Recurse -Force $work
if ($script:failed) { throw "$($script:failed.Count) checks failed: $($script:failed -join '; ')" }
Write-Host 'setup program: all checks passed'
