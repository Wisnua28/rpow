# VPS deployment guide (Ubuntu 22.04)

This guide walks through a manual deployment. If you just want the automated
version, run `curl -fsSL https://raw.githubusercontent.com/Wisnua28/rpow/main/deploy/install.sh | sudo bash`.

## Target hardware

* **OS:** Ubuntu 22.04 LTS (also works on 24.04, Debian 12)
* **RAM:** 1 GB minimum, 2 GB recommended (build itself wants ~1.5 GB peak; if
  the VPS has only 1 GB, add a swapfile or cross-build elsewhere — see bottom)
* **vCPU:** 1 or 2 is plenty; the miner scales with `RPOW_THREADS`
* **Network:** outbound HTTPS to `api.rpow2.com` only

## 1. Basic hardening

```bash
sudo apt-get update
sudo apt-get -y dist-upgrade
sudo apt-get -y install ufw unattended-upgrades fail2ban
sudo ufw default deny incoming
sudo ufw default allow outgoing
sudo ufw allow OpenSSH
sudo ufw --force enable
sudo dpkg-reconfigure -plow unattended-upgrades
```

## 2. Install dependencies

```bash
sudo apt-get -y install build-essential pkg-config ca-certificates curl git
```

## 3. Create a dedicated user

```bash
sudo useradd --system --home-dir /opt/rpow-miner --shell /usr/sbin/nologin rpow
```

## 4. Clone and build

```bash
sudo mkdir -p /opt
sudo git clone --depth 1 https://github.com/Wisnua28/rpow.git /opt/rpow-miner
sudo chown -R rpow:rpow /opt/rpow-miner

# Install Rust into the service user's home (no sudoer PATH tricks needed).
sudo -u rpow bash -c 'curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable'
sudo -u rpow bash -lc 'cd /opt/rpow-miner && ~/.cargo/bin/cargo build --release'
```

## 5. Configure

```bash
sudo cp /opt/rpow-miner/.env.example /opt/rpow-miner/.env
sudo chown rpow:rpow /opt/rpow-miner/.env
sudo chmod 600 /opt/rpow-miner/.env
sudo nano /opt/rpow-miner/.env          # set RPOW_SESSION_COOKIE etc.
```

See the main [README](../README.md#getting-your-session-cookie) for how to
obtain the session cookie.

## 6. Install and start the systemd service

```bash
sudo cp /opt/rpow-miner/deploy/rpow-miner.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now rpow-miner
sudo systemctl status rpow-miner
sudo journalctl -u rpow-miner -f
```

## 7. Auto-start on reboot

`systemctl enable` already takes care of this. Verify with:

```bash
systemctl is-enabled rpow-miner     # expect: enabled
```

## 8. Memory / swap on 1 GB VPSes

If building on a 1 GB box OOM-kills rustc, add a temporary 1 GB swapfile:

```bash
sudo fallocate -l 1G /swapfile
sudo chmod 600 /swapfile
sudo mkswap /swapfile
sudo swapon /swapfile
echo '/swapfile none swap sw 0 0' | sudo tee -a /etc/fstab
```

You can remove the swap after the build is done — the running miner uses well
under 50 MB RSS.

## 9. Running in screen/tmux (instead of systemd)

Not recommended for long-term use, but useful for quick tests:

```bash
# tmux
tmux new -s rpow
cd /opt/rpow-miner
./target/release/rpow-miner
# detach: Ctrl-b d   -   reattach: tmux attach -t rpow

# screen
screen -S rpow
cd /opt/rpow-miner
./target/release/rpow-miner
# detach: Ctrl-a d   -   reattach: screen -r rpow
```

## 10. Cross-compile elsewhere (tiny VPS option)

If your VPS is too small to compile Rust, build on another machine and
`scp` only the binary:

```bash
# On a beefier machine:
rustup target add x86_64-unknown-linux-gnu
cargo build --release --target x86_64-unknown-linux-gnu
scp target/x86_64-unknown-linux-gnu/release/rpow-miner user@vps:/opt/rpow-miner/target/release/
```

For maximum portability use `musl`:

```bash
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
```

A musl build is fully static and runs on any x86_64 Linux without matching
glibc versions.
