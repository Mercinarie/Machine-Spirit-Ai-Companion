<#
.SYNOPSIS
  Lane G's "nothing online" check: blocks the companion's own programs in Windows Firewall
  (both directions), or removes the block again. Run from an elevated PowerShell.

.DESCRIPTION
  -Block adds rules named "Machine Spirit test block: ..." for:
    target\release\machine-spirit.exe and machine-spirit-say.exe (this repo's release build),
    uv.exe (the one the companion runs), the voice venv's python.exe and the base Python
    it points to (voice\.venv\pyvenv.cfg "home").
  -Remove deletes every rule with that name prefix. -Status lists them.

  The body window runs in msedgewebview2.exe, which Windows shares with other programs, so
  it is not blocked here (blocking it would break other apps); its content security policy
  (default-src 'self') already forbids any network request, the build has no HTTP client,
  and WebView2's own background services are switched off by the body window's browser
  switches (BROWSER_ARGS in app/src-tauri/src/body_window.rs). The base Python is shared with anything else that uses the same uv Python; the
  block is meant for the test hour only.

  Leave the companion running through the hour and use it as usual (pop-ups, say lines,
  hotkey, wake word). Afterwards read core.log and the measure log (docs/acceptance.md).

.EXAMPLE
  pwsh -File tools/firewall-test.ps1 -Block     # elevated
  pwsh -File tools/firewall-test.ps1 -Status
  pwsh -File tools/firewall-test.ps1 -Remove    # elevated, after the hour
#>
[CmdletBinding(DefaultParameterSetName = 'Status')]
param(
  [Parameter(ParameterSetName = 'Block')][switch]$Block,
  [Parameter(ParameterSetName = 'Remove')][switch]$Remove,
  [Parameter(ParameterSetName = 'Status')][switch]$Status
)
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$Prefix = 'Machine Spirit test block'

function Get-Programs {
  $list = @(
    (Join-Path $Root 'target\release\machine-spirit.exe'),
    (Join-Path $Root 'target\release\machine-spirit-say.exe'),
    (Join-Path $Root 'voice\.venv\Scripts\python.exe')
  )
  $uv = (Get-Command uv -ErrorAction SilentlyContinue).Source
  if ($uv) { $list += $uv }
  $cfg = Join-Path $Root 'voice\.venv\pyvenv.cfg'
  if (Test-Path $cfg) {
    $home_ = (Get-Content $cfg | Where-Object { $_ -match '^home\s*=' }) -replace '^home\s*=\s*', ''
    if ($home_) { $list += (Join-Path $home_.Trim() 'python.exe') }
  }
  return $list | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -Unique
}

function Assert-Admin {
  $p = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
  if (-not $p.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run this from an elevated PowerShell (Run as administrator).'
  }
}

if ($Block) {
  Assert-Admin
  foreach ($prog in Get-Programs) {
    foreach ($dir in 'Outbound', 'Inbound') {
      $name = "$Prefix`: $dir $(Split-Path $prog -Leaf) ($prog)"
      New-NetFirewallRule -DisplayName $name -Direction $dir -Program $prog -Action Block -Profile Any | Out-Null
      "blocked $dir`: $prog"
    }
  }
  "Started $(Get-Date -Format s). Remove after an hour with: pwsh -File tools/firewall-test.ps1 -Remove"
}
elseif ($Remove) {
  Assert-Admin
  $rules = @(Get-NetFirewallRule -DisplayName "$Prefix*" -ErrorAction SilentlyContinue)
  $rules | Remove-NetFirewallRule
  "removed $($rules.Count) rules at $(Get-Date -Format s)"
}
else {
  $rules = @(Get-NetFirewallRule -DisplayName "$Prefix*" -ErrorAction SilentlyContinue)
  if ($rules) { $rules | Select-Object DisplayName, Enabled, Direction, Action | Format-Table -AutoSize | Out-String -Width 220 }
  else { 'no Machine Spirit test block rules' }
  'Programs that -Block would cover:'
  Get-Programs | ForEach-Object { "  $_" }
}
