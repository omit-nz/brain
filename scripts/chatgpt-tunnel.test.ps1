# Tests for chatgpt-tunnel.ps1 on a Windows runner, with a stand-in for tunnel-client and for the
# person typing, in a throwaway USERPROFILE.
#
# Usage: pwsh scripts/chatgpt-tunnel.test.ps1   (or powershell scripts/chatgpt-tunnel.test.ps1)
$ErrorActionPreference = 'Stop'
$failed = 0
$box = Join-Path ([IO.Path]::GetTempPath()) ("brain tunnel test " + [guid]::NewGuid())
$id = 'tunnel_0123456789abcdef0123456789abcdef'
$key = 'sk-proj-test_0123456789abcdefghij'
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
    Set-Content "$box\brain.exe" ''
    $env:Path = "$box;$env:Path"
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
    function Run($Id) {
        $script:said = ''
        try { Start-Tunnel $Id $client 6>&1 | ForEach-Object { $script:said += "$_`n" }; $null } catch { "$_" }
    }
    $file = "$box\.openai-tunnel-key"

    foreach ($bad in @('tunnel_REPLACE_ME', 'tunnel_...', '')) {
        $err = Run $bad
        Check "a placeholder tunnel id is refused before the key is asked for: '$bad'" (($err -match 'not a tunnel id') -and ($script:asked -eq 0))
    }

    $script:typed = [string][char]22
    $err = Run $id
    Check 'a paste that left no key is refused' ($err -match 'not an API key')
    Check 'a refused key leaves no file' (-not (Test-Path $file))

    $script:typed = "$key "
    $err = Run $id
    Check 'the setup runs' ($null -eq $err)
    Check 'the file holds the key and nothing else' ([IO.File]::ReadAllText($file) -ceq $key)
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $rules = @((Get-Acl $file).GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
    Check 'only this user can read the file' (($rules.Count -eq 1) -and ($rules[0].IdentityReference.Value -eq $me))
    $argv = Get-Content "$bin\argv" -Raw
    Check 'the key is not on the command line' (-not $argv.Contains($key))
    Check 'the key is never printed' (-not $said.Contains($key))
    Check 'the client is given the key file' ($argv.Contains("file:$file"))
    Check 'the client is given the tunnel id' ($argv.Contains($id))
    Check "brain's path keeps its backslashes and spaces" ($argv.Contains(("$box\brain.exe" -replace '\\', '\\' -replace ' ', '\ ') + ' mcp --door other'))

    $script:asked = 0
    $err = Run $id
    Check 'a second run uses the saved key' (($null -eq $err) -and ($script:asked -eq 0))
} finally {
    $env:USERPROFILE = $profileWas
    $env:Path = $pathWas
    Remove-Item -Recurse -Force $box, $bin -ErrorAction SilentlyContinue
}
if ($failed) { exit 1 }
