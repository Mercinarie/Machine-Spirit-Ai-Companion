<#
.SYNOPSIS
  Lists the processes that hold a microphone open right now (Windows Core Audio capture
  sessions), which is what the taskbar microphone indicator shows.

.DESCRIPTION
  For every active capture device, lists its audio sessions with process id, process name
  and state. State "Active" means the process is recording now. Use it to check that the
  microphone is closed after the voice service is killed (plan, Lane D; Lane G's measure).
  Exit code 0 always; pass -Pid to get exit code 1 when that process has an active session.

.EXAMPLE
  pwsh voice/scripts/mic-sessions.ps1
  pwsh voice/scripts/mic-sessions.ps1 -ActiveOnly
#>
[CmdletBinding()]
param(
  [switch]$ActiveOnly,
  [int]$ProcessId = 0
)
$ErrorActionPreference = 'Stop'

if (-not ('MsMic.Sessions' -as [type])) {
  Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace MsMic {
  [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumeratorCo {}

  [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IMMDeviceEnumerator {
    [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection devices);
  }

  [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IMMDeviceCollection {
    [PreserveSig] int GetCount(out uint count);
    [PreserveSig] int Item(uint index, out IMMDevice device);
  }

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
  interface IAudioSessionEnumerator {
    [PreserveSig] int GetCount(out int count);
    [PreserveSig] int GetSession(int index, out IAudioSessionControl2 session);
  }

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

  public class Session {
    public string Device;
    public uint ProcessId;
    public string State;
  }

  public static class Sessions {
    public static List<Session> Capture() {
      var result = new List<Session>();
      var enumerator = (IMMDeviceEnumerator)new MMDeviceEnumeratorCo();
      IMMDeviceCollection devices;
      Marshal.ThrowExceptionForHR(enumerator.EnumAudioEndpoints(1 /* eCapture */, 1 /* ACTIVE */, out devices));
      uint count; devices.GetCount(out count);
      Guid iid = typeof(IAudioSessionManager2).GUID;
      for (uint i = 0; i < count; i++) {
        IMMDevice device; devices.Item(i, out device);
        string id; device.GetId(out id);
        object o;
        if (device.Activate(ref iid, 23 /* CLSCTX_ALL */, IntPtr.Zero, out o) != 0) continue;
        var manager = (IAudioSessionManager2)o;
        IAudioSessionEnumerator sessions;
        if (manager.GetSessionEnumerator(out sessions) != 0) continue;
        int n; sessions.GetCount(out n);
        for (int k = 0; k < n; k++) {
          IAudioSessionControl2 s; sessions.GetSession(k, out s);
          int state; s.GetState(out state);
          uint pid; s.GetProcessId(out pid);
          result.Add(new Session { Device = id, ProcessId = pid,
            State = state == 1 ? "Active" : state == 0 ? "Inactive" : "Expired" });
        }
      }
      return result;
    }
  }
}
'@
}

$rows = [MsMic.Sessions]::Capture() | ForEach-Object {
  $name = if ($_.ProcessId -eq 0) { '(system)' } else { (Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue).ProcessName }
  [pscustomobject]@{ Pid = $_.ProcessId; Process = $name; State = $_.State; Device = $_.Device }
}
if ($ActiveOnly) { $rows = @($rows | Where-Object State -eq 'Active') }
if ($rows) { $rows | Format-Table -AutoSize | Out-String -Width 200 } else { 'no capture sessions' + $(if ($ActiveOnly) { ' active' } else { '' }) }
if ($ProcessId -and ($rows | Where-Object { $_.Pid -eq $ProcessId -and $_.State -eq 'Active' })) { exit 1 }
exit 0
