# Tests for install.ps1 on a Windows runner, against the real v0.10.0 release in a throwaway
# BRAIN_HOME. The archive and SHA256SUMS are downloaded once; the checks then serve them, or a
# damaged copy, from a folder in place of GitHub.
#
# Usage: pwsh scripts/install.test.ps1
$ErrorActionPreference = 'Stop'
$version = '0.10.0'
$name = "brain-$version-x86_64-pc-windows-msvc.tar.gz"
$base = "https://github.com/omit-nz/brain/releases/download/v$version"
$failed = 0

$box = Join-Path ([IO.Path]::GetTempPath()) ("brain-install-test-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $box | Out-Null
Invoke-WebRequest -UseBasicParsing "$base/$name" -OutFile "$box\$name"
Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile "$box\SHA256SUMS"

. "$PSScriptRoot\install.ps1"

# Serves the folder named in $script:serve instead of GitHub.
function Fetch($Url, $Out) { Copy-Item (Join-Path $script:serve (Split-Path $Url -Leaf)) $Out }

function Check($Label, $Ok) {
    if ($Ok) { Write-Host "ok   $Label" } else { Write-Host "FAIL $Label"; $script:failed++ }
}

# Runs an install into a fresh home, or into $Dir; returns the error text, or $null when it succeeded.
function Run($Serve, $Dir = (Join-Path $box ("home-" + [guid]::NewGuid()))) {
    $script:serve = $Serve
    $env:BRAIN_HOME = $Dir
    try { Install-Brain $version | Out-Null; $null } catch { "$_" }
}

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')

$err = Run $box
$dest = (& (Get-ChildItem "$env:BRAIN_HOME" -Recurse -Filter brain.exe | Select-Object -First 1).FullName install-dir).Trim()
Check 'a good release installs' ($null -eq $err)
Check 'the installed brain runs' ((& "$dest\brain.exe" --version) -match [regex]::Escape($version))
Check 'the folder is on the user PATH' (([Environment]::GetEnvironmentVariable('Path', 'User') -split ';') -contains $dest)
$before = ([Environment]::GetEnvironmentVariable('Path', 'User') -split ';').Count
Run $box $env:BRAIN_HOME | Out-Null
Check 'a second install adds no second PATH entry' (([Environment]::GetEnvironmentVariable('Path', 'User') -split ';').Count -eq $before)

$tamper = Join-Path $box 'tampered'
New-Item -ItemType Directory -Path $tamper | Out-Null
Copy-Item "$box\$name", "$box\SHA256SUMS" $tamper
[IO.File]::AppendAllText("$tamper\$name", 'x')
$err = Run $tamper
Check 'a changed archive is refused' ($err -match 'SHA-256')
Check 'a refused archive leaves no install' (-not (Test-Path (Join-Path $env:BRAIN_HOME 'data')))

$missing = Join-Path $box 'missing'
New-Item -ItemType Directory -Path $missing | Out-Null
Copy-Item "$box\$name" $missing
Set-Content "$missing\SHA256SUMS" ((Get-Content "$box\SHA256SUMS") | Where-Object { $_ -notmatch [regex]::Escape($name) })
$err = Run $missing
Check 'an archive SHA256SUMS does not list is refused' ($err -match 'does not list')

$err = try { Get-Version 'v1.2'; $null } catch { "$_" }
Check 'a version that is not a release is refused' ($err -match 'not a release version')

# The form docs/install.md gives, from the file as GitHub serves it.
$env:BRAIN_HOME = Join-Path $box 'home-docs'
& ([scriptblock]::Create((Get-Content -Raw "$PSScriptRoot\install.ps1"))) $version | Out-Null
Check 'the documented one-liner installs' ((Get-ChildItem $env:BRAIN_HOME -Recurse -Filter brain.exe).Count -eq 1)

[Environment]::SetEnvironmentVariable('Path', $userPath, 'User')
Remove-Item -Recurse -Force $box
if ($failed) { exit 1 }
