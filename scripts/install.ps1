# Install brain from a signed release on Windows.
#
# Usage: install.ps1 [<version>]     the newest release when no version is given
#
# Downloads the Windows archive and SHA256SUMS over HTTPS, checks the archive against SHA256SUMS,
# unpacks it, and has the brain it holds check the archive's signature against the release key
# built into it. Only then does the release folder replace the install, and that folder go on the
# user PATH. docs/release.md says what this first install trusts.
$ErrorActionPreference = 'Stop'
$repo = 'omit-nz/brain'

function Fetch($Url, $Out) {
    Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Out
}

# The release a version names, or the newest when none is given.
function Get-Version($Version) {
    if (-not $Version) {
        $page = Invoke-WebRequest -UseBasicParsing -Uri "https://github.com/$repo/releases/latest" -MaximumRedirection 0 -SkipHttpErrorCheck
        $Version = ($page.Headers.Location -as [string]).Split('/')[-1]
    }
    $Version = $Version -replace '^v', ''
    if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+$') { throw "not a release version: $Version" }
    $Version
}

function Install-Brain([string]$Version) {
    $Version = Get-Version $Version
    $name = "brain-$Version-x86_64-pc-windows-msvc.tar.gz"
    $base = "https://github.com/$repo/releases/download/v$Version"
    $work = Join-Path ([IO.Path]::GetTempPath()) ("brain-install-" + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        Fetch "$base/$name" "$work\$name"
        Fetch "$base/SHA256SUMS" "$work\SHA256SUMS"
        $line = Get-Content "$work\SHA256SUMS" | Where-Object { ($_ -split '\s+', 2)[1] -in @($name, "*$name") }
        if (-not $line) { throw "SHA256SUMS does not list $name" }
        $expected = ($line -split '\s+')[0].ToLower()
        $got = (Get-FileHash -Algorithm SHA256 "$work\$name").Hash.ToLower()
        if ($got -ne $expected) { throw "$name has SHA-256 $got, SHA256SUMS says $expected; nothing installed" }

        New-Item -ItemType Directory -Path "$work\unpacked" | Out-Null
        tar -xzf "$work\$name" -C "$work\unpacked"
        if ($LASTEXITCODE -ne 0) { throw "could not unpack $name" }
        $new = "$work\unpacked\brain-$Version"
        if (-not (Test-Path "$new\brain.exe")) { throw "$name holds no brain-$Version\brain.exe" }
        & "$new\brain.exe" release-verify "$work\$name" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "$name is not signed by the brain release key; nothing installed" }

        # The new release is copied in beside the install first, so the swap is two renames on one
        # volume, and a failed swap puts the old install back.
        $dest = (& "$new\brain.exe" install-dir).Trim()
        $parent = Split-Path $dest
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
        $stage = Join-Path $parent (".brain-new-" + [guid]::NewGuid())
        New-Item -ItemType Directory -Path $stage | Out-Null
        Copy-Item -Recurse $new "$stage\brain"
        if (Test-Path $dest) { Move-Item $dest "$stage\old" }
        try {
            Move-Item "$stage\brain" $dest
        } catch {
            if (Test-Path "$stage\old") { Move-Item "$stage\old" $dest }
            throw "could not move the new release into place; nothing changed: $_"
        }
        Remove-Item -Recurse -Force $stage

        Add-UserPath $dest
        & "$dest\brain.exe" --version
        Write-Host "Open a new PowerShell window, then run: brain connect codex"
    } finally {
        Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    }
}

# Puts a folder on the user PATH once; this window gets it too.
function Add-UserPath($Dir) {
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($user -split ';') -notcontains $Dir) {
        [Environment]::SetEnvironmentVariable('Path', (@($user, $Dir) | Where-Object { $_ }) -join ';', 'User')
    }
    if (($env:Path -split ';') -notcontains $Dir) { $env:Path += ";$Dir" }
}

if ($MyInvocation.InvocationName -ne '.') { Install-Brain $args[0] }
