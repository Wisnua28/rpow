# Monitoring & logging

## Live tail

```bash
journalctl -u rpow-miner -f              # follow
journalctl -u rpow-miner -n 200          # last 200 lines
journalctl -u rpow-miner --since '1h ago'
journalctl -u rpow-miner -p warning      # warnings and above
```

## What the miner logs

Every log line is single-line human-friendly with key=value fields:

```
INFO rpow-miner starting worker=rpow-miner api=https://api.rpow2.com threads=2 wallet=(account-based)
INFO session verified me=em***@example.com balance=12
INFO received challenge challenge_id=ab12... difficulty_bits=22 prefix_len=32
INFO solution found nonce=123456789 hashes=4100000 elapsed_ms=10430 hashrate_hps=393000 difficulty_bits=22
INFO token minted token_id=tok_...
INFO metrics hashrate_hps=412000.0 total_hashes=12345678 solutions=3 mints_ok=3 mints_err=0 challenges_ok=3 http_errors=0 uptime_s=300
```

## Key metrics to watch

| Field | What it means | Healthy value |
|---|---|---|
| `hashrate_hps` | Rolling hashrate since the last report | ~100k–800k H/s per vCPU on a modern cloud CPU |
| `mints_err` | Mint calls that returned an error payload or failed | 0 or very small |
| `http_errors` | Transport / 5xx / 429 counted | Small; spikes = backoff is in use |
| `challenges_ok` | Should equal `mints_ok + mints_err + (1 in-flight)` | Monotonically increasing |

## Resource usage

```bash
systemctl status rpow-miner                      # includes MemoryCurrent
ps -p "$(pgrep -x rpow-miner)" -o pid,rss,%cpu
top -p "$(pgrep -x rpow-miner)"
```

Expected RSS: 15–40 MB. Expected CPU: ~100% of `RPOW_THREADS` cores while
searching, near-zero while waiting for a challenge or minting.

## Optional: forward logs to files

systemd journal is usually enough, but if you want rotating files:

```bash
sudo mkdir -p /var/log/rpow-miner
sudo tee /etc/rsyslog.d/50-rpow-miner.conf >/dev/null <<'EOF'
if $programname == 'rpow-miner' then /var/log/rpow-miner/rpow-miner.log
& stop
EOF
sudo systemctl restart rsyslog
```

Combined with `/etc/logrotate.d/rpow-miner`:

```
/var/log/rpow-miner/*.log {
    weekly
    rotate 4
    compress
    missingok
    notifempty
    copytruncate
}
```

## Prometheus / external metrics

The miner does not ship a Prometheus endpoint out of the box to keep
dependencies minimal. A pragmatic approach is to parse `metrics` lines from
journald:

```bash
journalctl -u rpow-miner --since '5m ago' -o cat | \
    awk '/^metrics / { for (i=1;i<=NF;i++) if ($i ~ /^hashrate_hps=/) print $i }'
```

If you want native Prometheus support, open an issue — it's ~80 LoC behind a
feature flag.
