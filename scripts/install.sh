#!/usr/bin/env bash
# Started with `sh install.sh` (dash on Debian and Ubuntu): run again under bash.
if [ -z "${BASH_VERSION:-}" ]; then
  if [ -f "$0" ] && command -v bash >/dev/null 2>&1; then
    exec bash "$0" "$@"
  fi
  echo "The RushDino installer needs bash: curl -fsSL <installer URL> | bash" >&2
  exit 1
fi
set -euo pipefail

# ---------------------------------------------------------------------------
# RushDino Installer
#
# Modes (auto-detected, can be overridden with env vars):
#   Source mode  – when Cargo.toml exists relative to this script. Checks the
#                  Rust toolchain, builds the CLI binary, then installs it.
#   Binary mode  – downloads the pre-built binary from GitHub Releases,
#                  verifies its checksum, and installs it.
#
# Environment variable overrides:
#   RUSHDINO_BUILD_FROM_SOURCE=1   Force source mode (requires tools + source)
#   RUSHDINO_BINARY_INSTALL=1      Force binary download mode
#   RUSHDINO_INSTALL_DIR=/path     Override the installation directory
#   RUSHDINO_BINARY=/path          Install a binary you already have (a CI build, an offline copy)
#
# Server install (Linux): `install.sh --server` (or `curl … | bash -s -- --server`)
# also sets the machine up as a RushDino server: a system user `rushdino` when run
# as root, the systemd service with linger, the remote port (HTTPS on TCP 28843 with
# a certificate the desktop pins through its connect code; only registered desktops
# get in), and a health check. Options and variables for it:
#   --url https://host:28843       The address desktops reach the remote port at
#                                  (default: this machine's own address; also
#                                  RUSHDINO_PUBLIC_URL)
#   --tailscale                    Reach the server only over Tailscale Serve instead
#                                  (no open port; desktops must be in the same tailnet)
#   TS_AUTHKEY=tskey-…             With --tailscale: join the tailnet without a login link
#   TS_HOSTNAME=name               With --tailscale: the machine's tailnet name (default: rushdino)
#   RUSHDINO_SERVICE_USER=name     The user that runs the server when installing as root
# ---------------------------------------------------------------------------

# --- Colors & Styling -------------------------------------------------------
# Disable colors when NO_COLOR is set, or when output is not a terminal
if [[ -z "${NO_COLOR:-}" ]] && [[ -t 1 ]]; then
  RED='\033[0;31m'
  GREEN='\033[0;32m'
  BLUE='\033[0;34m'
  YELLOW='\033[1;33m'
  BOLD='\033[1m'
  DIM='\033[2m'
  NC='\033[0m'
else
  RED='' GREEN='' BLUE='' YELLOW='' BOLD='' DIM='' NC=''
fi

info()    { echo -e "${BLUE}${BOLD}${1}${NC}"; }
success() { echo -e "${GREEN}✔ ${1}${NC}"; }
warn()    { echo -e "${YELLOW}⚠ ${1}${NC}"; }
error()   { echo -e "${RED}✖ ${1}${NC}" >&2; exit 1; }
step()    { echo -e "\n${BLUE}${BOLD}${1}${NC}"; }

SERVER_MODE=false
SERVER_TAILSCALE=false
SERVER_OPTION=""
SERVER_URL="${RUSHDINO_PUBLIC_URL:-}"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --server) SERVER_MODE=true ;;
    # The default since the remote port; still accepted so older instructions keep working.
    --no-tailscale) SERVER_TAILSCALE=false; SERVER_OPTION="$1" ;;
    --tailscale) SERVER_TAILSCALE=true; SERVER_OPTION="$1" ;;
    --url)
      [[ $# -ge 2 ]] || error "--url needs an address, such as --url https://rushdino.example.com:28843"
      SERVER_URL="$2"; SERVER_OPTION="$1"; shift ;;
    --url=*) SERVER_URL="${1#--url=}"; SERVER_OPTION="--url" ;;
    -h|--help)
      sed -n '/^# RushDino Installer/,/^# ----/p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//' \
        || echo "Usage: install.sh [--server [--url https://host:28843 | --tailscale]]"
      exit 0
      ;;
    *) error "Unknown option: $1 (expected --server, --url, --tailscale)" ;;
  esac
  shift
done
if [[ -n "$SERVER_OPTION" && "$SERVER_MODE" == "false" ]]; then
  error "${SERVER_OPTION} only applies to --server installs."
