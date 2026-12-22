# Which brains run, and which release each one is, told by the SHA-256 of the file it runs from now.
# Windows PowerShell 5.1. One line each time a brain starts, moves or ends:
#   time|pid|parent|started|release|file it runs from now|command
# -Once prints the brains running now and leaves.
param([string]$Out, [string]$OldSha, [string]$NewSha, [string]$OldName, [string]$NewName, [string]$Stop, [switch]$Once)
$ErrorActionPreference = 'SilentlyContinue'
Add-Type -Namespace W -Name K -MemberDefinition '[DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] public static extern bool QueryFullProcessImageNameW(IntPtr h, uint f, System.Text.StringBuilder b, ref uint n);'
function Look {
    foreach ($p in Get-Process brain) {
        # Cleared first: a brain that has just ended must not be given the one before it's file.
        $path = $null
        $b = New-Object Text.StringBuilder 2048; $n = [uint32]2048
        $path = if ([W.K]::QueryFullProcessImageNameW($p.Handle, 0, $b, [ref]$n)) { $b.ToString() } else { 'unknown' }
        [pscustomobject]@{ Id = $p.Id; Path = $path; Started = $p.StartTime }
    }
}
function Say($p) {
    $sha = (Get-FileHash -LiteralPath $p.Path).Hash
    $release = if ($sha -eq $OldSha) { $OldName } elseif ($sha -eq $NewSha) { $NewName } else { "unknown $sha" }
    $c = Get-CimInstance Win32_Process -Filter "ProcessId=$($p.Id)"
    '{0:HH:mm:ss.fff}|{1}|{2}|{3:HH:mm:ss.fff}|{4}|{5}|{6}' -f (Get-Date), $p.Id, $c.ParentProcessId, $p.Started, $release, $p.Path, $c.CommandLine
}
if ($Once) { Look | ForEach-Object { Say $_ }; exit }
$seen = @{}
Set-Content -Path $Out -Value 'watching'
while (-not (Test-Path $Stop)) {
    $now = @{}
    foreach ($p in Look) {
        $now[$p.Id] = $p.Path
        if ($seen[$p.Id] -ne $p.Path) { Add-Content -Path $Out -Value (Say $p) }
    }
    foreach ($id in @($seen.Keys)) {
        if (-not $now.ContainsKey($id)) { Add-Content -Path $Out -Value ('{0:HH:mm:ss.fff}|{1}|ended' -f (Get-Date), $id) }
    }
    $seen = $now
    Start-Sleep -Milliseconds 100
}
