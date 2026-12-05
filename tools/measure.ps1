<#
.SYNOPSIS
  Measures what the Machine Spirit companion costs, per process, against the plan's
  performance budget (plan section 1, "Performance budget"), or logs its health over a
  long run.

.DESCRIPTION
  Finds the running companion (machine-spirit.exe, not its --guard copy) and every process
  under it: the body window (msedgewebview2.exe), the voice service (uv.exe, python.exe),
  the local model (llama-server.exe, standalone plan milestone 5: it must be gone while
  gaming) and any orca.exe call in flight. For -Seconds it samples every -Interval seconds:

    CPU         % of one core, averaged over the run (process CPU time / wall time)
    Memory      working set and private bytes (average and peak)
    GPU         engine utilisation summed over the process's engines (Windows counter
                \GPU Engine(*)\Utilization Percentage) and dedicated GPU memory
                (\GPU Process Memory(*)\Dedicated Usage), average and peak
    Microphone  whether any companion process holds an Active capture session (Core
                Audio, the same thing the taskbar microphone indicator shows)
    Orca calls  "orca call:" lines the core wrote to core.log during the run
    Network     non-loopback TCP connections and UDP endpoints owned by companion
                processes (should always be 0; Orca is reached by running orca.exe)

  With -State gaming | desktop | popup it checks the budget for that state and prints PASS
  or FAIL per target. A JSON summary goes to -Out (default assets/measure/).

  -Watch is for the long unattended runs (8 hours with sleep and wake, firewall hour,
  false-wake listening): it appends one CSV line every -Interval seconds (default 60) to
  -Log, until -Hours have passed. Each line holds the time, the core's pid (a change means
  it was restarted), whether the guard, body and voice service are alive, total working
  set, whether the microphone is open, the last core.log line's time, and counts of
  crashes, restarts, wake events, heard lines and pop-ups seen in core.log so far.
  Read it with -Report.

.EXAMPLE
  pwsh tools/measure.ps1 -State desktop -Seconds 120
  pwsh tools/measure.ps1 -State gaming -Seconds 300
  pwsh tools/measure.ps1 -State popup -Seconds 30
  pwsh tools/measure.ps1 -Watch -Hours 8 -Log assets/measure/long-run.csv
  pwsh tools/measure.ps1 -Report -Log assets/measure/long-run.csv
#>
[CmdletBinding(DefaultParameterSetName = 'Measure')]
param(
  [Parameter(ParameterSetName = 'Measure')]
  [ValidateSet('gaming', 'desktop', 'popup', 'any')]
  [string]$State = 'any',

  [Parameter(ParameterSetName = 'Measure')]
  [int]$Seconds = 60,

  [double]$Interval = 0,

  [Parameter(ParameterSetName = 'Measure')]
  [string]$Out = '',

  [Parameter(ParameterSetName = 'Watch', Mandatory = $true)]
  [switch]$Watch,

  [Parameter(ParameterSetName = 'Watch')]
  [double]$Hours = 8,

  [Parameter(ParameterSetName = 'Watch')]
  [Parameter(ParameterSetName = 'Report')]
  [string]$Log = '',

  [Parameter(ParameterSetName = 'Report', Mandatory = $true)]
  [switch]$Report
)

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$Home_ = Join-Path $env:LOCALAPPDATA 'MachineSpirit'
$CoreLog = Join-Path $Home_ 'logs\core.log'
$MeasureDir = Join-Path $Root 'assets\measure'
if (-not $Log) { $Log = Join-Path $MeasureDir 'long-run.csv' }

# Budget (plan section 1). Memory in MB, CPU in % of one core, GPU in %.
$Budget = @{
  gaming  = @{ cpu = 0.1; memMB = 40; gpu = 0.0; gpuMemMB = 0; mic = $false; orca = 0; body = $false; voice = $false }
  desktop = @{ cpu = 2.0; memMB = 350; gpu = 0.0; mic = $null; body = $false }
  popup   = @{ gpu = 5.0; bodyMB = 300 }
}

# ---------------------------------------------------------------------------------------
# Processes