fi
SERVER_URL="${SERVER_URL%/}"
if [[ -n "$SERVER_URL" ]]; then
  [[ "$SERVER_TAILSCALE" == "false" ]] \
    || error "--url is the remote port's address; with --tailscale the tailnet name is the address."
  [[ "$SERVER_URL" == https://* ]] \
    || error "--url must start with https://, such as https://rushdino.example.com:28843"
fi

echo -e "${BLUE}${BOLD}🦕 Installing RushDino${NC}"
echo -e "${DIM}========================================${NC}"

# ---------------------------------------------------------------------------
# Step 1: System Check
# ---------------------------------------------------------------------------
step "Step 1: System Check..."

REPO_OWNER="kienhaminh"
REPO_NAME="rush_dino"
API_BASE="https://api.github.com/repos/${REPO_OWNER}/${REPO_NAME}"


# Resolves the latest stable, published release tag and its download URL.
resolve_release() {
  RELEASE_TAG=""
  if command -v curl >/dev/null 2>&1; then
    RELEASE_TAG="$(curl -fsSL "${API_BASE}/releases/latest" 2>/dev/null | grep '"tag_name"' | head -1 | cut -d'"' -f4 || true)"
  elif command -v wget >/dev/null 2>&1; then
    RELEASE_TAG="$(wget -qO- "${API_BASE}/releases/latest" 2>/dev/null | grep '"tag_name"' | head -1 | cut -d'"' -f4 || true)"
  fi
  [[ -n "$RELEASE_TAG" ]] || error "Could not determine the latest release tag from GitHub. Check your internet connection."
  info "  Resolved release: ${RELEASE_TAG}"
  BASE_URL="https://github.com/${REPO_OWNER}/${REPO_NAME}/releases/download/${RELEASE_TAG}"
}

os="$(uname -s 2>/dev/null || echo "unknown")"
arch="$(uname -m 2>/dev/null || echo "unknown")"

case "$os" in
  Linux)  os_name="linux" ;;
  Darwin) os_name="macos" ;;
  *) error "Unsupported OS: $os. Only Linux and macOS are supported." ;;
esac

case "$arch" in
  x86_64)          arch_name="x86_64" ;;
  aarch64 | arm64) arch_name="aarch64" ;;
  *) error "Unsupported architecture: $arch. Only x86_64 and aarch64 are supported." ;;
esac

success "Detected OS: ${os} (${arch})"
if [[ "$SERVER_MODE" == "true" && "$os_name" != "linux" ]]; then
  error "--server sets up a Linux VPS. On macOS, run this installer without --server, then run rushdino init and rushdino start."
fi

# ---------------------------------------------------------------------------
# Step 2: Determine install mode
# ---------------------------------------------------------------------------
step "Step 2: Determining Install Mode..."

# Resolve repo root relative to this script (handles both direct and piped execution)
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-./install.sh}")" 2>/dev/null && pwd || pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." 2>/dev/null && pwd || pwd)"

source_available=false
if [[ -f "${REPO_ROOT}/Cargo.toml" ]]; then
  source_available=true
fi

build_from_source=false
local_binary="${RUSHDINO_BINARY:-}"
if [[ -n "$local_binary" ]]; then
  [[ -f "$local_binary" ]] || error "RUSHDINO_BINARY=${local_binary} is not a file."
elif [[ "${RUSHDINO_BUILD_FROM_SOURCE:-0}" == "1" ]]; then
  [[ "$source_available" == "true" ]] \
    || error "RUSHDINO_BUILD_FROM_SOURCE=1 set but source tree not found at ${REPO_ROOT}"
  build_from_source=true
elif [[ "${RUSHDINO_BINARY_INSTALL:-0}" != "1" ]] && [[ "$source_available" == "true" ]]; then
  build_from_source=true
fi

if [[ -n "$local_binary" ]]; then
  success "Mode: install the binary at ${local_binary}"
elif [[ "$build_from_source" == "true" ]]; then
  success "Mode: build from source  (repo: ${REPO_ROOT})"
else
  success "Mode: download pre-built binary"
fi

# ---------------------------------------------------------------------------
# Download helper (used in binary mode and for rustup)
# ---------------------------------------------------------------------------
download() {
  local src="$1" dst="$2" silent="${3:-false}"
  if command -v curl >/dev/null 2>&1; then
    if [[ "$silent" == "true" ]]; then
      curl -fsSL "$src" -o "$dst"
    else
      curl -# -fL "$src" -o "$dst"
    fi
  elif command -v wget >/dev/null 2>&1; then
    if [[ "$silent" == "true" ]]; then
      wget -q "$src" -O "$dst"
    else
      wget --show-progress "$src" -O "$dst"
    fi
  else
    error "Neither 'curl' nor 'wget' is available. Please install one and retry."
  fi
}

