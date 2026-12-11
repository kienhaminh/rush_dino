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
    $token = $env:GH_TOKEN
    if ([string]::IsNullOrWhiteSpace($token)) { $token = $env:GITHUB_TOKEN }
    if ([string]::IsNullOrWhiteSpace($token) -and (Get-Command gh -ErrorAction SilentlyContinue)) {
        try {
            $candidateToken = & gh auth token 2>$null
            if ($LASTEXITCODE -eq 0 -and $candidateToken.Count -eq 1) { $token = [string]$candidateToken }
        } catch { $token = $null }
    }
    if (-not [string]::IsNullOrWhiteSpace($token)) { $token = $token.Trim() }
    else { $token = $null }
    $metadataHeaders = @{ Accept = 'application/vnd.github+json' }
    if ($token) { $metadataHeaders.Authorization = "Bearer $token" }
    $destination = [IO.Path]::GetFullPath($InstallDirectory)
    if ($destination.Contains(';')) { throw 'InstallDirectory cannot contain a PATH separator (;).' }
    $temporary = Join-Path ([IO.Path]::GetTempPath()) ('rushdino-install-' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($temporary)
    $staged = $null
    try {
        Write-Host 'Installing native RushDino for Windows x64...'
        try {
            $release = Invoke-RestMethod -Uri 'https://api.github.com/repos/kienhaminh/rush_dino/releases/latest' -Headers $metadataHeaders -TimeoutSec 30 -MaximumRedirection 0
        } catch {
            throw 'Could not fetch the latest GitHub release. Check repository access and GitHub authentication.'
        }
        if ($release.draft -or $release.prerelease -or $release.tag_name -notmatch '^v?\d+\.\d+\.\d+$') {
            throw 'GitHub did not return a stable release.'
        }
        $asset = 'rushdino-windows-x86_64.exe'
        foreach ($name in @($asset, "$asset.sha256")) {
            $assets = @($release.assets | Where-Object { $_.name -ceq $name })
            if ($assets.Count -ne 1) {
                throw "Release $($release.tag_name) must have exactly one $name asset."
            }
            $output = Join-Path $temporary $name
            if ($token) {
                $assetId = [string]$assets[0].id
                if ($assetId -notmatch '^[1-9][0-9]*$') { throw "Release $($release.tag_name) has an invalid asset ID." }
                $url = "https://api.github.com/repos/kienhaminh/rush_dino/releases/assets/$assetId"
                $handler = $null
                $client = $null
                $response = $null
                $stream = $null
                $file = $null
                $location = $null
                try {
                    Add-Type -AssemblyName System.Net.Http
                    $handler = New-Object System.Net.Http.HttpClientHandler
                    $handler.AllowAutoRedirect = $false
                    $client = New-Object System.Net.Http.HttpClient -ArgumentList $handler
                    $client.Timeout = [TimeSpan]::FromSeconds(180)
                    if (-not $client.DefaultRequestHeaders.TryAddWithoutValidation('Authorization', "Bearer $token") -or
                        -not $client.DefaultRequestHeaders.TryAddWithoutValidation('Accept', 'application/octet-stream') -or
                        -not $client.DefaultRequestHeaders.TryAddWithoutValidation('User-Agent', 'RushDino-Installer')) {
                        throw 'Cannot prepare GitHub request headers.'
                    }
                    $response = $client.GetAsync($url).GetAwaiter().GetResult()
                    $status = [int]$response.StatusCode
                    if ($status -eq 200) {
                        $stream = $response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
                        $file = [IO.File]::Create($output)
                        $stream.CopyTo($file)
                    } elseif ($status -in @(301, 302, 303, 307, 308)) {
                        $location = [string]$response.Headers.Location
                    } else {
                        throw 'GitHub did not return the release asset.'
                    }
                } catch {
                    throw "Could not download release asset $name. Check GitHub authentication and repository access."
                } finally {
                    if ($file) { $file.Dispose() }
                    if ($stream) { $stream.Dispose() }
                    if ($response) { $response.Dispose() }
                    if ($client) { $client.Dispose() }
                    elseif ($handler) { $handler.Dispose() }
                }
                if ($status -ne 200) {
                    $redirect = $null
                    if (-not [Uri]::TryCreate($location, [UriKind]::Absolute, [ref]$redirect) -or $redirect.Scheme -ne 'https' -or
                        ($redirect.Host -ne 'github.com' -and $redirect.Host -notlike '*.githubusercontent.com' -and $redirect.Host -notlike 'github-production-release-asset-*.s3.amazonaws.com')) {
                        throw 'GitHub returned an untrusted release asset redirect.'
                    }
                    try {
                        Invoke-WebRequest -UseBasicParsing -Uri $redirect.AbsoluteUri -OutFile $output -TimeoutSec 180
                    } catch { throw "Could not download release asset $name." }
                }
            } else {
                $url = "https://github.com/kienhaminh/rush_dino/releases/download/$($release.tag_name)/$name"
                Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $output -TimeoutSec 180
            }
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
            if ([IO.File]::Exists($binary)) { [IO.File]::Replace($staged, $binary, [System.Management.Automation.Language.NullString]::Value) }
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
