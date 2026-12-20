# Tests for chatgpt-tunnel.ps1 on a Windows runner, with a stand-in for tunnel-client and for the
# person typing, in a throwaway USERPROFILE.
#
# Usage: pwsh scripts/chatgpt-tunnel.test.ps1   (or powershell scripts/chatgpt-tunnel.test.ps1)
$ErrorActionPreference = 'Stop'
$failed = 0
$box = Join-Path ([IO.Path]::GetTempPath()) ("brain tunnel test " + [guid]::NewGuid())
$id = 'tunnel_0123456789abcdef0123456789abcdef'
# Joined here so no file holds a string a secret scan would take for a key.
$key = 'sk-' + ('not-a-real-key-' * 2)
# No space in this one: cmd cannot run a batch file from a quoted path with quoted arguments.
$bin = Join-Path ([IO.Path]::GetTempPath()) ("brain-tunnel-bin-" + [guid]::NewGuid())
$profileWas = $env:USERPROFILE
$pathWas = $env:Path

function Check($Label, $Ok) {
    if ($Ok) { Write-Host "ok   $Label" } else { Write-Host "FAIL $Label"; $script:failed++ }
}

try {
    New-Item -ItemType Directory -Path $box, $bin | Out-Null
    $env:USERPROFILE = $box
    # A folder as a person named O'Brien would have it.
    $home1 = "$box\O'Brien box"
    New-Item -ItemType Directory -Path $home1 | Out-Null
    Set-Content "$home1\brain.exe" ''
    $env:Path = "$home1;$env:Path"
    # Writes each argument it is given on a line of its own.
    $client = "$bin\tunnel-client.cmd"
    Set-Content $client "@echo off`r`n:next`r`nif `"%~1`"==`"`" exit /b 0`r`n>>`"$bin\argv`" echo %~1`r`nshift`r`ngoto next"

    . "$PSScriptRoot\chatgpt-tunnel.ps1"

    $script:typed = $key
    $script:asked = 0
    function Read-Host([switch]$AsSecureString, $Prompt) {
        $script:asked++
        if (-not $AsSecureString) { throw 'the key was asked for in the open' }
        $s = New-Object Security.SecureString
        foreach ($c in $script:typed.ToCharArray()) { $s.AppendChar($c) }
        $s
    }
    function Run($Id, $With = $client) {
        $script:said = ''
        try { Start-Tunnel $Id $With 6>&1 | ForEach-Object { $script:said += "$_`n" }; $null } catch { "$_" }
    }
    $file = "$box\.openai-tunnel-key"

    foreach ($bad in @('tunnel_REPLACE_ME', 'tunnel_...', '')) {
        $err = Run $bad
        Check "a placeholder tunnel id is refused before the key is asked for: '$bad'" (($err -match 'not a tunnel id') -and ($script:asked -eq 0))
    }

    $err = Run $id $null
    Check 'a missing tunnel-client is said before the key is asked for' (($err -match 'tunnel-client was not found') -and ($script:asked -eq 0))

    $script:typed = [string][char]22
    $err = Run $id
    Check 'a paste that left no key is refused' ($err -match 'not an API key')
    Check 'a refused key leaves no file' (-not (Test-Path $file))

    $script:typed = "$key "
    $socket = "$box\.openai-tunnel\health.sock"
    New-Item -ItemType Directory -Path "$box\.openai-tunnel" | Out-Null
    Set-Content -LiteralPath $socket -Value 'left by a closed window'
    & icacls.exe "$box\.openai-tunnel" /grant '*S-1-1-0:(OI)(CI)R' | Out-Null
    $err = Run $id
    Check 'the setup runs' ($null -eq $err)
    Check 'a socket left behind is removed' (-not (Test-Path -LiteralPath $socket))
    Check 'the file holds the key and nothing else' ([IO.File]::ReadAllText($file) -ceq $key)
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    function Mine { $r = @((Get-Acl $file).GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])); ($r.Count -eq 1) -and ($r[0].IdentityReference.Value -eq $me) }
    if (-not (Mine)) { & icacls.exe $file | Out-Host }
    Check 'only this user can read the file' (Mine)
    $argv = Get-Content "$bin\argv" -Raw
    Check 'the key is not on the command line' (-not $argv.Contains($key))
    Check 'the key is never printed' (-not $said.Contains($key))
    Check 'the client is given the key file' ($argv.Contains("file:$file"))
    Check 'the client is given the tunnel id' ($argv.Contains($id))
    Check 'the status page is on the socket' ($argv.Contains('--health.unix-socket') -and $argv.Contains($socket))
    Check 'the status page is on no port' (-not $argv.Contains('listen-addr'))
    $rules = @((Get-Acl "$box\.openai-tunnel").GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
    Check 'only this user can open the socket folder' (($rules.Count -eq 1) -and ($rules[0].IdentityReference.Value -eq $me))
    Check "brain's path keeps its backslashes, spaces and apostrophe" ($argv.Contains('\\O\''Brien\ box\\brain.exe mcp --door other'))

    # Someone else was granted the saved file.
    & icacls.exe $file /grant '*S-1-1-0:R' | Out-Null
    $script:asked = 0
    $err = Run $id
    Check 'a second run uses the saved key' (($null -eq $err) -and ($script:asked -eq 0))
    Check 'a saved key file is locked again' (Mine)

    foreach ($junk in @('', [string][char]22)) {
        Set-Content -LiteralPath $file -Value $junk -Encoding Unicode
        $script:asked = 0
        $err = Run $id
        Check 'a bad saved key is asked for again' (($null -eq $err) -and ($script:asked -eq 1) -and ([IO.File]::ReadAllText($file) -ceq $key))
    }

    Set-Content -LiteralPath $file -Value $key -Encoding Unicode
    $script:asked = 0
    $err = Run $id
    $bytes = [IO.File]::ReadAllBytes($file)
    Check 'a key saved in UTF-16 is kept and rewritten plain' (($script:asked -eq 0) -and ($bytes.Length -eq $key.Length))

    Set-Content "$bin\fails.cmd" '@exit /b 3'
    $err = Run $id "$bin\fails.cmd"
    Check 'a failing tunnel-client is reported' ($err -match 'exit code 3')

    # Last, since the stand-in stays.
    function Lock-File($File) { throw 'cannot lock' }
    $err = Run $id
    Check 'a saved key stays when its new file cannot be locked' (($err -match 'cannot lock') -and ([IO.File]::ReadAllText($file) -ceq $key))
} finally {
    $env:USERPROFILE = $profileWas
    $env:Path = $pathWas
    Remove-Item -Recurse -Force $box, $bin -ErrorAction SilentlyContinue
}
if ($failed) { exit 1 }