verify_checksum() {
  local binary="$1" checksum_file="$2" expected_name="$3"
  local expected filename extra actual
  IFS=' ' read -r expected filename extra < "$checksum_file" \
    || error "Checksum file is empty or malformed: ${checksum_file}"
  filename="${filename#\*}"
  [[ "$expected" =~ ^[[:xdigit:]]{64}$ ]] \
    || error "Checksum file does not contain a SHA-256 digest."
  [[ "$filename" == "$expected_name" && -z "${extra:-}" ]] \
    || error "Checksum filename does not match the exact release asset ${expected_name}."

  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$binary" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$binary" | awk '{print $1}')"
  else
    error "No SHA-256 tool found (sha256sum / shasum); refusing to install an unverified binary."
  fi
  expected="$(printf '%s' "$expected" | awk '{print tolower($1)}')"
  actual="$(printf '%s' "$actual" | awk '{print tolower($1)}')"
  [[ "$actual" == "$expected" ]] \
    || error "Checksum mismatch! The downloaded binary may be corrupted."
  success "Checksum verified successfully!"
}

# ---------------------------------------------------------------------------
# System dependency installer for source builds
#
# Installs pkg-config and a C compiler using the detected package manager.
# ---------------------------------------------------------------------------
ensure_system_deps() {
  local missing=()

  # Detect package manager
  local pm=""
  if   command -v apt-get >/dev/null 2>&1; then pm="apt"
  elif command -v dnf     >/dev/null 2>&1; then pm="dnf"
  elif command -v yum     >/dev/null 2>&1; then pm="yum"
  elif command -v apk     >/dev/null 2>&1; then pm="apk"
  elif command -v pkg     >/dev/null 2>&1; then pm="pkg"
  elif command -v brew    >/dev/null 2>&1; then pm="brew"
  fi

  # --- Check: C compiler (cc / gcc) ---
  if ! command -v cc >/dev/null 2>&1 && ! command -v gcc >/dev/null 2>&1; then
    case "$pm" in
      apt)  missing+=("build-essential") ;;
      dnf|yum) missing+=("gcc") ;;
      apk)  missing+=("build-base") ;;
      pkg)  missing+=("gcc") ;;
      brew) missing+=("gcc") ;;
      *)    warn "C compiler (cc/gcc) not found. Install it manually if the build fails." ;;
    esac
  fi

  # --- Check: pkg-config ---
  if ! command -v pkg-config >/dev/null 2>&1; then
    case "$pm" in
      apt)     missing+=("pkg-config") ;;
      dnf|yum) missing+=("pkg-config") ;;
      apk)     missing+=("pkgconfig") ;;
      pkg)     missing+=("pkg-config") ;;
      brew)    missing+=("pkgconf") ;;
      *)       error "pkg-config not found and no known package manager detected.\n  Install pkg-config manually and retry." ;;
    esac
  fi

  # Nothing to do
  if [[ ${#missing[@]} -eq 0 ]]; then
    success "System dependencies satisfied (pkg-config, C compiler)."
    return
  fi

  warn "Missing system packages: ${missing[*]}"
  info "  Installing via ${pm}..."

  # Use sudo for system package managers; brew runs as the current user
  local sudo_cmd=""
  if [[ "$pm" != "brew" ]] && command -v sudo >/dev/null 2>&1; then
    sudo_cmd="sudo"
  fi

  case "$pm" in
    apt)
      $sudo_cmd apt-get update -qq
      $sudo_cmd apt-get install -y "${missing[@]}"
      ;;
    dnf)  $sudo_cmd dnf  install -y "${missing[@]}" ;;
    yum)  $sudo_cmd yum  install -y "${missing[@]}" ;;
    apk)  $sudo_cmd apk  add --no-cache "${missing[@]}" ;;
    pkg)  $sudo_cmd pkg  install -y "${missing[@]}" ;;
    brew) brew install "${missing[@]}" ;;
    *)
      error "Cannot install dependencies: no supported package manager found.\n  Install manually: pkg-config + C compiler, then retry."
      ;;
  esac

  success "System dependencies installed."
}

# ---------------------------------------------------------------------------
# Step 3: Tool checks
# ---------------------------------------------------------------------------
step "Step 3: Checking Required Tools..."

