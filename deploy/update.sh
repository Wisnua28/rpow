#!/usr/bin/env bash
#
# In-place update: git pull, cargo build --release, systemctl restart.
# Idempotent and safe to run from cron / CI / a human hand.

set -euo pipefail

INSTALL_DIR="${RPOW_INSTALL_DIR:-/opt/rpow-miner}"
SERVICE_USER="${RPOW_SERVICE_USER:-rpow}"
SERVICE_NAME="rpow-miner"
BRANCH="${RPOW_BRANCH:-main}"

log() { printf '\033[1;32m[rpow]\033[0m %s\n' "$*"; }
die() { printf '\033[1;31m[rpow]\033[0m %s\n' "$*" >&2; exit 1; }

if [[ $EUID -ne 0 ]]; then
  die "please run as root (sudo $0)"
fi

[[ -d "$INSTALL_DIR/.git" ]] || die "$INSTALL_DIR is not a git checkout; run install.sh first"

log "fetching latest on branch: $BRANCH"
git -C "$INSTALL_DIR" fetch origin "$BRANCH"
BEFORE="$(git -C "$INSTALL_DIR" rev-parse HEAD)"
git -C "$INSTALL_DIR" checkout "$BRANCH"
git -C "$INSTALL_DIR" reset --hard "origin/$BRANCH"
AFTER="$(git -C "$INSTALL_DIR" rev-parse HEAD)"

if [[ "$BEFORE" == "$AFTER" ]]; then
  log "already up to date at $AFTER; nothing to do"
  exit 0
fi

log "updating $BEFORE → $AFTER; rebuilding"
chown -R "$SERVICE_USER:$SERVICE_USER" "$INSTALL_DIR"

# Prefer the service user's cargo; fall back to system cargo.
CARGO_BIN="/home/$SERVICE_USER/.cargo/bin/cargo"
if [[ ! -x "$CARGO_BIN" ]]; then
  CARGO_BIN="$(command -v cargo || true)"
fi
[[ -x "$CARGO_BIN" ]] || die "cargo not found; re-run deploy/install.sh"

sudo -u "$SERVICE_USER" \
  env HOME="/home/$SERVICE_USER" CARGO_HOME="/home/$SERVICE_USER/.cargo" RUSTUP_HOME="/home/$SERVICE_USER/.rustup" \
  bash -c "cd '$INSTALL_DIR' && '$CARGO_BIN' build --release --locked || '$CARGO_BIN' build --release"

# Update the systemd unit too, in case it changed.
install -m 0644 "$INSTALL_DIR/deploy/rpow-miner.service" "/etc/systemd/system/$SERVICE_NAME.service"
systemctl daemon-reload

log "restarting $SERVICE_NAME"
systemctl restart "$SERVICE_NAME"
sleep 1
systemctl --no-pager --full status "$SERVICE_NAME" | head -10 || true
log "update complete"
