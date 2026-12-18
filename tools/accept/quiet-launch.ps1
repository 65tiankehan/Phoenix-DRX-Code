# Launches the owned acceptance editor SW_HIDE on the caller's current desktop, with
# PHX_QUIET_ACCEPT=1 and only the explicit child environment overrides below.
# Tauri/WebView2 fails DLL initialization on an inactive desktop (0xC0000142), so the active
# hidden-current-desktop mode is the supported path. This script is a launcher or a read-only
# foreground probe; it NEVER sends input, switches desktops, activates or focuses windows.
# No SwitchDesktop / SetForegroundWindow / SendInput / SendKeys / SetCursorPos calls exist here.
param(
  [string]$Executable = '',
  [string]$DesktopName = '',
  [string]$WorkingDirectory = '',
  [string]$ChildTemp = '',
  [string]$ChildAppData = '',
  [string]$ChildLocalAppData = '',
  [string]$ChildWebView2UserData = '',
  [int]$WaitMs = 0,
  [switch]$HiddenOnCurrentDesktop,
  [switch]$InspectForeground
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[Console]::OutputEncoding = $utf8NoBom

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class PhoenixQuietNative {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  public struct STARTUPINFO {
    public int cb;
    public string lpReserved;
    public string lpDesktop;
    public string lpTitle;
    public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
    public short wShowWindow, cbReserved2;
    public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
  }
  [StructLayout(LayoutKind.Sequential)]
  public struct PROCESS_INFORMATION {
    public IntPtr hProcess, hThread;
    public int dwProcessId, dwThreadId;
  }
  [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  public static extern IntPtr CreateDesktopW(string lpszDesktop, IntPtr lpszDevice, IntPtr pDevmode, int dwFlags, uint dwDesiredAccess, IntPtr lpsa);
  [DllImport("user32.dll", SetLastError = true)]
  public static extern bool CloseDesktop(IntPtr hDesktop);
  [DllImport("user32.dll")]
  public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")]
  public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder text, int maxCount);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  public static extern bool CreateProcessW(string app, StringBuilder cmd, IntPtr procAttr, IntPtr threadAttr, bool inherit, uint flags, IntPtr env, string cwd, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern bool CloseHandle(IntPtr handle);
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern bool GetExitCodeProcess(IntPtr handle, out uint exitCode);
}
'@

function Get-ForegroundInfo {
  $hwnd = [PhoenixQuietNative]::GetForegroundWindow()
  $fgPid = [uint32]0
  if ($hwnd -ne [IntPtr]::Zero) {
    [void][PhoenixQuietNative]::GetWindowThreadProcessId($hwnd, [ref]$fgPid)
  }
  $title = ''
  if ($hwnd -ne [IntPtr]::Zero) {
    $sb = New-Object System.Text.StringBuilder 256
    $n = [PhoenixQuietNative]::GetWindowTextW($hwnd, $sb, $sb.Capacity)
    if ($n -gt 0) { $title = $sb.ToString() }
  }
  return [ordered]@{ hwnd = $hwnd.ToInt64(); pid = [int]$fgPid; title = $title }
}

if ($InspectForeground) {
  [ordered]@{ ok = $true; foreground = (Get-ForegroundInfo) } | ConvertTo-Json -Compress -Depth 5
  exit 0
}

$desktop = [IntPtr]::Zero
$pi = New-Object PhoenixQuietNative+PROCESS_INFORMATION
try {
  if (-not $Executable) { throw 'Executable is required' }
  if ($DesktopName -notmatch '^[A-Za-z0-9_-]{1,64}$') { throw 'DesktopName must match ^[A-Za-z0-9_-]{1,64}$' }
  if (-not (Test-Path -LiteralPath $Executable -PathType Leaf)) { throw "Executable not found: $Executable" }
  if (-not $WorkingDirectory -or -not (Test-Path -LiteralPath $WorkingDirectory -PathType Container)) { throw "WorkingDirectory not found: $WorkingDirectory" }
  $exe = (Resolve-Path -LiteralPath $Executable).Path
  $cwd = (Resolve-Path -LiteralPath $WorkingDirectory).Path
  $fgBefore = Get-ForegroundInfo
  # Override only this helper process' environment AFTER PowerShell has started; CreateProcessW
  # (lpEnvironment = NULL) gives the child this copy, without a real console or user env changes.
  if ($ChildTemp) { $env:TEMP = $ChildTemp; $env:TMP = $ChildTemp }
  if ($ChildAppData) { $env:APPDATA = $ChildAppData }
  if ($ChildLocalAppData) { $env:LOCALAPPDATA = $ChildLocalAppData }
  if ($ChildWebView2UserData) { $env:WEBVIEW2_USER_DATA_FOLDER = $ChildWebView2UserData }
  Remove-Item Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS -ErrorAction SilentlyContinue
  $env:PHX_QUIET_ACCEPT = '1'

  # DESKTOP_ALL_ACCESS (0x01FF): create/read objects on a fresh desktop in our own window station.
  if (-not $HiddenOnCurrentDesktop) {
    $desktop = [PhoenixQuietNative]::CreateDesktopW($DesktopName, [IntPtr]::Zero, [IntPtr]::Zero, 0, 0x01FF, [IntPtr]::Zero)
    if ($desktop -eq [IntPtr]::Zero) {
      $code = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
      throw "CreateDesktopW failed (Win32 $code). Failing closed: no fallback to the active desktop."
    }
  }
  $si = New-Object PhoenixQuietNative+STARTUPINFO
  $si.cb = [Runtime.InteropServices.Marshal]::SizeOf($si)
  $si.lpDesktop = if ($HiddenOnCurrentDesktop) { [NullString]::Value } else { "WinSta0\$DesktopName" }
  $cmd = New-Object System.Text.StringBuilder
  [void]$cmd.Append('"' + $exe + '"')
  # STARTF_USESHOWWINDOW with SW_HIDE in supported mode; no ShowWindow/SetForegroundWindow call.
  # The legacy -DesktopName branch remains only for explicit diagnostics and is not used by the runner.
  $si.dwFlags = 1
  # Tauri/WebView2 fails DLL initialization on a non-active desktop; the explicit hidden-current
  # mode starts SW_HIDE on the caller desktop and never activates/focuses/moves the window.
  $si.wShowWindow = if ($HiddenOnCurrentDesktop) { 0 } else { 1 }
  $flags = [uint32](0x00000200 -bor 0x08000000) # CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW (GUI app; no console)
  $created = [PhoenixQuietNative]::CreateProcessW($exe, $cmd, [IntPtr]::Zero, [IntPtr]::Zero, $false, $flags, [IntPtr]::Zero, $cwd, [ref]$si, [ref]$pi)
  if (-not $created) {
    $code = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    throw "CreateProcessW failed (Win32 $code)"
  }
  $appPid = $pi.dwProcessId
  # Observation only. Sampling right after CreateProcessW catches activation during launch;
  # the runner samples again after CDP attach, document ready, connect and scenario completion.
  $fgAfter = Get-ForegroundInfo
  $exitCode = $null
  if ($WaitMs -gt 0) {
    $wait = [PhoenixQuietNative]::WaitForSingleObject($pi.hProcess, [uint32]$WaitMs)
    if ($wait -eq 0) {
      [uint32]$code = 0
      if ([PhoenixQuietNative]::GetExitCodeProcess($pi.hProcess, [ref]$code)) { $exitCode = [long]$code }
    }
  }
  [void][PhoenixQuietNative]::CloseHandle($pi.hProcess)
  [void][PhoenixQuietNative]::CloseHandle($pi.hThread)
  [ordered]@{
    ok = $true; pid = $appPid
    desktop = if ($HiddenOnCurrentDesktop) { "current-desktop-hidden" } else { "WinSta0\$DesktopName" }
    desktopName = if ($HiddenOnCurrentDesktop) { "current-hidden" } else { $DesktopName }
    executable = $exe; foregroundBefore = $fgBefore; foregroundAfter = $fgAfter
    exitedDuringWait = ($null -ne $exitCode); exitCode = $exitCode
  } | ConvertTo-Json -Compress -Depth 5
}
catch {
  [ordered]@{ ok = $false; error = $_.Exception.Message } | ConvertTo-Json -Compress -Depth 5
  exit 1
}
finally {
  if ($desktop -ne [IntPtr]::Zero) { [void][PhoenixQuietNative]::CloseDesktop($desktop) }
}