if [[ "$build_from_source" == "true" ]]; then
  # --- System dependencies (pkg-config, C compiler) ---
  ensure_system_deps

  # --- Rust toolchain check (auto-install via rustup if missing) ---
  if command -v cargo >/dev/null 2>&1; then
    success "Rust toolchain found: $(cargo --version)"
  else
    warn "Rust toolchain (cargo) not found. Installing via rustup..."
    if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
      error "curl or wget is required to install rustup. Please install one first."
    fi
    if command -v curl >/dev/null 2>&1; then
      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --no-modify-path
    else
      wget -qO- https://sh.rustup.rs \
        | sh -s -- -y --no-modify-path
    fi
    # Make cargo available in the current shell session
    # shellcheck source=/dev/null
    source "${HOME}/.cargo/env" 2>/dev/null \
      || export PATH="${HOME}/.cargo/bin:${PATH}"
    command -v cargo >/dev/null 2>&1 \
      || error "rustup installation completed but cargo is still not found. Open a new shell and retry."
    success "Rust toolchain installed: $(cargo --version)"
  fi

else
  # Binary mode only needs a download tool (already handled inside download())
  if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
    error "Neither 'curl' nor 'wget' is available. Please install one and retry."
  fi
  if command -v curl >/dev/null 2>&1; then
    success "Download tool: curl $(curl --version | head -1 | awk '{print $2}')"
  else
    success "Download tool: wget $(wget --version 2>&1 | head -1 | awk '{print $3}')"
  fi
fi

# ---------------------------------------------------------------------------
# Memory-aware Cargo build flags
#
# The workspace release profile uses lto=true + codegen-units=1, which is
# very RAM-intensive.  On low-memory machines the OOM killer will SIGKILL
# the compiler mid-build.  Detect available RAM and apply safe overrides:
#
#   < 2 GB  → lto=off, codegen-units=16, 1 parallel job   (minimal RAM)
#   < 4 GB  → lto=thin, codegen-units=4,  2 parallel jobs  (moderate RAM)
#   ≥ 4 GB  → use workspace defaults (full LTO, 1 codegen unit)
# ---------------------------------------------------------------------------
available_ram_mb() {
  if [[ "$os_name" == "linux" ]] && [[ -r /proc/meminfo ]]; then
    awk '/MemAvailable/ {print int($2/1024)}' /proc/meminfo
  elif [[ "$os_name" == "macos" ]]; then
    local page_size free_pages
    page_size=$(pagesize 2>/dev/null || echo 4096)
    free_pages=$(vm_stat 2>/dev/null | awk '/Pages free/ {gsub(/\./,"",$3); print $3}')
    echo $(( ${free_pages:-0} * page_size / 1024 / 1024 ))
  else
    echo 0
  fi
}

cargo_build_flags() {
  local ram
  ram="$(available_ram_mb)"

  if (( ram > 0 && ram < 2048 )); then
    warn "Low memory detected (~${ram} MB available). Using memory-safe build settings (LTO off, single job)." >&2
    export CARGO_BUILD_JOBS=1
    echo "--config profile.release.lto=false --config profile.release.codegen-units=16"
  elif (( ram > 0 && ram < 4096 )); then
    warn "Limited memory detected (~${ram} MB available). Using reduced LTO and 2 parallel jobs." >&2
    export CARGO_BUILD_JOBS=2
    echo "--config profile.release.lto=\"thin\" --config profile.release.codegen-units=4"
  else
    # Sufficient RAM — let workspace Cargo.toml settings take effect; print nothing
    true
  fi
}

# ---------------------------------------------------------------------------
# Step 4: Build (source mode) or Download (binary mode)
# ---------------------------------------------------------------------------
workdir="$(mktemp -d)"
trap 'rm -rf "$workdir"' EXIT

if [[ -n "$local_binary" ]]; then
  step "Step 4: Using Local Binary..."
  cp "$local_binary" "$workdir/rushdino"

elif [[ "$build_from_source" == "true" ]]; then
  # --- 4: Build Rust binary ---
  step "Step 4: Building Rust Binary..."
  # Evaluate memory-aware flags before invoking cargo
  # shellcheck disable=SC2046
  extra_flags="$(cargo_build_flags)"
  build_packages=(-p rushdino-cli)
  info "  Running cargo build --release ${build_packages[*]} ${extra_flags}..."
  # Word-split extra_flags intentionally so each --config flag is a separate arg
  # shellcheck disable=SC2086
  ( cd "${REPO_ROOT}" && cargo build --release "${build_packages[@]}" $extra_flags )
  success "Rust binary built successfully."

  binary_src="${REPO_ROOT}/target/release/rushdino"
  [[ -f "$binary_src" ]] \
    || error "Expected binary not found at ${binary_src}. The build may have failed."
  cp "$binary_src" "$workdir/rushdino"

