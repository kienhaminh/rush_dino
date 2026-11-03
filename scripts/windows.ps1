# Build and run the native Windows CLI/server from a source checkout.
[CmdletBinding(PositionalBinding = $false)]
param(
    [ValidateSet('install', 'build', 'run')]
    [string]$Action = 'build',
    [switch]$Release
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'This entrypoint requires native Windows. Use build-and-run.sh on Unix.' }
if ($Action -eq 'install') {
    & (Join-Path $PSScriptRoot 'install.ps1')
    return
}
$root = Split-Path $PSScriptRoot -Parent
foreach ($tool in @('cargo', 'bun')) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "Install $tool for Windows, reopen PowerShell, then retry. Rust MSVC builds also require Visual Studio C++ Build Tools and the Windows SDK."
    }
}
$previousWrapper = $env:RUSTC_WRAPPER
if (-not $env:RUSTC_WRAPPER -and -not (Get-Command sccache -ErrorAction SilentlyContinue)) { $env:RUSTC_WRAPPER = '' }
Push-Location $root
try {
    Push-Location (Join-Path $root 'web')
    try {
        & bun install --frozen-lockfile
        if ($LASTEXITCODE -ne 0) { throw "Bun install failed (exit $LASTEXITCODE)." }
        & bun run build
        if ($LASTEXITCODE -ne 0) { throw "Web build failed (exit $LASTEXITCODE)." }
    } finally { Pop-Location }
    $cargoArguments = @('build', '--locked', '-p', 'rushdino-cli')
    $profile = 'debug'
    if ($Release) { $cargoArguments += '--release'; $profile = 'release' }
    & cargo @cargoArguments
    if ($LASTEXITCODE -ne 0) { throw "Rust build failed (exit $LASTEXITCODE)." }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $binary = Join-Path $target "$profile/rushdino.exe"
    & $binary --help | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Built CLI failed its startup check.' }
    Write-Host "Built native Windows CLI and embedded web UI: $binary"
    if ($Action -eq 'run') {
        & $binary start --foreground
        if ($LASTEXITCODE -ne 0) { throw "Server exited with code $LASTEXITCODE." }
    }
} finally {
    Pop-Location
    $env:RUSTC_WRAPPER = $previousWrapper
}
