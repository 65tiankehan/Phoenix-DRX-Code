param([Parameter(Mandatory=$true)][int]$ProcessId)
# Real desktop pointer input for isolated Phoenix acceptance. Never dispatches DOM events.
# PHX_POINTER_ACTIONS = JSON array of {op:"move"|"down"|"up"|"sleep", x?:number,y?:number,button?:string,ms?:number,steps?:number}
# x/y are viewport CSS px, converted to physical screen pixels using Win32 client screen origin and window.devicePixelRatio.
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PhxPointer {
 [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
 [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L,T,R,B; }
 [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public MOUSEINPUT mi; }
 [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx,dy; public uint mouseData,dwFlags,time; public IntPtr dwExtraInfo; }
 [DllImport("user32.dll",SetLastError=true)] public static extern bool GetCursorPos(out POINT p);
 [DllImport("user32.dll",SetLastError=true)] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll",SetLastError=true)] public static extern uint SendInput(uint n, INPUT[] inputs, int cb);
 [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int n);
 [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h,out RECT r);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out RECT r);
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h,ref POINT p);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int w,int he,uint flags);
 [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a,uint b,bool attach);
 [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 public static string Move(int x,int y){
   int sw=GetSystemMetrics(0), sh=GetSystemMetrics(1);
   uint nx=(uint)Math.Round(x*65535.0/(sw-1)), ny=(uint)Math.Round(y*65535.0/(sh-1));
   var a=new INPUT[1]; a[0].type=0; a[0].mi.dx=(int)nx; a[0].mi.dy=(int)ny; a[0].mi.dwFlags=0x8001;
   uint sent=SendInput(1,a,Marshal.SizeOf(typeof(INPUT)));
   POINT p; GetCursorPos(out p);
   return "{\"sent\":"+sent+",\"cursor\":["+p.X+","+p.Y+"]}";
 }
 public static string Button(string button,bool down){
   var a=new INPUT[1]; a[0].type=0; a[0].mi.dwFlags=(uint)((down?2:4)|(button=="right"?8:button=="middle"?32:0));
   uint sent=SendInput(1,a,Marshal.SizeOf(typeof(INPUT)));
   POINT p; GetCursorPos(out p);
   return "{\"sent\":"+sent+",\"cursor\":["+p.X+","+p.Y+"]}";
 }
 public static bool Focus(IntPtr h,uint pid){
   uint fg=GetWindowThreadProcessId(GetForegroundWindow(),out uint fgpid);
   if(fgpid==pid) return true;
   uint cur=GetCurrentThreadId(); uint self=GetWindowThreadProcessId(h,out uint selfpid);
   AttachThreadInput(cur,fg,true); AttachThreadInput(cur,self,true);
   ShowWindow(h,5); BringWindowToTop(h); SetForegroundWindow(h);
   AttachThreadInput(cur,self,false); AttachThreadInput(cur,fg,false);
   System.Threading.Thread.Sleep(180);
   return GetWindowThreadProcessId(GetForegroundWindow(),out fgpid)==fgpid && fgpid==pid;
 }
}
'@
[PhxPointer]::SetProcessDPIAware() | Out-Null
$p = Get-Process -Id $ProcessId -ErrorAction Stop
$h = $p.MainWindowHandle
if ($h -eq [IntPtr]::Zero) { throw "process $ProcessId has no main window" }
$fg = [PhxPointer]::Focus($h,[uint32]$ProcessId)
$r = New-Object PhxPointer+RECT
[PhxPointer]::GetClientRect($h,[ref]$r) | Out-Null
$o = New-Object PhxPointer+POINT
[PhxPointer]::ClientToScreen($h,[ref]$o) | Out-Null
$wr = New-Object PhxPointer+RECT
[PhxPointer]::GetWindowRect($h,[ref]$wr) | Out-Null
$acts = $env:PHX_POINTER_ACTIONS | ConvertFrom-Json
if (-not $acts) { $acts = @() }
$dpr = [double]$env:PHX_POINTER_DPR
if ($dpr -le 0) { $dpr = 1.0 }
$prev = -1.0
$curx=0.0; $cury=0.0
foreach ($a in $acts) {
  switch ($a.op) {
    'move' {
      $tx = [double]$a.x; $ty = [double]$a.y
      $steps = 1; if ($a.steps) { $steps=[int]$a.steps }
      $fx=0.0; $fy=0.0; if($prev -ge 0){$fx=$prev}
      for($i=1;$i -le $steps;$i++){
        $t=$i/$steps
        $tt=$t*$t*(3-2*$t)
        $vx=$fx+($tx-$fx)*$tt; $vy=$cury+($ty-$cury)*$tt
        if($steps -eq 1){$vx=$tx;$vy=$ty}
        $sx=$o.X+[int][math]::Round($vx*$dpr); $sy=$o.Y+[int][math]::Round($vy*$dpr)
        [void][PhxPointer]::Move($sx,$sy)
        $cury=$vy
        if($i -eq $steps){$prev=$tx}
        Start-Sleep -Milliseconds ([int]($(if($a.ms){$a.ms}else{20})/[math]::Max(1,$steps)))
      }
      $curx=$tx
    }
    'down' { [void][PhxPointer]::Button($(if($a.button){$a.button}else{'left'}),$true) }
    'up' { [void][PhxPointer]::Button($(if($a.button){$a.button}else{'left'}),$false) }
    'sleep' { Start-Sleep -Milliseconds ([int]$a.ms) }
  }
}
$now = New-Object PhxPointer+POINT
[PhxPointer]::GetCursorPos([ref]$now) | Out-Null
$result = [ordered]@{pid=$ProcessId; hwnd=$h.ToInt64(); foreground=$fg; foregroundNow=([PhxPointer]::GetForegroundWindow().ToInt64()); visible=[PhxPointer]::IsWindowVisible($h); dpr=$dpr; client=[ordered]@{x=$o.X;y=$o.Y;w=($r.R-$r.L);h=($r.B-$r.T)}; window=[ordered]@{x=$wr.L;y=$wr.T;w=($wr.R-$wr.L);h=($wr.B-$wr.T)}; screen=[ordered]@{w=[PhxPointer]::GetSystemMetrics(0);h=[PhxPointer]::GetSystemMetrics(1)}; cursor=[ordered]@{x=$now.X;y=$now.Y}; actions=$acts.Count}
$result | ConvertTo-Json -Depth 6 -Compress