else
  # --- 4: Download pre-built binary ---
  step "Step 4: Downloading Binary..."
  resolve_release

  artifact="rushdino-${os_name}-${arch_name}"
  url="${BASE_URL}/${artifact}"
  sha_url="${BASE_URL}/${artifact}.sha256"

  echo -e "📦 ${YELLOW}Fetching ${artifact}...${NC}"
  download "$url"     "$workdir/${artifact}"
  download "$sha_url" "$workdir/${artifact}.sha256" "true"

  # --- Verify checksum ---
  step "Step 4b: Verifying Checksum..."
  verify_checksum "$workdir/${artifact}" "$workdir/${artifact}.sha256" "$artifact"

  cp "$workdir/${artifact}" "$workdir/rushdino"
fi

# ---------------------------------------------------------------------------
# Server setup helpers (--server, Linux)
#
# Installed as root, the server runs as the system user `rushdino`:
#   /var/lib/rushdino/home      its HOME (bots' CLI sign-ins, git config, SSH keys)
#   /var/lib/rushdino/runtime   RUSHDINO_HOME (database, credentials, configuration)
#   ~/.local/bin/rushdino       the binary, where automatic updates replace it
#   /usr/local/bin/rushdino     a root-owned wrapper that runs commands as that user
# The runtime home sits outside HOME so the Linux shell guard (Landlock), which cannot
# let a command add entries to a folder that holds private files, never stands in the
# way of tools that write to HOME.
# ---------------------------------------------------------------------------
RUSHDINO_PORT="${RUSHDINO_PORT:-28847}"
# The remote port's default (`[remote] port` in config.toml).
REMOTE_PORT=28843
SERVER_ROOT="/var/lib/rushdino"
service_runtime=""

