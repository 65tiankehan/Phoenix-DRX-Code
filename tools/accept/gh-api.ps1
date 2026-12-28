param(
    [string]$Method = 'GET',
    [Parameter(Mandatory = $true)][string]$Uri,
    [string]$BodyFile = '',
    [string]$OutFile = ''
)
$src = @"
using System; using System.Runtime.InteropServices;
public class PhxGhCred {
 [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] public struct CREDENTIAL { public int Flags; public int Type; public string TargetName; public string Comment; public long LastWritten; public int CredentialBlobSize; public IntPtr CredentialBlob; public int Persist; public int AttributeCount; public IntPtr Attributes; public string TargetAlias; public string UserName; }
 [DllImport("advapi32.dll", EntryPoint="CredReadW", CharSet=CharSet.Unicode, SetLastError=true)] public static extern bool CredRead(string target,int type,int flags,out IntPtr cred);
 [DllImport("advapi32.dll")] public static extern void CredFree(IntPtr cred);
 public static string Read(string target){ IntPtr p; if(!CredRead(target,1,0,out p)) return null; try { var c=Marshal.PtrToStructure<CREDENTIAL>(p); byte[] b=new byte[c.CredentialBlobSize]; Marshal.Copy(c.CredentialBlob,b,0,c.CredentialBlobSize); return System.Text.Encoding.Unicode.GetString(b).TrimEnd('\0'); } finally { CredFree(p); } }
}
"@
Add-Type -TypeDefinition $src
$tok = [PhxGhCred]::Read('git:https://github.com')
if (-not $tok) { throw 'GitHub credential unavailable' }
$headers = @{
    Authorization = "Bearer $tok"
    Accept = 'application/vnd.github+json'
    'X-GitHub-Api-Version' = '2022-11-28'
    'User-Agent' = 'Phoenix-DRX-release'
}
$params = @{ Method = $Method; Uri = $Uri; Headers = $headers; TimeoutSec = 45; ErrorAction = 'Stop' }
if ($BodyFile) {
    $params.ContentType = 'application/json; charset=utf-8'
    $params.Body = [System.IO.File]::ReadAllBytes($BodyFile)
}
if ($OutFile) {
    $params.OutFile = $OutFile
    $params.UseBasicParsing = $true
    $r = Invoke-WebRequest @params
    Write-Output "downloaded bytes=$((Get-Item $OutFile).Length)"
} else {
    $r = Invoke-WebRequest @params -UseBasicParsing
    [System.Text.Encoding]::UTF8.GetString($r.RawContentStream.ToArray())
}
