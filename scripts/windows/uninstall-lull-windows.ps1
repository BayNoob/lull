# Removes the current user's .lull file association created by install-lull-windows.ps1.
# No administrator rights are needed. Safe to run more than once.

$ErrorActionPreference = 'Stop'

$progId = 'lull.Script'
$base = 'HKCU:\Software\Classes'
$extKey = Join-Path $base '.lull'
$progKey = Join-Path $base $progId

$removed = $false

if (Test-Path -Path $progKey) {
    Remove-Item -Path $progKey -Recurse -Force
    Write-Host "Removed $progKey"
    $removed = $true
} else {
    Write-Host "Not present: $progKey"
}

if (Test-Path -Path $extKey) {
    $current = (Get-ItemProperty -Path $extKey -Name '(Default)' -ErrorAction SilentlyContinue).'(Default)'
    if ($current -eq $progId) {
        Remove-Item -Path $extKey -Recurse -Force
        Write-Host "Removed $extKey"
        $removed = $true
    } else {
        Write-Warning "$extKey points to '$current', not '$progId'; leaving it in place."
    }
} else {
    Write-Host "Not present: $extKey"
}

if (-not ('LullShellNotify' -as [type])) {
    Add-Type -Namespace LullShell -Name Notify -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("shell32.dll")]
public static extern void SHChangeNotify(int wEventId, uint uFlags, System.IntPtr dwItem1, System.IntPtr dwItem2);
'@
}
[LullShell.Notify]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)

if ($removed) {
    Write-Host "lull .lull association removed for the current user."
} else {
    Write-Host "Nothing to remove."
}
