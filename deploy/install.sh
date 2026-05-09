#!/usr/bin/env bash
#
# One-shot installer for rpow-miner on Ubuntu 22.04 (and derivatives).
#
# Does:
#   * Installs build tools, git, curl, pkg-config, ca-certificates.
#   * Installs rustup + stable Rust (only if missing).
#   * Creates an unprivileged `rpow` system user.
#   * Clones the repo into /opt/rpow-miner (or pulls if already present).
#   * Builds the release binary.
#   * Installs and enables the systemd service.
#   * Creates /opt/rpow-miner/.env from .env.example if missing.
#
# Usage:
#   sudo bash deploy/install.sh
#   # or:
#   curl -fsSL https://raw.githubusercontent.com/Wisnua28/rpow/main/deploy/install.sh | sudo bash

set -euo pipefail

REPO_URL="${RPOW_REPO_URL:-https://github.com/Wisnua28/rpow.git}"
BRANCH="${RPOW_BRANCH:-main}"
INSTALL_DIR="${RPOW_INSTALL_DIR:-/opt/rpow-miner}"
SERVICE_USER="${RPOW_SERVICE_USER:-rpow}"
SERVICE_NAME="rpow-miner"

log() { printf '\033[1;32m[rpow]\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m[rpow]\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31m[rpow]\033[0m %s\n' "$*" >&2; exit 1; }

if [[ $EUID -ne 0 ]]; then
  die "please run as root (sudo bash $0)"
fi

if ! command -v apt-get >/dev/null 2>&1; then
  warn "this script is tuned for Debian/Ubuntu; please install build-essential, git, curl, pkg-config manually if apt is unavailable"
fi

# -----------------------------------------------------------------------------
# 1. System packages
# -----------------------------------------------------------------------------
if command -v apt-get >/dev/null 2>&1; then
  log "installing system packages"
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -y
  apt-get install -y --no-install-recommends \
    build-essential \
    pkg-config \
    ca-certificates \
    curl \
    git
fi

# -----------------------------------------------------------------------------
# 2. Service user
# -----------------------------------------------------------------------------
if ! id -u "$SERVICE_USER" >/dev/null 2>&1; then
  log "creating service user: $SERVICE_USER"
  useradd --system --home-dir "$INSTALL_DIR" --shell /usr/sbin/nologin "$SERVICE_USER"
fi

# -----------------------------------------------------------------------------
# 3. Repository
# -----------------------------------------------------------------------------
mkdir -p "$(dirname "$INSTALL_DIR")"
if [[ -d "$INSTALL_DIR/.git" ]]; then
  log "repo already exists at $INSTALL_DIR, pulling"
  git -C "$INSTALL_DIR" fetch origin "$BRANCH"
  git -C "$INSTALL_DIR" checkout "$BRANCH"
  git -C "$INSTALL_DIR" reset --hard "origin/$BRANCH"
else
  log "cloning $REPO_URL into $INSTALL_DIR"
  git clone --branch "$BRANCH" --depth 1 "$REPO_URL" "$INSTALL_DIR"
fi
chown -R "$SERVICE_USER:$SERVICE_USER" "$INSTALL_DIR"

# -----------------------------------------------------------------------------
# 4. Rust toolchain (install only if cargo is missing for the service user)
# -----------------------------------------------------------------------------
CARGO_HOME_USER="/home/$SERVICE_USER/.cargo"
if [[ ! -x "$CARGO_HOME_USER/bin/cargo" ]] && ! command -v cargo >/dev/null 2>&1; then
  log "installing Rust toolchain via rustup (stable)"
  # Install into the service user's home so no PATH edits are needed at runtime.
  mkdir -p "/home/$SERVICE_USER"
  chown "$SERVICE_USER:$SERVICE_USER" "/home/$SERVICE_USER"
  sudo -u "$SERVICE_USER" \
    env HOME="/home/$SERVICE_USER" CARGO_HOME="/home/$SERVICE_USER/.cargo" RUSTUP_HOME="/home/$SERVICE_USER/.rustup" \
    bash -c 'curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable'
fi

if [[ -x "$CARGO_HOME_USER/bin/cargo" ]]; then
  CARGO_BIN="$CARGO_HOME_USER/bin/cargo"
elif command -v cargo >/dev/null 2>&1; then
  CARGO_BIN="$(command -v cargo)"
else
  die "failed to locate cargo after install"
fi
log "using cargo at: $CARGO_BIN"

# -----------------------------------------------------------------------------
# 5. Build release binary
# -----------------------------------------------------------------------------
log "building release binary (may take 1-3 minutes on a small VPS)"
sudo -u "$SERVICE_USER" \
  env HOME="/home/$SERVICE_USER" CARGO_HOME="/home/$SERVICE_USER/.cargo" RUSTUP_HOME="/home/$SERVICE_USER/.rustup" \
  bash -c "cd '$INSTALL_DIR' && '$CARGO_BIN' build --release --locked || '$CARGO_BIN' build --release"

# -----------------------------------------------------------------------------
# 6. .env file
# -----------------------------------------------------------------------------
if [[ ! -f "$INSTALL_DIR/.env" ]]; then
  log "creating .env from .env.example"
  cp "$INSTALL_DIR/.env.example" "$INSTALL_DIR/.env"
  chown "$SERVICE_USER:$SERVICE_USER" "$INSTALL_DIR/.env"
  chmod 600 "$INSTALL_DIR/.env"
  warn ""
  warn "IMPORTANT: edit $INSTALL_DIR/.env and set RPOW_SESSION_COOKIE"
  warn "Then run: systemctl restart $SERVICE_NAME"
  warn ""
fi

# -----------------------------------------------------------------------------
# 7. systemd service
# -----------------------------------------------------------------------------
log "installing systemd unit"
install -m 0644 "$INSTALL_DIR/deploy/rpow-miner.service" "/etc/systemd/system/$SERVICE_NAME.service"
systemctl daemon-reload
systemctl enable "$SERVICE_NAME"

# Start now if the cookie has been set; otherwise just enable.
if grep -q '^RPOW_SESSION_COOKIE=.\+' "$INSTALL_DIR/.env"; then
  log "RPOW_SESSION_COOKIE is set; starting service"
  systemctl restart "$SERVICE_NAME"
  sleep 1
  systemctl --no-pager --full status "$SERVICE_NAME" | head -15 || true
else
  warn "RPOW_SESSION_COOKIE is empty; service is enabled but NOT started."
  warn "Edit $INSTALL_DIR/.env and run: systemctl start $SERVICE_NAME"
fi

log "done. Useful commands:"
cat <<EOF
  journalctl -u $SERVICE_NAME -f            # live logs
  systemctl restart $SERVICE_NAME           # apply .env changes
  systemctl status $SERVICE_NAME            # health
  $INSTALL_DIR/deploy/update.sh             # pull + rebuild + restart
EOF
