# rpow-miner

A production-ready, low-footprint CPU miner for [rpow2.com](https://rpow2.com/),
written in Rust. Designed for long-running unattended operation on a small
(1–2 vCPU / 2 GB RAM) Ubuntu 22.04 VPS.

> rpow2 is a tribute to Hal Finney's original RPOW. Each mined token is an
> authenticated `SHA-256` proof-of-work with a 21M fixed supply, claimable via
> the site's `/mint` endpoint once a valid nonce is found.

---

## Highlights

- **Pure-Rust SHA-256 hashing** (`sha2` with SIMD where available)
- **Async HTTP client** (`reqwest` + `rustls`, no OpenSSL dependency)
- **Configurable multithreaded nonce search** with disjoint stride partitioning
- **Reconnect / retry / exponential backoff** with jitter on every network op
- **Session-cookie authentication** — works with the site's real email+Turnstile login
- **Structured logging** (`tracing`) and per-interval **hashrate metrics**
- **Graceful shutdown** on SIGINT / SIGTERM
- **systemd service** with `Restart=always` for unattended operation
- **One-shot `deploy/install.sh`** that installs Rust, clones, builds, configures and enables the service
- **Small runtime memory** (< 30 MB RSS typical) and minimal dependency surface

---

## Architecture

```
                 +--------------------+
                 |    main.rs         |   tokio runtime, signal handling
                 +----------+---------+
                            |
               +------------v-------------+
               |       worker.rs          |   supervisor: challenge -> mine -> mint
               +--+----------+-------+----+
                  |          |       |
        +---------v--+  +----v---+ +-v--------+
        | client.rs  |  |miner.rs| |metrics.rs|
        | reqwest+   |  |SHA-256 | |hashrate  |
        | backoff    |  |thread  | |counter   |
        +------------+  |pool    | +----------+
                        +--------+
        +-----------+   +---------+  +---------+
        | config.rs |   | backoff |  |logging  |
        +-----------+   +---------+  +---------+
```

Modules:

| File | Purpose |
|---|---|
| `src/main.rs` | Entry point, signal handling, spawns supervisor |
| `src/config.rs` | Env-var loading, validation, defaults |
| `src/logging.rs` | `tracing` subscriber setup (stdout, level via env) |
| `src/metrics.rs` | Atomic hash counter + periodic hashrate printer |
| `src/backoff.rs` | Exponential backoff with jitter and max-cap |
| `src/protocol.rs` | Serde types and the trailing-zero-bit check |
| `src/client.rs` | `reqwest` wrapper, cookie auth, timeouts, retries |
| `src/miner.rs` | Multithreaded nonce search (SHA-256 hot loop) |
| `src/worker.rs` | Supervisor loop: challenge → mine → mint → repeat |

---

## Prerequisites

- Ubuntu 22.04 (or any recent Linux; macOS also builds)
- `build-essential`, `pkg-config`, `curl`, `git`
- Rust 1.75+ (installed automatically by `deploy/install.sh`)
- An **authenticated rpow2 session cookie** (see below)

### Getting your session cookie

rpow2 uses email-magic-link login protected by Cloudflare Turnstile. A headless
miner cannot complete that login on its own, but once you have logged in in a
browser, the miner can reuse your session cookie for as long as it is valid.

1. Open <https://rpow2.com/#/login> in a browser.
2. Log in with your email and complete the human-verification challenge.
3. Open DevTools → **Application → Cookies → `https://api.rpow2.com`**.
4. Copy the value of the session cookie (the name typically starts with
   `session` / `sid` — whichever cookie is set on `api.rpow2.com`).
5. Put it into `.env` as `RPOW_SESSION_COOKIE="name=value"` — you can include
   the full `Cookie:` header value if multiple cookies are set.

If the cookie expires, log in again and update `.env`; the service will pick
up the new value on next restart (`systemctl restart rpow-miner`).

---

## Quick start (local)

```bash
git clone https://github.com/Wisnua28/rpow.git
cd rpow
cp .env.example .env
# edit .env: set RPOW_SESSION_COOKIE, RPOW_WORKER_NAME, RPOW_THREADS
cargo build --release
./target/release/rpow-miner
```

---

## One-shot VPS install

```bash
curl -fsSL https://raw.githubusercontent.com/Wisnua28/rpow/main/deploy/install.sh | sudo bash
sudo nano /opt/rpow-miner/.env   # paste your RPOW_SESSION_COOKIE
sudo systemctl restart rpow-miner
sudo systemctl status rpow-miner
```

See [`docs/VPS.md`](docs/VPS.md) for the manual, step-by-step version and
[`docs/MONITORING.md`](docs/MONITORING.md) for log / metric inspection and
[`docs/TROUBLESHOOTING.md`](docs/TROUBLESHOOTING.md) for common issues.

---

## Configuration (environment variables)

See [`.env.example`](.env.example). The important ones:

| Variable | Default | Description |
|---|---|---|
| `RPOW_API_BASE` | `https://api.rpow2.com` | API base URL |
| `RPOW_SESSION_COOKIE` | *(required)* | Session cookie(s) copied from your browser |
| `RPOW_WORKER_NAME` | `rpow-miner` | Used in logs and the `User-Agent` |
| `RPOW_WALLET_ADDRESS` | *(empty)* | Free-text label (e.g. your Solana address for later bridging); logged only |
| `RPOW_THREADS` | `0` (auto = num CPUs) | Hashing threads |
| `RPOW_HTTP_TIMEOUT_SECS` | `20` | Per-HTTP-request timeout |
| `RPOW_METRICS_INTERVAL_SECS` | `30` | Hashrate log interval |
| `RPOW_BACKOFF_MIN_MS` | `500` | Initial backoff |
| `RPOW_BACKOFF_MAX_MS` | `60000` | Max backoff |
| `RUST_LOG` | `info,rpow_miner=info` | Log level filter |

---

## Running continuously

Three common approaches:

### systemd (recommended)

`deploy/install.sh` sets this up for you. Manually:

```bash
sudo cp deploy/rpow-miner.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now rpow-miner
journalctl -u rpow-miner -f
```

### tmux

```bash
tmux new -s rpow
./target/release/rpow-miner
# detach: Ctrl-b d     reattach: tmux attach -t rpow
```

### screen

```bash
screen -S rpow
./target/release/rpow-miner
# detach: Ctrl-a d     reattach: screen -r rpow
```

---

## Updating

```bash
sudo /opt/rpow-miner/deploy/update.sh
```

This pulls the latest commit, rebuilds in release mode, and restarts the
service with zero manual steps.

---

## License

MIT — see [`LICENSE`](LICENSE) if present, otherwise treat as MIT.