function Get-CompanionTree {
  $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, CommandLine
  $cores = @($all | Where-Object { $_.Name -eq 'machine-spirit.exe' -and $_.CommandLine -notmatch '--guard\b' })
  $guards = @($all | Where-Object { $_.Name -eq 'machine-spirit.exe' -and $_.CommandLine -match '--guard\b' })
  $byParent = @{}
  foreach ($p in $all) {
    $k = [int]$p.ParentProcessId
    if (-not $byParent.ContainsKey($k)) { $byParent[$k] = @() }
    $byParent[$k] += $p
  }
  $rows = @()
  foreach ($c in $cores) {
    $rows += [pscustomobject]@{ Pid = [int]$c.ProcessId; Name = $c.Name; Group = 'core' }
    $stack = [System.Collections.Generic.Stack[object]]::new()
    $stack.Push(@{ pid = [int]$c.ProcessId; group = $null })
    while ($stack.Count) {
      $cur = $stack.Pop()
      foreach ($ch in @($byParent[$cur.pid])) {
        if (-not $ch -or [int]$ch.ProcessId -eq $cur.pid) { continue }
        $g = $cur.group
        if (-not $g) {
          $g = switch -Regex ($ch.Name) {
            '^msedgewebview2\.exe$' { 'body' }
            '^(uv|python|pythonw)\.exe$' { 'voice' }
            '^llama-server\.exe$' { 'local' }
            '^orca\.exe$' { 'orca' }
            '^machine-spirit\.exe$' { 'guard' }
            default { 'other' }
          }
        }
        $rows += [pscustomobject]@{ Pid = [int]$ch.ProcessId; Name = $ch.Name; Group = $g }
        $stack.Push(@{ pid = [int]$ch.ProcessId; group = $g })
      }
    }
  }
  foreach ($g in $guards) {
    if (-not ($rows | Where-Object Pid -eq ([int]$g.ProcessId))) {
      $rows += [pscustomobject]@{ Pid = [int]$g.ProcessId; Name = $g.Name; Group = 'guard' }
    }
  }
  return , $rows
}

# ---------------------------------------------------------------------------------------
# Microphone (Core Audio capture sessions), the same code as voice/scripts/mic-sessions.ps1