# Runs a command as the service user, inside that user's systemd manager.
as_service_user() {
  local runtime_env=()
  [[ -n "$service_runtime" ]] && runtime_env=("RUSHDINO_HOME=${service_runtime}")
  if [[ "$service_user" == "$(id -un)" ]]; then
    env XDG_RUNTIME_DIR="/run/user/${service_uid}" "${runtime_env[@]}" "$@"
  else
    (cd / && runuser -u "$service_user" -- env \
      HOME="$service_home" USER="$service_user" LOGNAME="$service_user" \
      XDG_RUNTIME_DIR="/run/user/${service_uid}" \
      DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/${service_uid}/bus" \
      PATH="${install_dir}:/usr/local/bin:/usr/bin:/bin" \
      "${runtime_env[@]}" \
      "$@")
  fi
}

setup_service_user() {
  if [[ "$(id -u)" == "0" ]]; then
    root_cmd=()
    service_user="${RUSHDINO_SERVICE_USER:-rushdino}"
    if ! id "$service_user" >/dev/null 2>&1; then
      mkdir -p "$SERVER_ROOT"
      chmod 755 "$SERVER_ROOT"
      useradd --system --create-home --home-dir "${SERVER_ROOT}/home" \
        --shell /bin/bash "$service_user" \
        || error "Could not create the system user ${service_user}."
      success "Created system user ${service_user}: bots never run shells as root"
    else
      success "Service user: ${service_user}"
    fi
    service_home="$(getent passwd "$service_user" | cut -d: -f6)"
    if [[ "$service_home" == "${SERVER_ROOT}/home" ]]; then
      service_runtime="${SERVER_ROOT}/runtime"
      install -d -m 700 -o "$service_user" -g "$service_user" "$service_runtime"
    fi
  else
    command -v sudo >/dev/null 2>&1 \
      || error "--server needs root or sudo (for linger, the firewall and Tailscale)."
    root_cmd=(sudo)
    service_user="$(id -un)"
    service_home="$HOME"
    success "Service user: ${service_user} (you)"
  fi
  service_uid="$(id -u "$service_user")"
  [[ -n "$service_home" ]] || error "User ${service_user} has no home folder."
}

# The service user's login shell finds the binary and the runtime home; root gets a wrapper.
write_service_shims() {
  [[ "$(id -u)" == "0" && "$service_user" != "root" ]] || return 0
  local profile="${service_home}/.profile" line
  for line in "export PATH=\"\$HOME/.local/bin:\$PATH\"" \
              ${service_runtime:+"export RUSHDINO_HOME=\"${service_runtime}\""}; do
    grep -qxF "$line" "$profile" 2>/dev/null || echo "$line" >> "$profile"
  done
  chown "$service_user:$service_user" "$profile"
  local wrapper="/usr/local/bin/rushdino"
  if [[ -e "$wrapper" ]] && ! grep -q "Installed by install.sh --server" "$wrapper" 2>/dev/null; then
    warn "${wrapper} exists and is not the server wrapper; leaving it. Run commands with: sudo -u ${service_user} -i rushdino …"
    return 0
  fi
  cat > "${wrapper}.tmp.$$" <<WRAPPER
#!/bin/sh
# Installed by install.sh --server: runs RushDino commands as the ${service_user} user.
if [ "\$(id -un)" = "${service_user}" ]; then
  exec "${install_dir}/rushdino" "\$@"
fi
if [ "\$(id -u)" != "0" ]; then
  exec sudo "\$0" "\$@"
fi
exec runuser -u ${service_user} -- env \\
  HOME="${service_home}" USER="${service_user}" LOGNAME="${service_user}" \\
  XDG_RUNTIME_DIR="/run/user/${service_uid}" \\
  DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/${service_uid}/bus" \\
  ${service_runtime:+RUSHDINO_HOME="${service_runtime}"} \\
  "${install_dir}/rushdino" "\$@"
WRAPPER
  chmod 755 "${wrapper}.tmp.$$"
  mv -f "${wrapper}.tmp.$$" "$wrapper"
  success "rushdino on root's PATH runs as ${service_user}"
}

start_user_manager() {
  command -v systemctl >/dev/null 2>&1 || error "--server needs systemd."
  command -v loginctl >/dev/null 2>&1 || error "--server needs systemd-logind (loginctl)."
  # Linger keeps the user's systemd manager, and so the server, running at boot and after logout.
  "${root_cmd[@]}" loginctl enable-linger "$service_user" \
    || error "Could not enable linger for ${service_user}."
  for _ in $(seq 1 40); do
    [[ -S "/run/user/${service_uid}/bus" ]] && break
    sleep 0.25
  done
  [[ -S "/run/user/${service_uid}/bus" ]] \
    || error "The systemd user manager of ${service_user} did not start (no /run/user/${service_uid}/bus)."
  success "Linger on: the server starts at boot"
}

ensure_tailscale() {
  if ! command -v tailscale >/dev/null 2>&1; then
    info "  Installing Tailscale with its official script (https://tailscale.com/install.sh)..."
    curl -fsSL https://tailscale.com/install.sh | "${root_cmd[@]}" sh \
      || error "Tailscale did not install. Install it from https://tailscale.com/download and rerun."
  fi
  local state
  state="$(tailscale status --json 2>/dev/null \
    | sed -n 's/.*"BackendState"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  if [[ "$state" != "Running" ]]; then
    local up_args=(up "--hostname=${TS_HOSTNAME:-rushdino}")
    if [[ -n "${TS_AUTHKEY:-}" ]]; then
      up_args+=("--auth-key=${TS_AUTHKEY}" --timeout=120s)
    else
      info "  Log this machine into your tailnet: open the link Tailscale prints below."
    fi
    "${root_cmd[@]}" tailscale "${up_args[@]}" \
      || error "tailscale up failed. Check the auth key or the login, then rerun."
  fi
  # The service user runs `tailscale serve` itself (rushdino init --remote --tailnet).
  "${root_cmd[@]}" tailscale set --operator="$service_user" \
    || error "Could not let ${service_user} manage Tailscale Serve."
  success "Tailscale is up"
  info "  If Tailscale prints a link to enable Serve or HTTPS for your tailnet, open it once."
}

wait_healthy() {
  for _ in $(seq 1 60); do
    if curl -fsS "http://127.0.0.1:${RUSHDINO_PORT}/healthz" >/dev/null 2>&1; then
      success "Server is healthy"
      return
    fi
    sleep 0.5
  done
  error "The server did not answer on 127.0.0.1:${RUSHDINO_PORT}. See ${service_runtime:-${service_home}/.rushdino}/logs/rushdino.log"
}

# Opens the remote port in the host firewall when one is on (ufw or firewalld). A cloud
# provider's firewall (security group) is outside this machine and stays the operator's.
open_remote_port() {
  if command -v ufw >/dev/null 2>&1 && "${root_cmd[@]}" ufw status 2>/dev/null | grep -q "^Status: active"; then
    "${root_cmd[@]}" ufw allow "${REMOTE_PORT}/tcp" >/dev/null \
      && success "Opened TCP ${REMOTE_PORT} in ufw" \
      || warn "Could not open TCP ${REMOTE_PORT} in ufw; open it yourself."
  elif command -v firewall-cmd >/dev/null 2>&1 && "${root_cmd[@]}" firewall-cmd --state >/dev/null 2>&1; then
    { "${root_cmd[@]}" firewall-cmd --quiet --permanent --add-port="${REMOTE_PORT}/tcp" \
        && "${root_cmd[@]}" firewall-cmd --quiet --reload; } \
      && success "Opened TCP ${REMOTE_PORT} in firewalld" \
      || warn "Could not open TCP ${REMOTE_PORT} in firewalld; open it yourself."
  fi
}

wait_remote_port() {
  for _ in $(seq 1 20); do
    # Loopback, health only: the certificate is checked by the desktop's pin, not here.
    if curl -fsSk --max-time 3 "https://127.0.0.1:${REMOTE_PORT}/healthz" >/dev/null 2>&1; then
      success "Remote port answers on TCP ${REMOTE_PORT}"
      return
    fi
    sleep 0.5
  done
  warn "The remote port did not answer on 127.0.0.1:${REMOTE_PORT}. See ${service_runtime:-${service_home}/.rushdino}/logs/rushdino.log"
}

tailnet_name() {
  tailscale status --json --peers=false 2>/dev/null \
    | sed -n 's/.*"DNSName"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1 | sed 's/\.$//'
}

# ---------------------------------------------------------------------------
# Step 5: Install
# ---------------------------------------------------------------------------
step "Step 5: Installing..."

chmod +x "$workdir/rushdino"

install_dir="${RUSHDINO_INSTALL_DIR:-}"
use_sudo=false

if [[ "$SERVER_MODE" == "true" && "$(id -u)" == "0" ]]; then
  # The service user owns its binary, so automatic updates can replace it.
  setup_service_user
  install_dir="${service_home}/.local/bin"
  install -d -o "$service_user" -g "$service_user" "${service_home}/.local" "$install_dir"
fi

if [[ -z "$install_dir" ]]; then
  if [[ -w "/usr/local/bin" ]]; then
    install_dir="/usr/local/bin"
  else
    install_dir="${HOME}/.local/bin"
  fi
fi

if [[ ! -d "$install_dir" ]]; then
  mkdir -p "$install_dir" 2>/dev/null \
    || { use_sudo=true; sudo mkdir -p "$install_dir"; }
fi

if [[ "${RUSHDINO_INSTALL_DIR:-}" != "" ]] && [[ ! -w "$install_dir" ]] && command -v sudo >/dev/null 2>&1; then
  use_sudo=true
fi

install_file_atomic() {
  local source="$1" destination="$2" temporary
  temporary="${destination}.tmp.$$"
  if [[ "$use_sudo" == "true" ]]; then
    sudo cp "$source" "$temporary"
    sudo chmod +x "$temporary"
    sudo mv -f "$temporary" "$destination"
  else
    cp "$source" "$temporary"
    chmod +x "$temporary"
    mv -f "$temporary" "$destination"
  fi
}

install_file_atomic "$workdir/rushdino" "$install_dir/rushdino"
if [[ "$SERVER_MODE" == "true" && "$(id -u)" == "0" ]]; then
  chown "$service_user:$service_user" "$install_dir/rushdino"
fi

# ---------------------------------------------------------------------------
# Step 6: PATH check
# ---------------------------------------------------------------------------
if [[ "$SERVER_MODE" == "true" && "$(id -u)" == "0" ]]; then
  : # root runs the wrapper in /usr/local/bin (written below)
elif [[ ":${PATH}:" != *":${install_dir}:"* ]]; then
  warn "${install_dir} is not in your PATH."

  shell_profile=""
  case "${SHELL:-}" in
    */zsh)  shell_profile="${HOME}/.zshrc" ;;
    */bash) shell_profile="${HOME}/.bashrc" ;;
    */fish) shell_profile="${HOME}/.config/fish/config.fish" ;;
  esac

  if [[ -n "$shell_profile" ]]; then
    export_line="export PATH=\"${install_dir}:\$PATH\""
    if ! grep -qF "$export_line" "$shell_profile" 2>/dev/null; then
      echo ""                                          >> "$shell_profile"
      echo "# Added by RushDino installer"            >> "$shell_profile"
      echo "$export_line"                             >> "$shell_profile"
      warn "Added ${install_dir} to PATH in ${shell_profile}."
      warn "Restart your shell or run: source ${shell_profile}"
    fi
  else
    warn "Add the following line to your shell profile manually:"
    echo "  export PATH=\"${install_dir}:\$PATH\""
  fi
