# Run RushDino inside an existing WSL2 distribution.
[CmdletBinding()]
param(
    [ValidateSet('install', 'build', 'dev')]
    [string]$Action = 'install',
    [ValidatePattern('^[A-Za-z0-9][A-Za-z0-9._-]*$')]
    [string]$Distribution = 'Ubuntu-24.04',
    [string]$LinuxSourcePath
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') {
    throw 'This script requires Windows and WSL2.'
}
if (-not (Get-Command wsl.exe -ErrorAction SilentlyContinue)) {
    throw "WSL is unavailable. Install it with 'wsl --install -d $Distribution', complete setup, and retry."
}
if ($Action -ne 'install' -and [string]::IsNullOrWhiteSpace($LinuxSourcePath)) {
    throw "Specify -LinuxSourcePath with the Linux path of an existing checkout for '$Action'."
}

$listing = (& wsl.exe --list --verbose 2>&1 | Out-String) -replace "`0", ''
if ($LASTEXITCODE -ne 0) {
    throw "Cannot list WSL distributions. Install WSL with 'wsl --install -d $Distribution', complete setup, and retry."
}
$escapedDistribution = [regex]::Escape($Distribution)
$entry = @($listing -split "`r?`n" | Where-Object { $_ -match "^\s*\*?\s*$escapedDistribution\s+.*\s+([12])\s*$" })
if ($entry.Count -ne 1) {
    throw "WSL distribution '$Distribution' was not found. Install it with 'wsl --install -d $Distribution' and complete setup."
}
if ($entry[0] -notmatch '\s2\s*$') {
    throw "'$Distribution' must use WSL2. Run 'wsl --set-version $Distribution 2' and retry."
}

# Encode user input so WSL receives only shell-safe arguments.
$sourceBytes = [System.Text.Encoding]::UTF8.GetBytes($LinuxSourcePath + '')
$sourceArgument = [Convert]::ToBase64String($sourceBytes)
if ($sourceArgument.Length -eq 0) { $sourceArgument = '-' }
$linuxScript = @'
set -euo pipefail
if [ "$(id -u)" -eq 0 ]; then
  echo 'Configure a non-root default WSL user before running this script.' >&2
  exit 1
fi
case "$1" in
  install)
    tmpdir=$(mktemp -d)
    trap 'rm -rf "$tmpdir"' EXIT
    url=https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh
    if command -v curl >/dev/null 2>&1; then
      curl -fsSL "$url" -o "$tmpdir/install.sh"
    elif command -v wget >/dev/null 2>&1; then
      wget -q "$url" -O "$tmpdir/install.sh"
    else
      echo 'Install curl or wget in the WSL distribution and retry.' >&2
      exit 1
    fi
    mkdir -p "$HOME/.local/bin"
    if [ ! -w "$HOME/.local/bin" ]; then
      echo "Cannot write to $HOME/.local/bin; fix its permissions and retry." >&2
      exit 1
    fi
    RUSHDINO_BUILD_FROM_SOURCE=0 RUSHDINO_BINARY_INSTALL=1 RUSHDINO_INSTALL_DIR="$HOME/.local/bin" bash "$tmpdir/install.sh"
    ;;
  build|dev)
    IFS= read -r -d '' source_path < <(printf '%s' "$2" | base64 -d; printf '\0') || true
    if [ ! -f "$source_path/Cargo.toml" ] || [ ! -f "$source_path/scripts/build-and-run.sh" ]; then
      echo 'LinuxSourcePath must point to an existing RushDino checkout inside WSL.' >&2
      exit 1
    fi
    source_path=$(cd -- "$source_path" && pwd -P)
    case "$source_path" in
      /mnt/[a-zA-Z]|/mnt/[a-zA-Z]/*)
        echo 'Place the checkout in the WSL Linux filesystem, not a Windows drive mount.' >&2
        exit 1
        ;;
    esac
    export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:$PATH"
    for tool in bun cargo; do
      if ! command -v "$tool" >/dev/null 2>&1; then
        echo "Install $tool in the WSL distribution and retry." >&2
        exit 1
      fi
    done
    cd -- "$source_path"
    (cd web && bun install --frozen-lockfile)
    if [ "$1" = build ]; then
      exec bash scripts/build-and-run.sh build
    else
      exec bash scripts/build-and-run.sh run
    fi
    ;;
esac
'@
$linuxScript = $linuxScript -replace "`r`n", "`n"
$scriptArgument = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($linuxScript))
# Only validated action names and base64 data enter this command string. Avoid
# nested quotes: Windows PowerShell 5.1 uses legacy native argument marshalling.
$scriptArgument | & wsl.exe --distribution $Distribution --exec bash -c "tr -d '\r\n' | base64 -d | bash -s -- $Action $sourceArgument"
exit $LASTEXITCODE
