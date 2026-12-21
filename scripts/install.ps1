# Install brain from a signed release on Windows.
#
# Usage: install.ps1 <version>
#
# Downloads the Windows archive and SHA256SUMS over HTTPS, checks the archive against SHA256SUMS,
# unpacks it, and has the brain it holds check the archive's signature against the release key
# built into it. Only then does the release folder replace the install, and that folder go on the
# user PATH. docs/release.md says what this first install trusts. Runs in Windows PowerShell 5.1
# and PowerShell 7.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$repo = 'omit-nz/brain'

function Fetch($Url, $Out) {
    Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Out
}

function Get-Size($Url) {
    [long]@((Invoke-WebRequest -UseBasicParsing -Method Head -TimeoutSec 10 -Uri $Url).Headers['Content-Length'])[0]
}

# A version goes into URLs and file names, so it is checked before anything is fetched.
function Get-Version($Version) {
    $Version = "$Version" -replace '^v', ''
    if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.+-]+)?\z') { throw "not a release version: $Version" }
    $Version
}

# Why release-verify failed. 0xC0000135 is Windows refusing to start brain.exe for want of a library,
# which says nothing about the signature.
function Get-VerifyFailure($Name, $Code) {
    if ($Code -eq -1073741515) {
        return "Windows could not start the brain in $Name because the Microsoft Visual C++ runtime is missing; install it from https://aka.ms/vs/17/release/vc_redist.x64.exe, then run this again; nothing installed"
    }
    "$Name is not signed by the brain release key (exit code $Code); nothing installed"
}

function Install-Brain([string]$Version) {
    $Version = Get-Version $Version
    $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    if ($arch -ne 'AMD64') { throw "brain publishes no release for Windows on $arch" }
    $name = "brain-$Version-x86_64-pc-windows-msvc.tar.gz"
    $base = "https://github.com/$repo/releases/download/v$Version"
    $work = Join-Path ([IO.Path]::GetTempPath()) ("brain-install-" + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $work | Out-Null
    $stage = $null
    try {
        # The size only tells the person how long to wait, so an install goes on without it.
        $size = try { Get-Size "$base/$name" } catch { 0 }
        $mb = if ($size) { " ($([math]::Ceiling($size / 1MB)) MB)" }
        Write-Host "Downloading brain $Version$mb. This can take a few minutes..."
        Fetch "$base/$name" "$work\$name"
        Fetch "$base/SHA256SUMS" "$work\SHA256SUMS"
        Write-Host "Checking the download..."
        $lines = @(Get-Content "$work\SHA256SUMS" | Where-Object { ($_.Trim() -split '\s+', 2)[1] -in @($name, "*$name") })
        if ($lines.Count -eq 0) { throw "SHA256SUMS does not list $name" }
        if ($lines.Count -gt 1) { throw "SHA256SUMS lists $name more than once" }
        $expected = ($lines[0].Trim() -split '\s+')[0].ToLower()
        if ($expected -notmatch '^[0-9a-f]{64}$') { throw "SHA256SUMS holds no SHA-256 for $name" }
        $got = (Get-FileHash -Algorithm SHA256 "$work\$name").Hash.ToLower()
        if ($got -ne $expected) { throw "$name has SHA-256 $got, SHA256SUMS says $expected; nothing installed" }

        New-Item -ItemType Directory -Path "$work\unpacked" | Out-Null
        & "$env:SystemRoot\System32\tar.exe" -xzf "$work\$name" -C "$work\unpacked"
        if ($LASTEXITCODE -ne 0) { throw "could not unpack $name" }
        $new = "$work\unpacked\brain-$Version"
        if (-not (Test-Path "$new\brain.exe")) { throw "$name holds no brain-$Version\brain.exe" }
        & "$new\brain.exe" release-verify "$work\$name" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw (Get-VerifyFailure $name $LASTEXITCODE) }

        # The new release is copied in beside the install first, so the swap is two renames on one
        # volume, and a failed swap puts the old install back.
        $dest = (& "$new\brain.exe" install-dir | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or -not $dest) { throw "the brain in $name did not say where to install" }
        $parent = Split-Path $dest
        Write-Host "Installing into $dest..."
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
        $stage = Join-Path $parent (".brain-new-" + [guid]::NewGuid())
        New-Item -ItemType Directory -Path $stage | Out-Null
        Copy-Item -LiteralPath $new -Destination "$stage\brain" -Recurse
        $held = @(Stop-BrainTasks $dest)
        try {
            if (Test-Path -LiteralPath $dest) {
                try { Move-Item -LiteralPath $dest -Destination "$stage\old" } catch {
                    throw "could not replace the old install; close brain and any window open in $dest, then run this again: $_"
                }
            }
            try {
                Move-Item -LiteralPath "$stage\brain" -Destination $dest
            } catch {
                $why = $_
                if (Test-Path -LiteralPath "$stage\old") {
                    try { Move-Item -LiteralPath "$stage\old" -Destination $dest } catch {
                        $kept = $stage
                        $stage = $null
                        throw "the swap failed; the old install is at $kept\old, rename it to $dest"
                    }
                }
                throw "could not move the new release into place; nothing changed: $why"
            }
        } finally {
            Start-BrainTasks $held
        }

        Add-UserPath $dest
        & "$dest\brain.exe" --version
        if ($LASTEXITCODE -ne 0) { throw "the installed brain does not run" }
        Write-Host "brain $Version is installed. Open a new PowerShell window to use it."
        Request-ChatGPT "$dest\brain.exe" (Split-Path (Split-Path $dest))
    } finally {
        Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
        if ($stage) { Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue }
    }
}

