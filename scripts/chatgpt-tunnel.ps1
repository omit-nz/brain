# Sets up ChatGPT's tunnel to brain on Windows and runs it. docs/other-tools.md says what to make
# on platform.openai.com first. Runs in Windows PowerShell 5.1 and PowerShell 7.
#
# Usage: chatgpt-tunnel.ps1 <tunnel id> [<path to tunnel-client.exe>]
#
# The API key is asked for without showing it, and goes only into a file that only this Windows
# user can read, so it is in no command line, history or log. Run it again to start the tunnel;
# the saved key is used.
$ErrorActionPreference = 'Stop'

function Get-TunnelId($Id) {
    if ("$Id" -cnotmatch '^tunnel_([a-z0-9]{4}_)?[a-z0-9]{32}\z') {
        throw "not a tunnel id: '$Id'. Copy yours from platform.openai.com, under organization settings."
    }
    "$Id"
}

function Find-Program($Names, $Missing) {
    $found = Get-Command $Names -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $found) { throw $Missing }
    $found.Source
}

# tunnel-client splits the command the way a Unix shell does, where a bare backslash is dropped.
function Get-McpCommand($Brain) {
    ([regex]::Replace($Brain, '[\\\s'']', '\$0')) + ' mcp --door other'
}

# A new list of one rule, so nothing anyone else was granted stays.
function Lock-File($File) {
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User
    $acl = New-Object Security.AccessControl.FileSecurity
    $acl.SetAccessRuleProtection($true, $false)
    $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($me, 'FullControl', 'Allow')))
    Set-Acl -LiteralPath $File -AclObject $acl
}

# A saved key is read before it is used, since a key saved by hand may be a stray paste or in
# UTF-16. The key is then written to a new file, locked while still empty, so it is never in a
# file others can read, and moved over the old one, so a failure leaves the saved key as it was.
# The file must be new: locking replaces only the access list, not an owner an old file may have.
function Save-Key($File) {
    $good = '^sk-[A-Za-z0-9_-]{20,}\z'
    $key = if (Test-Path -LiteralPath $File) { [IO.File]::ReadAllText($File).Trim() }
    if ($key -cmatch $good) {
        Write-Host "Using the key saved in $File. Delete that file to enter another."
    } else {
        Write-Host 'Copy your API key, right click in this window to paste it, then press return. It shows as stars.'
        $secure = Read-Host -AsSecureString 'API key'
        $key = (New-Object Net.NetworkCredential('', $secure)).Password.Trim()
        if ($key -cnotmatch $good) {
            throw 'that was not an API key, so nothing was saved. Copy the key again and right click to paste it.'
        }
    }
    $new = "$File.new"
    if (Test-Path -LiteralPath $new) { Remove-Item -LiteralPath $new -Force }
    [IO.File]::Create($new).Dispose()
    Lock-File $new
    [IO.File]::WriteAllText($new, $key)
    Move-Item -LiteralPath $new -Destination $File -Force
    Write-Host "The key is in $File, which only you can read."
}

function Start-Tunnel($Id, $Client) {
    $Id = Get-TunnelId $Id
    $brain = Find-Program 'brain.exe' 'brain is not on your PATH; open a new PowerShell window, or install brain first.'
    $Client = if ($Client) {
        (Resolve-Path -LiteralPath $Client).ProviderPath
    } else {
        Find-Program 'tunnel-client.exe', 'tunnel-client-runtime.exe' 'tunnel-client was not found; add the path to tunnel-client.exe after the tunnel id.'
    }
    $file = Join-Path $env:USERPROFILE '.openai-tunnel-key'
    Save-Key $file
    Write-Host 'Starting the tunnel. Leave this window open; closing it stops the tunnel.'
    & $Client run --control-plane.tunnel-id $Id --control-plane.api-key "file:$file" `
        --mcp.command (Get-McpCommand $brain) --health.listen-addr 127.0.0.1:0
    if ($LASTEXITCODE -ne 0) { throw "tunnel-client stopped with exit code $LASTEXITCODE" }
}

if ($MyInvocation.InvocationName -ne '.') { Start-Tunnel $args[0] $args[1] }