if (-not ('MsMic.Sessions' -as [type])) {
  Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
namespace MsMic {
  [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumeratorCo {}
  [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IMMDeviceEnumerator { [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection devices); }
  [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IMMDeviceCollection { [PreserveSig] int GetCount(out uint count); [PreserveSig] int Item(uint index, out IMMDevice device); }
  [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IMMDevice {
    [PreserveSig] int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object iface);
    [PreserveSig] int OpenPropertyStore(int access, out IntPtr store);
    [PreserveSig] int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
    [PreserveSig] int GetState(out int state);
  }
  [ComImport, Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IAudioSessionManager2 {
    [PreserveSig] int GetAudioSessionControl(IntPtr guid, int flags, out IntPtr control);
    [PreserveSig] int GetSimpleAudioVolume(IntPtr guid, int flags, out IntPtr volume);
    [PreserveSig] int GetSessionEnumerator(out IAudioSessionEnumerator sessions);
  }
  [ComImport, Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IAudioSessionEnumerator { [PreserveSig] int GetCount(out int count); [PreserveSig] int GetSession(int index, out IAudioSessionControl2 session); }
  [ComImport, Guid("bfb7ff88-7239-4fc9-8fa2-07c950be9c6d"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IAudioSessionControl2 {
    [PreserveSig] int GetState(out int state);
    [PreserveSig] int GetDisplayName(out IntPtr name);
    [PreserveSig] int SetDisplayName(IntPtr name, IntPtr ctx);
    [PreserveSig] int GetIconPath(out IntPtr path);
    [PreserveSig] int SetIconPath(IntPtr path, IntPtr ctx);
    [PreserveSig] int GetGroupingParam(out Guid param);
    [PreserveSig] int SetGroupingParam(IntPtr param, IntPtr ctx);
    [PreserveSig] int RegisterAudioSessionNotification(IntPtr client);
    [PreserveSig] int UnregisterAudioSessionNotification(IntPtr client);
    [PreserveSig] int GetSessionIdentifier(out IntPtr id);
    [PreserveSig] int GetSessionInstanceIdentifier(out IntPtr id);
    [PreserveSig] int GetProcessId(out uint pid);
  }
  public static class Sessions {
    public static List<uint> ActiveCapturePids() {
      var result = new List<uint>();
      var enumerator = (IMMDeviceEnumerator)new MMDeviceEnumeratorCo();
      IMMDeviceCollection devices;
      if (enumerator.EnumAudioEndpoints(1, 1, out devices) != 0) return result;
      uint count; devices.GetCount(out count);
      Guid iid = typeof(IAudioSessionManager2).GUID;
      for (uint i = 0; i < count; i++) {
        IMMDevice device; devices.Item(i, out device);
        object o;
        if (device.Activate(ref iid, 23, IntPtr.Zero, out o) != 0) continue;
        IAudioSessionEnumerator sessions;
        if (((IAudioSessionManager2)o).GetSessionEnumerator(out sessions) != 0) continue;
        int n; sessions.GetCount(out n);
        for (int k = 0; k < n; k++) {
          IAudioSessionControl2 s; sessions.GetSession(k, out s);
          int state; s.GetState(out state);
          uint pid; s.GetProcessId(out pid);
          if (state == 1) result.Add(pid);
        }
      }
      return result;
    }
  }
}
'@
}

function Test-MicOpen($pids) {
  try {
    $active = [MsMic.Sessions]::ActiveCapturePids()
    return [bool](@($active | Where-Object { $pids -contains [int]$_ }).Count)
  } catch { return $null }
}

# ---------------------------------------------------------------------------------------
# GPU counters, per pid

function Get-GpuByPid {
  $eng = @{}; $mem = @{}
  try {
    $samples = (Get-Counter -Counter '\GPU Engine(*)\Utilization Percentage', '\GPU Process Memory(*)\Dedicated Usage' -ErrorAction SilentlyContinue).CounterSamples
  } catch { $samples = @() }
  foreach ($s in $samples) {
    if ($s.InstanceName -notmatch 'pid_(\d+)') { continue }
    $p = [int]$Matches[1]
    if ($s.Path -match 'gpu engine') { $eng[$p] = [double]$eng[$p] + $s.CookedValue }
    else { $mem[$p] = [double]$mem[$p] + $s.CookedValue }
  }
  return @{ engine = $eng; memory = $mem }
}

# Network endpoints of companion processes (orca.exe excluded: it is Orca's own program)
# that reach past the PC: TCP connections to a non-loopback peer, sockets listening on a
# non-loopback address, and UDP endpoints on a non-loopback address. "Nothing online" means
# this stays 0.
function Get-NetCount($pids) {
  if (-not $pids) { return 0 }
  $loopback = '^(127\.|::1$)'
  $tcp = @(Get-NetTCPConnection -ErrorAction SilentlyContinue | Where-Object {
      $pids -contains [int]$_.OwningProcess -and $(
        if ($_.State -eq 'Listen') { $_.LocalAddress -notmatch $loopback }
        else { $_.RemoteAddress -notmatch $loopback -and $_.RemoteAddress -notmatch '^(0\.0\.0\.0|::)$' }) })
  $udp = @(Get-NetUDPEndpoint -ErrorAction SilentlyContinue | Where-Object {
      $pids -contains [int]$_.OwningProcess -and $_.LocalAddress -notmatch $loopback })
  return $tcp.Count + $udp.Count
}

function Get-LogLines([datetime]$Since) {
  if (-not (Test-Path -LiteralPath $CoreLog)) { return @() }
  $sinceMs = [DateTimeOffset]::new($Since.ToUniversalTime()).ToUnixTimeMilliseconds()
  $files = @(Get-ChildItem -LiteralPath (Split-Path $CoreLog) -Filter 'core*.log' | Sort-Object LastWriteTime)
  $files += @(Get-ChildItem -LiteralPath (Split-Path $CoreLog) -Filter 'guard*.log' -ErrorAction SilentlyContinue)
  $lines = foreach ($f in $files) { Get-Content -LiteralPath $f.FullName -ErrorAction SilentlyContinue }
  return @($lines | Where-Object { $_ -match '^(\d{13}) ' -and [int64]$Matches[1] -ge $sinceMs })
}

# ---------------------------------------------------------------------------------------
# Report on a -Watch log

if ($Report) {
  if (-not (Test-Path -LiteralPath $Log)) { throw "no log at $Log" }
  $rows = @(Import-Csv -LiteralPath $Log)
  if (-not $rows.Count) { throw "$Log is empty" }
  $first = [datetime]$rows[0].time; $last = [datetime]$rows[-1].time
  $pids = @($rows | Where-Object core_pid -ne '' | Select-Object -ExpandProperty core_pid -Unique)
  $down = @($rows | Where-Object core_pid -eq '')
  $gaps = @()
  for ($i = 1; $i -lt $rows.Count; $i++) {
    $d = ([datetime]$rows[$i].time - [datetime]$rows[$i - 1].time).TotalMinutes
    if ($d -gt 5) { $gaps += '{0} -> {1} ({2:N0} min: PC asleep or the watcher stopped)' -f $rows[$i - 1].time, $rows[$i].time, $d }
  }
  $ws = $rows | Where-Object total_ws_mb -ne '' | ForEach-Object { [double]$_.total_ws_mb }
  "Log:            $Log"
  "Span:           $first -> $last ({0:N1} h, {1} samples)" -f ($last - $first).TotalHours, $rows.Count
  "Core pids:      $($pids -join ', ')  (more than one = the core was restarted)"
  "Samples with no core: $($down.Count)"
  "Gaps (sleep):   $(if ($gaps) { "`n  " + ($gaps -join "`n  ") } else { 'none' })"
  "Memory total:   avg {0:N0} MB, max {1:N0} MB" -f ($ws | Measure-Object -Average).Average, ($ws | Measure-Object -Maximum).Maximum
  $l = $rows[-1]
  "From core.log over the run: core crashes the guard restarted $($l.log_restarts), voice restarts $($l.log_voice_restarts), wake events $($l.log_wakes), heard lines $($l.log_heard), pop-ups $($l.log_shows), orca calls $($l.log_orca)"
  "Mic open in $(@($rows | Where-Object mic -eq 'True').Count) of $($rows.Count) samples"
  $net = @($rows | Where-Object { $_.net -and [int]$_.net -gt 0 })
  "Samples with a non-loopback network endpoint: $($net.Count) of $($rows.Count)$(if ($net) { ' (first at ' + $net[0].time + ')' })"
  exit 0
}

# ---------------------------------------------------------------------------------------
# Long-run watch

if ($Watch) {
  if ($Interval -le 0) { $Interval = 60 }
  New-Item -ItemType Directory -Force (Split-Path $Log) | Out-Null
  $start = Get-Date
  $header = 'time,core_pid,guard,body,voice,total_ws_mb,mic,net,last_log_age_s,log_restarts,log_voice_restarts,log_wakes,log_heard,log_shows,log_orca'
  if (-not (Test-Path -LiteralPath $Log)) { Set-Content -LiteralPath $Log -Value $header -Encoding utf8 }
  while (((Get-Date) - $start).TotalHours -lt $Hours) {
    $tree = Get-CompanionTree
    $core = $tree | Where-Object Group -eq 'core' | Select-Object -First 1
    $pids = @($tree | ForEach-Object Pid)
    $ws = 0
    foreach ($p in $pids) { $pr = Get-Process -Id $p -ErrorAction SilentlyContinue; if ($pr) { $ws += $pr.WorkingSet64 } }
    $lines = Get-LogLines $start
    $lastAge = ''
    $tail = Get-Content -LiteralPath $CoreLog -Tail 1 -ErrorAction SilentlyContinue
    if ($tail -match '^(\d{13}) ') {
      $lastAge = [int](([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() - [int64]$Matches[1]) / 1000)
    }
    $count = { param($re) @($lines | Where-Object { $_ -match $re }).Count }
    $row = @(
      (Get-Date).ToString('s'),
      $(if ($core) { $core.Pid } else { '' }),
      [bool]($tree | Where-Object Group -eq 'guard'),
      [bool]($tree | Where-Object Group -eq 'body'),
      [bool]($tree | Where-Object Group -eq 'voice'),
      [math]::Round($ws / 1MB, 1),
      (Test-MicOpen $pids),
      (Get-NetCount @($tree | Where-Object Group -ne 'orca' | ForEach-Object Pid)),
      $lastAge,
      (& $count 'guard [0-9]+: core [0-9]+ ended with code'),
      (& $count 'voice service died; restarting|voice service died [0-9]+ times'),
      (& $count 'wake word heard'),
      (& $count '"type":"heard".*"final":true'),
      (& $count '"type":"show"'),
      (& $count 'orca call:')
    ) -join ','
    Add-Content -LiteralPath $Log -Value $row -Encoding utf8
    Start-Sleep -Seconds $Interval
  }
  exit 0
}

# ---------------------------------------------------------------------------------------
# Measure one state

if ($Interval -le 0) { $Interval = 2 }
$tree = Get-CompanionTree
if (-not ($tree | Where-Object Group -eq 'core')) { throw 'the companion (machine-spirit.exe) is not running' }
$started = Get-Date
$cpuStart = @{}
$stats = @{}   # pid -> @{ name; group; ws[]; priv[]; gpu[]; gpumem[] }
$micSeen = $false; $micUnknown = $false; $netMax = 0
$groupsSeen = @{}
$end = $started.AddSeconds($Seconds)
$n = 0
while ((Get-Date) -lt $end -or $n -eq 0) {
  $tree = Get-CompanionTree
  $gpu = Get-GpuByPid
  foreach ($r in $tree) {
    $p = Get-Process -Id $r.Pid -ErrorAction SilentlyContinue
    if (-not $p) { continue }
    $groupsSeen[$r.Group] = $true
    if (-not $stats.ContainsKey($r.Pid)) {
      $stats[$r.Pid] = @{ name = $r.Name; group = $r.Group; ws = @(); priv = @(); gpu = @(); gpumem = @(); cpu0 = $p.TotalProcessorTime.TotalSeconds; t0 = Get-Date; cpu1 = $p.TotalProcessorTime.TotalSeconds; t1 = Get-Date }
    }
    $s = $stats[$r.Pid]
    $s.ws += $p.WorkingSet64 / 1MB
    $s.priv += $p.PrivateMemorySize64 / 1MB
    $s.gpu += [double]$gpu.engine[$r.Pid]
    $s.gpumem += [double]$gpu.memory[$r.Pid] / 1MB
    $s.cpu1 = $p.TotalProcessorTime.TotalSeconds; $s.t1 = Get-Date
  }
  $mic = Test-MicOpen @($tree | ForEach-Object Pid)
  $netMax = [math]::Max($netMax, (Get-NetCount @($tree | Where-Object Group -ne 'orca' | ForEach-Object Pid)))
  if ($null -eq $mic) { $micUnknown = $true } elseif ($mic) { $micSeen = $true }
  $n++
  Start-Sleep -Milliseconds ([int]($Interval * 1000))
}
$wall = ((Get-Date) - $started).TotalSeconds
$orcaCalls = @(Get-LogLines $started | Where-Object { $_ -match 'orca call:' }).Count

$perProc = foreach ($kv in $stats.GetEnumerator()) {
  $s = $kv.Value
  [pscustomobject]@{
    Pid       = $kv.Key
    Group     = $s.group
    Name      = $s.name
    CpuPct    = [math]::Round(100 * ($s.cpu1 - $s.cpu0) / [math]::Max(1, $wall), 3)
    WsAvgMB   = [math]::Round(($s.ws | Measure-Object -Average).Average, 1)
    WsMaxMB   = [math]::Round(($s.ws | Measure-Object -Maximum).Maximum, 1)
    PrivAvgMB = [math]::Round(($s.priv | Measure-Object -Average).Average, 1)
    GpuAvg    = [math]::Round(($s.gpu | Measure-Object -Average).Average, 2)
    GpuMax    = [math]::Round(($s.gpu | Measure-Object -Maximum).Maximum, 2)
    GpuMemMB  = [math]::Round(($s.gpumem | Measure-Object -Maximum).Maximum, 1)
  }
}
$perProc = @($perProc | Sort-Object Group, Pid)
$sum = { param($rows, $prop) [math]::Round((($rows | Measure-Object -Property $prop -Sum).Sum), 3) }
$companion = @($perProc | Where-Object Group -ne 'guard')
$byGroup = foreach ($g in @($perProc | Select-Object -ExpandProperty Group -Unique)) {
  $rows = @($perProc | Where-Object Group -eq $g)
  [pscustomobject]@{ Group = $g; Processes = $rows.Count; CpuPct = (& $sum $rows CpuPct); WsAvgMB = (& $sum $rows WsAvgMB); PrivAvgMB = (& $sum $rows PrivAvgMB); GpuAvg = (& $sum $rows GpuAvg); GpuMax = (& $sum $rows GpuMax); GpuMemMB = (& $sum $rows GpuMemMB) }
}
$total = [pscustomobject]@{
  CpuPct = (& $sum $perProc CpuPct); WsAvgMB = (& $sum $perProc WsAvgMB); PrivAvgMB = (& $sum $perProc PrivAvgMB)
  GpuAvg = (& $sum $perProc GpuAvg); GpuMax = (& $sum $perProc GpuMax); GpuMemMB = (& $sum $perProc GpuMemMB)
}

"Machine Spirit measure: state '$State', {0:N0} s, {1} samples, {2:s}" -f $wall, $n, $started
$perProc | Format-Table -AutoSize | Out-String -Width 200
"By group:"
$byGroup | Format-Table -AutoSize | Out-String -Width 200
"Total (core + guard + children): CPU {0}% of one core, working set {1} MB, private {2} MB, GPU avg {3}% max {4}%, GPU memory {5} MB" -f $total.CpuPct, $total.WsAvgMB, $total.PrivAvgMB, $total.GpuAvg, $total.GpuMax, $total.GpuMemMB
"Microphone open by a companion process: $(if ($micUnknown) { 'unknown (Core Audio query failed)' } else { $micSeen })"
"Orca calls in core.log during the run: $orcaCalls"
"Non-loopback network endpoints held by companion processes (peak): $netMax"
"Processes seen: $((@($groupsSeen.Keys) | Sort-Object) -join ', ')"

$checks = @()
function Add-Check($name, $ok, $value) { $script:checks += [pscustomobject]@{ Check = $name; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Value = $value } }
$coreRow = $byGroup | Where-Object Group -eq 'core'
$bodyRow = $byGroup | Where-Object Group -eq 'body'
switch ($State) {
  'gaming' {
    $b = $Budget.gaming
    Add-Check 'only the core (and its guard) alive' (-not ($groupsSeen.Keys | Where-Object { $_ -notin 'core', 'guard', 'orca' })) ((@($groupsSeen.Keys) | Sort-Object) -join ',')
    Add-Check "core CPU under $($b.cpu)% of one core" ($coreRow.CpuPct -lt $b.cpu) "$($coreRow.CpuPct)%"
    Add-Check "core RAM under $($b.memMB) MB (working set)" ($coreRow.WsAvgMB -lt $b.memMB) "$($coreRow.WsAvgMB) MB"
    Add-Check 'no local model (llama-server)' (-not $groupsSeen['local']) "$([bool]$groupsSeen['local'])"
    Add-Check '0% GPU engine use' ($total.GpuMax -le 0) "$($total.GpuMax)%"
    Add-Check 'no dedicated GPU memory' ($total.GpuMemMB -le 0) "$($total.GpuMemMB) MB"
    Add-Check 'microphone closed' (-not $micSeen -and -not $micUnknown) "$micSeen"
    Add-Check 'no orca calls' ($orcaCalls -eq 0) "$orcaCalls"
  }
  'desktop' {
    $b = $Budget.desktop
    Add-Check 'no body window' (-not $groupsSeen['body']) "$([bool]$groupsSeen['body'])"
    Add-Check '0% GPU' ($total.GpuMax -le 0) "$($total.GpuMax)%"
    Add-Check "under $($b.cpu)% of one core averaged (all processes)" ($total.CpuPct -lt $b.cpu) "$($total.CpuPct)%"
    Add-Check "under $($b.memMB) MB RAM in total (working set)" ($total.WsAvgMB -lt $b.memMB) "$($total.WsAvgMB) MB"
  }
  'popup' {
    $b = $Budget.popup
    Add-Check 'body window alive' ([bool]$groupsSeen['body']) "$([bool]$groupsSeen['body'])"
    Add-Check "under $($b.gpu)% GPU (average)" ($total.GpuAvg -lt $b.gpu) "avg $($total.GpuAvg)%, max $($total.GpuMax)%"
    Add-Check "body under $($b.bodyMB) MB (working set)" ($bodyRow.WsAvgMB -lt $b.bodyMB) "$($bodyRow.WsAvgMB) MB ws, $($bodyRow.PrivAvgMB) MB private"
  }
}
if ($checks) { "Budget for '$State':"; $checks | Format-Table -AutoSize | Out-String -Width 200 }

if (-not $Out) { $Out = Join-Path $MeasureDir ('{0}-{1:yyyyMMdd-HHmmss}.json' -f $State, $started) }
New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
[pscustomobject]@{
  state = $State; started = $started.ToString('s'); seconds = [math]::Round($wall, 1); samples = $n
  processes = $perProc; groups = $byGroup; total = $total
  mic_open = $(if ($micUnknown) { $null } else { $micSeen }); orca_calls = $orcaCalls; net_endpoints_peak = $netMax; checks = $checks
} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $Out -Encoding utf8
"Saved $Out"
