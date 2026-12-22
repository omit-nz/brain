# Holds `brain mcp` open on its stdin as an AI app does. A file q-<n> in the folder is a search to
# ask; its reply goes to a-<n>. A file named stop closes stdin and waits for brain to go.
param([string]$Brain, [string]$Folder)
$i = New-Object Diagnostics.ProcessStartInfo $Brain, 'mcp'
$i.UseShellExecute = $false
$i.RedirectStandardInput = $true
$i.RedirectStandardOutput = $true
$i.StandardOutputEncoding = New-Object Text.UTF8Encoding $false
$p = [Diagnostics.Process]::Start($i)
function Send($m) {
    $bytes = [Text.Encoding]::UTF8.GetBytes(($m | ConvertTo-Json -Compress -Depth 9) + "`n")
    $p.StandardInput.BaseStream.Write($bytes, 0, $bytes.Length)
    $p.StandardInput.BaseStream.Flush()
}
function Ask($id, $method, $params) {
    try { Send @{ jsonrpc = '2.0'; id = $id; method = $method; params = $params } } catch { return "gone: $_" }
    while ($null -ne ($line = $p.StandardOutput.ReadLine())) {
        if ($line -match ('"id":' + $id + '[,}]')) { return $line }
    }
    $p.WaitForExit()
    "gone: brain mcp closed its output and exited $($p.ExitCode)"
}
function Put($name, $text) {
    [IO.File]::WriteAllText("$Folder\$name.part", $text)
    Move-Item -Force "$Folder\$name.part" "$Folder\$name"
}
$hello = Ask 0 'initialize' @{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'proof'; version = '1' } }
Send @{ jsonrpc = '2.0'; method = 'notifications/initialized' }
Put 'a-0' ([regex]::Match($hello, '"serverInfo":\{[^}]*\}').Value)
$n = 1
while (-not (Test-Path "$Folder\stop")) {
    if (-not (Test-Path "$Folder\q-$n")) { Start-Sleep -Milliseconds 200; continue }
    Put "a-$n" (Ask $n 'tools/call' @{ name = 'search_my_brain'; arguments = @{ query = ([IO.File]::ReadAllText("$Folder\q-$n")).Trim() } })
    $n++
}
$p.StandardInput.Close()
if ($p.WaitForExit(30000)) { Put 'stopped' "exited $($p.ExitCode) when its stdin closed" } else { Put 'stopped' 'still there 30 seconds after its stdin closed' }
