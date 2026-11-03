# Native Windows release installer, usable from a file or `iwr ... | iex`.
[CmdletBinding(PositionalBinding = $false)]
param(
    [string]$InstallDirectory = (Join-Path $env:LOCALAPPDATA 'RushDino\bin'),
    [switch]$NoPath
)

function Install-RushDino {
    $ErrorActionPreference = 'Stop'
    if ($env:OS -ne 'Windows_NT') {
        throw 'Use scripts/install.sh on macOS or Linux. This installer requires Windows.'
    }
    $architecture = $env:PROCESSOR_ARCHITEW6432
    if (-not $architecture) { $architecture = $env:PROCESSOR_ARCHITECTURE }
    if ($architecture -ne 'AMD64') {
        throw "The native release currently supports x64 Windows. Detected: $architecture."
    }
    $destination = [IO.Path]::GetFullPath($InstallDirectory)
    if ($destination.Contains(';')) { throw 'InstallDirectory cannot contain a PATH separator (;).' }
    $temporary = Join-Path ([IO.Path]::GetTempPath()) ('rushdino-install-' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($temporary)
    $staged = $null
    try {
        Write-Host 'Installing native RushDino for Windows x64...'
        $release = Invoke-RestMethod -Uri 'https://api.github.com/repos/kienhaminh/rush_dino/releases/latest' -TimeoutSec 30
        if ($release.draft -or $release.prerelease -or $release.tag_name -notmatch '^v?\d+\.\d+\.\d+$') {
            throw 'GitHub did not return a stable release.'
        }
        $asset = 'rushdino-windows-x86_64.exe'
        foreach ($name in @($asset, "$asset.sha256")) {
            if (-not @($release.assets | Where-Object { $_.name -ceq $name }).Count) {
                throw "Release $($release.tag_name) has no $name asset. Native Windows releases have not been published yet, or this release is incomplete."
            }
            $url = "https://github.com/kienhaminh/rush_dino/releases/download/$($release.tag_name)/$name"
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile (Join-Path $temporary $name) -TimeoutSec 180
        }
        $checksum = [IO.File]::ReadAllText((Join-Path $temporary "$asset.sha256")).Trim()
        if ($checksum -notmatch ('^([a-fA-F0-9]{64})[ \t]+\*?' + [regex]::Escape($asset) + '$')) {
            throw 'The SHA-256 file does not name the exact Windows release asset.'
        }
        $expected = $Matches[1]
        $candidate = Join-Path $temporary $asset
        if ((Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash -ine $expected) {
            throw 'Release checksum mismatch; nothing was installed.'
        }
        & $candidate --help | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'The downloaded native CLI failed its startup check; nothing was installed.' }
        [void][IO.Directory]::CreateDirectory($destination)
        $binary = Join-Path $destination 'rushdino.exe'
        $staged = Join-Path $destination ('.rushdino-install-' + [guid]::NewGuid().ToString('N') + '.exe')
        Copy-Item -LiteralPath $candidate -Destination $staged
        try {
            if ([IO.File]::Exists($binary)) { [IO.File]::Replace($staged, $binary, $null) }
            else { [IO.File]::Move($staged, $binary) }
        } catch {
            throw "Cannot replace rushdino.exe. Run 'rushdino stop' and close other RushDino processes, then retry. Existing installation was retained. $_"
        }
        if (-not $NoPath) {
            $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
            if (@($userPath -split ';') -notcontains $destination) {
                $updatedPath = if ([string]::IsNullOrEmpty($userPath)) { $destination } else { $userPath.TrimEnd(';') + ';' + $destination }
                [Environment]::SetEnvironmentVariable('Path', $updatedPath, 'User')
            }
            if (@($env:Path -split ';') -notcontains $destination) { $env:Path += ';' + $destination }
        }
        Write-Host "Installed and checked $($release.tag_name): $binary"
        Write-Host 'Run rushdino init, then rushdino start. Use rushdino start --foreground to keep it in this terminal.'
        if ($NoPath) { Write-Host 'PATH was not changed; invoke the binary by its full path.' }
    }
    finally {
        if ($staged -and [IO.File]::Exists($staged)) { Remove-Item -LiteralPath $staged -Force }
        Remove-Item -LiteralPath $temporary -Recurse -Force
    }
}

Install-RushDino