# Connecting ChatGPT is offered here, as one yes or no, so nobody has to know the command. It is
# asked only at a person's console, only when the brain just installed can do it, and only while
# ChatGPT is not connected yet; anything but yes sets nothing up, and a failed connect leaves the
# install as it is.
function Test-Interactive { [Environment]::UserInteractive -and -not [Console]::IsInputRedirected }

function Connect-ChatGPT($Exe) { & $Exe connect chatgpt }

# Windows PowerShell 5.1 makes a native program's error output a terminating error while
# $ErrorActionPreference is Stop, so both calls run with it at Continue and are judged by exit code.
function Request-ChatGPT($Exe, $Data) {
    $ErrorActionPreference = 'Continue'
    if (-not (Test-Interactive)) { return }
    if (Test-Path -LiteralPath (Join-Path $Data 'chatgpt\settings.toml')) { return }
    & $Exe connect chatgpt --help 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { return }
    $answer = Read-Host 'Connect ChatGPT to brain now, so ChatGPT can search and save to your notes? It needs a ChatGPT Business, Enterprise or Edu plan. (yes/no)'
    if ("$answer".Trim() -notmatch '^(y|yes)$') { return }
    Connect-ChatGPT $Exe
    if ($LASTEXITCODE -ne 0) { Write-Host 'ChatGPT is not connected; brain is installed all the same.' }
}

# The scheduled task `brain connect chatgpt` registers runs brain.exe from the install, and Windows
# will not rename a folder a running program is in. So a running task of brain's is stopped for the
# swap, its processes waited for, and started again after, whether the swap worked or not.
function Stop-BrainTasks($Dest) {
    $exe = Join-Path $Dest 'brain.exe'
    $tasks = @(Get-ScheduledTask -ErrorAction SilentlyContinue | Where-Object {
            $_.State -eq 'Running' -and @($_.Actions | Where-Object { $_.Execute -eq $exe }).Count -gt 0
        })
    if ($tasks.Count -eq 0) { return }
    Write-Host 'Stopping the ChatGPT tunnel while brain is replaced...'
    foreach ($t in $tasks) { Stop-ScheduledTask -TaskPath $t.TaskPath -TaskName $t.TaskName }
    $until = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $until -and @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
                $_.Path -and $_.Path.StartsWith("$Dest\", [StringComparison]::OrdinalIgnoreCase)
            }).Count -gt 0) {
        Start-Sleep -Milliseconds 200
    }
    $tasks
}

function Start-BrainTasks($Tasks) {
    foreach ($t in @($Tasks)) {
        try {
            Start-ScheduledTask -TaskPath $t.TaskPath -TaskName $t.TaskName
            Write-Host 'Started the ChatGPT tunnel again.'
        } catch {
            Write-Warning "the ChatGPT tunnel did not start again; it starts at your next login: $_"
        }
    }
}

# Puts a folder on the user PATH once. SetEnvironmentVariable tells Explorer and new windows of the
# change but stores a plain string, so the entries are read expanded: a %VAR% kept raw would reach
# programs unexpanded. This window gets the folder too.
function Add-UserPath($Dir) {
    $entries = @([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' | Where-Object { $_ })
    if (($entries | ForEach-Object { $_.TrimEnd('\') }) -notcontains $Dir.TrimEnd('\')) {
        [Environment]::SetEnvironmentVariable('Path', ((@($entries) + $Dir) -join ';'), 'User')
    }
    if (($env:Path -split ';') -notcontains $Dir) { $env:Path += ";$Dir" }
}

if ($MyInvocation.InvocationName -ne '.') { Install-Brain $args[0] }
