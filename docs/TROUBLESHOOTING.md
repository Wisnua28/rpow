# Troubleshooting

## `session cookie is invalid or expired` on startup

The miner calls `GET /me` on startup with `Cookie: <RPOW_SESSION_COOKIE>`. If
the server returns 401/403, the cookie is missing, malformed, or expired.

Fix:

1. Open <https://rpow2.com/#/login> in a browser and log in.
2. DevTools → Application → Cookies → `https://api.rpow2.com`.
3. Copy the **value** of the session cookie (or the whole `Cookie:` header
   value if the site sets multiple cookies).
4. In `/opt/rpow-miner/.env`:
   ```env
   RPOW_SESSION_COOKIE="session=eyJhbGci...; csrf=abc123"
   ```
5. `sudo systemctl restart rpow-miner`

## `challenge failed: transport error` repeatedly

Usually DNS or outbound HTTPS is blocked. Test:

```bash
curl -sI https://api.rpow2.com/me | head -1
# Expect: HTTP/2 401 (or 200)
```

If `curl` hangs, check `ufw`, the VPS provider's firewall dashboard, and
`/etc/resolv.conf`. The miner only needs outbound TCP/443.

## `mint returned an error payload` with `STALE_CHALLENGE` / `INVALID_NONCE`

The challenge expired before the solution was submitted (or someone else
submitted it first in a hypothetical future multi-worker scenario). The
miner treats this as transient and immediately requests a new challenge.
If it happens constantly:

* Increase `RPOW_THREADS` to solve challenges faster.
* Check your clock skew: `timedatectl status`.

## High `http_errors` counter

Look at the last few warning-level log lines for the HTTP status and body.
Common cases:

| Symptom | Cause | Fix |
|---|---|---|
| `status=429` | Rate limited | Lower `RPOW_THREADS` or increase `RPOW_BACKOFF_MAX_MS` |
| `status=502/503/504` | Upstream outage | No action — backoff handles it |
| `status=401/403` | Cookie invalidated mid-run | Update cookie, restart |

## Service crashes and restarts in a loop

```bash
journalctl -u rpow-miner -p err --since '10m ago'
systemctl status rpow-miner
```

The unit uses `StartLimitBurst=20, StartLimitIntervalSec=600`. If the service
hits that, systemd will give up and mark it `failed`. Reset with:

```bash
sudo systemctl reset-failed rpow-miner
sudo systemctl restart rpow-miner
```

## Build failure: `linker cc not found` or similar

You're missing `build-essential`. Install it and rebuild:

```bash
sudo apt-get install -y build-essential pkg-config
sudo /opt/rpow-miner/deploy/update.sh
```

## Out of memory during build

The build uses ~1.5 GB peak. On a 1 GB VPS, add a temporary swapfile (see
[VPS.md §8](VPS.md)) or cross-compile and copy the binary over.

## `found` rate much lower than expected

Each `difficulty_bits` doubles the average work. Expected hashes to find a
solution at difficulty `d` is `2^d` on average. If `difficulty_bits=22` and
you get ~400 kH/s total, expect a solution roughly every 10s on average.
Long runs without solutions are still statistically normal — wait for the
distribution to average out.

## Verifying hashrate with a micro-benchmark

```bash
# Run 20s, print approximate hashrate.
RPOW_SESSION_COOKIE=stub \
RPOW_METRICS_INTERVAL_SECS=5 \
RUST_LOG=info \
timeout 20 /opt/rpow-miner/target/release/rpow-miner || true
```

The miner will exit with "unauthorized" after the `/me` check; that's
expected when you just want to verify it loads. For real hash-speed
measurement, run under a valid cookie and watch the `metrics` lines.
