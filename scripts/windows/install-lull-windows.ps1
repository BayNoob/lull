# Registers the current user's .lull file association for lull.
# No administrator rights are needed: all keys live under HKCU:\Software\Classes.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\windows\install-lull-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\windows\install-lull-windows.ps1 -LullExe "C:\path\to\lull.exe"

param(
    [string]$LullExe = "",
    [string]$LullRun = ""
)

$ErrorActionPreference = 'Stop'

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$repoRoot = (Resolve-Path (Join-Path $scriptDir '..\..')).Path

if (-not $LullRun) {
    $LullRun = Join-Path $scriptDir 'lull-run.cmd'
}

if (-not $LullExe) {
    $cmd = Get-Command 'lull.exe' -ErrorAction SilentlyContinue
    if ($cmd) {
        $LullExe = $cmd.Source
    } else {
        foreach ($candidate in @(
            (Join-Path $repoRoot 'target\release\lull.exe'),
            (Join-Path $repoRoot 'target\debug\lull.exe')
        )) {
            if (Test-Path -LiteralPath $candidate) {
                $LullExe = $candidate
                break
            }
        }
    }
}

if (-not $LullExe -or -not (Test-Path -LiteralPath $LullExe)) {
    Write-Error "Could not find lull.exe. Build it first (cargo build --release -p lull-cli) or pass -LullExe 'C:\path\to\lull.exe'."
}
if (-not (Test-Path -LiteralPath $LullRun)) {
    Write-Error "Runner wrapper not found: $LullRun"
}

$LullExe = (Resolve-Path -LiteralPath $LullExe).Path
$LullRun = (Resolve-Path -LiteralPath $LullRun).Path

$iconPath = Join-Path $repoRoot 'assets\lull-icon.ico'
if (-not (Test-Path -LiteralPath $iconPath)) {
    Write-Error "Icon not found: $iconPath"
}
$iconPath = (Resolve-Path -LiteralPath $iconPath).Path

$progId = 'lull.Script'
$base = 'HKCU:\Software\Classes'
$extKey = Join-Path $base '.lull'
$progKey = Join-Path $base $progId

New-Item -Path $extKey -Force | Out-Null
Set-ItemProperty -Path $extKey -Name '(Default)' -Value $progId
New-ItemProperty -Path $extKey -Name 'Content Type' -Value 'text/plain' -PropertyType String -Force | Out-Null
New-ItemProperty -Path $extKey -Name 'PerceivedType' -Value 'text' -PropertyType String -Force | Out-Null

New-Item -Path $progKey -Force | Out-Null
Set-ItemProperty -Path $progKey -Name '(Default)' -Value 'lull Script'

$iconKey = Join-Path $progKey 'DefaultIcon'
New-Item -Path $iconKey -Force | Out-Null
Set-ItemProperty -Path $iconKey -Name '(Default)' -Value "$iconPath,0"

$openKey = Join-Path $progKey 'shell\open\command'
New-Item -Path $openKey -Force | Out-Null
$openCommand = '"' + $LullRun + '" "%1" "' + $LullExe + '"'
Set-ItemProperty -Path $openKey -Name '(Default)' -Value $openCommand

# Tell Explorer that file associations changed so icons refresh without sign-out.
if (-not ('LullShellNotify' -as [type])) {
    Add-Type -Namespace LullShell -Name Notify -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("shell32.dll")]
public static extern void SHChangeNotify(int wEventId, uint uFlags, System.IntPtr dwItem1, System.IntPtr dwItem2);
'@
}
[LullShell.Notify]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)

Write-Host "lull .lull association installed for the current user."
Write-Host "  Extension : $extKey -> $progId"
Write-Host "  ProgID    : $progKey"
Write-Host "  Icon      : $iconPath"
Write-Host "  Open with : $LullRun"
Write-Host "  lull.exe  : $LullExe"
Write-Host "Double-click a .lull file in Explorer to run it in a console window that stays open."