fi

if [[ "$SERVER_MODE" == "true" ]]; then
  step "Step 6: Setting Up the Server..."
  [[ -n "${service_user:-}" ]] || setup_service_user
  write_service_shims
  start_user_manager
  # A server this script set up with Tailscale before the remote port keeps it on a rerun.
  if [[ -z "$SERVER_OPTION" ]] && command -v tailscale >/dev/null 2>&1 \
    && "${root_cmd[@]}" tailscale serve status 2>/dev/null | grep -q "127.0.0.1:${RUSHDINO_PORT}"; then
    SERVER_TAILSCALE=true
    info "  Tailscale Serve already publishes this server: keeping Tailscale (--no-tailscale opens the remote port instead)."
  fi
  if [[ "$SERVER_TAILSCALE" == "true" ]]; then
    ensure_tailscale
    init_args=(--remote --tailnet)
  else
    init_args=(--remote)
    [[ -n "$SERVER_URL" ]] && init_args+=(--url "$SERVER_URL")
    open_remote_port
  fi
  as_service_user "${install_dir}/rushdino" init "${init_args[@]}" \
    || error "rushdino init failed (see above)."
  as_service_user "${install_dir}/rushdino" start || error "rushdino start failed (see above)."
  wait_healthy
  [[ "$SERVER_TAILSCALE" == "true" ]] || wait_remote_port

  echo -e "\n${DIM}========================================${NC}"
  echo -e "🚀 ${GREEN}${BOLD}RushDino server is running!${NC}"
  url_args=()
  if [[ "$SERVER_TAILSCALE" == "true" ]]; then
    name="$(tailnet_name)"
    [[ -n "$name" ]] && url_args=(--url "https://${name}")
  fi
  # A one-time code the desktop pastes; the terminal never shows the operator secret. Without
  # Tailscale it also carries the remote port's address and its certificate's pin.
  connect_json="$(as_service_user "${install_dir}/rushdino" connect-code "${url_args[@]}" --json 2>/dev/null || true)"
  connect_code="$(sed -n 's/.*"code":"\([^"]*\)".*/\1/p' <<<"$connect_json")"
  address="$(sed -n 's/.*"url":"\([^"]*\)".*/\1/p' <<<"$connect_json")"
  if [[ "$SERVER_TAILSCALE" == "true" ]]; then
    echo -e "🌐 Address: ${BLUE}https://${name:-<this machine>.<tailnet>.ts.net}${NC}"
    echo -e "\n${BOLD}Connect RushDino Desktop${NC} (on a computer in the same tailnet):"
  else
    echo -e "🌐 Address: ${BLUE}${address:-https://<this machine>:${REMOTE_PORT}}${NC}"
    echo -e "\n${BOLD}Connect RushDino Desktop${NC} (from any computer that reaches TCP ${REMOTE_PORT} here):"
  fi
  if [[ -n "$connect_code" ]]; then
    echo -e "  Add server, then paste this one-time code (valid 15 minutes):"
    echo -e "\n    ${YELLOW}${BOLD}${connect_code}${NC}\n"
    echo -e "  Another desktop later: ${YELLOW}rushdino connect-code${NC}"
  elif [[ "$SERVER_TAILSCALE" == "true" ]]; then
    echo -e "  Add this address in the app; it shows a code to approve here:"
    echo -e "  ${YELLOW}rushdino pair approve <CODE>${NC}"
  else
    echo -e "  Make a code with ${YELLOW}rushdino connect-code${NC}, then paste it in Add server."
  fi
  if [[ "$SERVER_TAILSCALE" == "false" ]]; then
    if [[ -z "$SERVER_URL" ]]; then
      echo -e "  ${DIM}If other computers reach this server at another address (NAT, a domain name),"
      echo -e "  rerun with --url https://<that address>:${REMOTE_PORT}, or pass the same --url to rushdino connect-code.${NC}"
    fi
    echo -e "  ${DIM}A cloud firewall (security group) must allow TCP ${REMOTE_PORT} too.${NC}"
  fi
  echo -e "\n${BOLD}Next:${NC} connect a model provider from the desktop app (or ${YELLOW}rushdino configure${NC})."
  exit 0
fi

# ---------------------------------------------------------------------------
# Done
# ---------------------------------------------------------------------------
echo -e "\n${DIM}========================================${NC}"
echo -e "🚀 ${GREEN}${BOLD}RushDino successfully installed!${NC}"
echo -e "📂 Location: ${BLUE}${install_dir}/rushdino${NC}"
echo -e "\n${BOLD}Next steps:${NC}"
echo -e "  Run ${YELLOW}rushdino init${NC} to configure your setup."
