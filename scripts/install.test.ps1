# Tests for install.ps1 on a Windows runner, against the real v0.11.1 release in a throwaway
# BRAIN_HOME. The archive and SHA256SUMS are downloaded once; the checks then serve them, or a
# damaged copy, from a folder in place of GitHub. It edits the user PATH of the machine it runs
# on and puts it back, so run it on a CI runner.
#
# Usage: pwsh scripts/install.test.ps1   (or powershell scripts/install.test.ps1)
$ErrorActionPreference = 'Stop'
$version = '0.11.1'
$name = "brain-$version-x86_64-pc-windows-msvc.tar.gz"
$base = "https://github.com/omit-nz/brain/releases/download/v$version"
$failed = 0
$tar = "$env:SystemRoot\System32\tar.exe"

function Get-UserPath { (Get-Item 'HKCU:\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames') }
$userPath = Get-UserPath
Set-ItemProperty -Path 'HKCU:\Environment' -Name Path -Type ExpandString -Value ((@($userPath, '%SystemRoot%\brain-test-entry') | Where-Object { $_ }) -join ';')
$box = Join-Path ([IO.Path]::GetTempPath()) ("brain-install-test-" + [guid]::NewGuid())

try {
    New-Item -ItemType Directory -Path $box | Out-Null
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -UseBasicParsing "$base/$name" -OutFile "$box\$name"
    Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile "$box\SHA256SUMS"

    . "$PSScriptRoot\install.ps1"

    # Asked of the real release, before the stand-in below takes its place.
    $size = try { Get-Size "$base/$name" } catch { 0 }

    # A server that takes the request and never answers. Asked in a job, so a size request with no
    # limit of its own fails the check and does not hang the run.
    $stall = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $stall.Start()
    $job = Start-Job { param($script, $url) . $script; Get-Size $url } -ArgumentList "$PSScriptRoot\install.ps1", "http://127.0.0.1:$($stall.LocalEndpoint.Port)/x"
    $gaveUp = [bool](Wait-Job $job -Timeout 45) -and $stall.Pending()
    Remove-Job $job -Force
    $stall.Stop()

    # Serves the folder named in $script:serve instead of GitHub.
    function Served($Url) { Join-Path $script:serve (Split-Path $Url -Leaf) }
    function Fetch($Url, $Out) { Write-Host "[fetch] $(Split-Path $Url -Leaf)"; Copy-Item (Served $Url) $Out }
    function Get-Size($Url) { (Get-Item (Served $Url)).Length }

    function Check($Label, $Ok) {
        if ($Ok) { Write-Host "ok   $Label" } else { Write-Host "FAIL $Label"; $script:failed++ }
    }

    # Runs an install into a fresh home, or into $Dir; returns the error text, or $null when it
    # succeeded.
    function Run($Serve, $Dir = (Join-Path $box ("home-" + [guid]::NewGuid()))) {
        $script:serve = $Serve
        $env:BRAIN_HOME = $Dir
        $script:said = ''
        try { Install-Brain $version 6>&1 | ForEach-Object { $script:said += "$_`n" }; $null } catch { "$_" }
    }

    function Brains($Dir) { @(Get-ChildItem $Dir -Recurse -Filter brain.exe -ErrorAction SilentlyContinue) }

    # A serve folder holding the real SHA256SUMS and an archive that Edit changes.
    function Damaged($Label, [scriptblock]$Edit) {
        $dir = Join-Path $box $Label
        New-Item -ItemType Directory -Path $dir | Out-Null
        Copy-Item "$box\$name", "$box\SHA256SUMS" $dir
        & $Edit $dir
        $dir
    }

    $err = Run $box
    $home1 = $env:BRAIN_HOME
    $dest = Split-Path (Brains $home1)[0].FullName
    Check 'a good release installs' ($null -eq $err)
    Check 'the real release says its size' ($size -eq (Get-Item "$box\$name").Length)
    Check 'a size request that gets no answer gives up' $gaveUp
    $stages = '(?s)Downloading brain .*\([0-9]+ MB\).*\[fetch\] brain-.*Checking the download.*Installing into .*is installed'
    Check 'each stage is said before it starts, the download with its size' ($said -match $stages)
    Check 'the installed brain runs' ((& "$dest\brain.exe" --version) -match [regex]::Escape($version))
    Check 'the folder is on the user PATH' (((Get-UserPath) -split ';') -contains $dest)

    # A %VAR% entry the user already has is written back expanded, so programs get a real path.
    Check 'an existing %VAR% PATH entry is stored expanded' (((Get-UserPath) -split ';') -contains "$env:SystemRoot\brain-test-entry")
    Check 'no %VAR% is left in the stored PATH' ((Get-UserPath) -notmatch '%')

    # A second install swaps over the first: a marker in the old folder must be gone.
    Set-Content "$dest\old-install-marker" 'old'
    $before = ((Get-UserPath) -split ';').Count
    $err = Run $box $home1
    Check 'a second install succeeds' ($null -eq $err)
    Check 'a second install replaces the old folder' (-not (Test-Path "$dest\old-install-marker"))
    Check 'a second install adds no second PATH entry' (((Get-UserPath) -split ';').Count -eq $before)
    Check 'a second install leaves no staging folder' (@(Get-ChildItem (Split-Path $dest) -Filter '.brain-new-*').Count -eq 0)

    # ChatGPT is offered only by a brain that can connect it, and 0.11.1 cannot, so even at a
    # console nothing is asked.
    $script:offered = 0
    function Read-Host { $script:offered++; 'no' }
    function Test-Interactive { $true }
    $err = Run $box $home1
    Check 'a brain that cannot connect ChatGPT is not asked about it' (($null -eq $err) -and ($script:offered -eq 0))

    # A swap that fails (a running program has its working folder inside the old install) leaves
    # the old install in place.
    $holder = Start-Process "$env:SystemRoot\System32\ping.exe" -ArgumentList '-n', '30', '127.0.0.1' -WorkingDirectory $dest -PassThru -WindowStyle Hidden
    try { $err = Run $box $home1 } finally { Stop-Process -Id $holder.Id -Force; $holder.WaitForExit() }
    Check 'an install the swap cannot replace fails and says to close brain' ($err -match 'close brain')
    Check 'a failed swap keeps the old install' (Test-Path "$dest\brain.exe")
    Check 'a failed swap leaves no staging folder' (@(Get-ChildItem (Split-Path $dest) -Filter '.brain-new-*').Count -eq 0)

    function Get-Size($Url) { throw 'no size' }
    $err = Run $box
    Check 'a size that cannot be read is left out and the install goes on' (($null -eq $err) -and ($said -match 'Downloading brain [0-9.]+\. This'))

    $tamper = Damaged 'tampered' { param($d) [IO.File]::AppendAllText("$d\$name", 'x') }
    $err = Run $tamper
    Check 'a changed archive is refused' ($err -match 'SHA-256')
    Check 'a refused archive installs nothing' ((Brains $env:BRAIN_HOME).Count -eq 0)

    # The hash matches, the signature does not: a file added to the real archive, SHA256SUMS redone.
    $unsigned = Damaged 'unsigned' {
        param($d)
        $x = Join-Path $d 'x'
        New-Item -ItemType Directory -Path $x | Out-Null
        & $tar -xzf "$d\$name" -C $x
        Set-Content "$x\brain-$version\extra" 'extra'
        & $tar -czf "$d\$name" -C $x "brain-$version"
        $hash = (Get-FileHash -Algorithm SHA256 "$d\$name").Hash.ToLower()
        Set-Content "$d\SHA256SUMS" "$hash  $name"
    }
    $err = Run $unsigned
    Check 'an archive with a good hash and no release signature is refused' ($err -match 'not signed')
    Check 'an unsigned archive installs nothing' ((Brains $env:BRAIN_HOME).Count -eq 0)

    $missing = Damaged 'missing' {
        param($d)
        Set-Content "$d\SHA256SUMS" ((Get-Content "$d\SHA256SUMS") | Where-Object { $_ -notmatch [regex]::Escape($name) })
    }
    $err = Run $missing
    Check 'an archive SHA256SUMS does not list is refused' ($err -match 'does not list')

    $twice = Damaged 'twice' {
        param($d)
        $line = (Get-Content "$d\SHA256SUMS") | Where-Object { $_ -match [regex]::Escape($name) }
        Add-Content "$d\SHA256SUMS" $line
    }
    $err = Run $twice
    Check 'an archive SHA256SUMS lists twice is refused' ($err -match 'more than once')

    foreach ($bad in @('1.2', "1.2.3`n", '1.2.3/../x', '')) {
        $err = try { Get-Version $bad; $null } catch { "$_" }
        Check "a version that is not a release is refused: '$($bad.Trim())'" ($err -match 'not a release version')
    }

    Check 'a brain.exe Windows cannot start is not called unsigned' ((Get-VerifyFailure $name -1073741515) -match 'Visual C\+\+ runtime')
    Check 'any other failure names its exit code' ((Get-VerifyFailure $name 1) -match 'exit code 1')

    # The form docs/install.md gives, from the file as GitHub serves it.
    $env:BRAIN_HOME = Join-Path $box 'home-docs'
    & ([scriptblock]::Create((Get-Content -Raw "$PSScriptRoot\install.ps1"))) $version | Out-Null
    Check 'the documented one-liner installs' ((Brains $env:BRAIN_HOME).Count -eq 1)
} finally {
    Set-ItemProperty -Path 'HKCU:\Environment' -Name Path -Type ExpandString -Value $userPath
    Remove-Item -Recurse -Force $box -ErrorAction SilentlyContinue
}
if ($failed) { exit 1 }
