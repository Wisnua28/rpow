//! Multithreaded SHA-256 nonce search.
//!
//! Each hashing thread gets a distinct `thread_id` and strides through the
//! nonce space by `thread_count` so ranges never overlap. The first thread to
//! find a digest with `>= difficulty_bits` trailing zero bits writes the
//! winning nonce into a shared slot and everyone exits.
//!
//! Design notes for a 1–2 vCPU VPS:
//! * We spawn OS threads (not tokio tasks) so the tokio reactor is free to
//!   service HTTP without preemption starvation.
//! * Each thread holds only a small stack-local buffer (`prefix_len + 8`
//!   bytes) and a reused `Sha256` instance — RSS impact is a few kB/thread.
//! * The hash counter is batched (every 1024 hashes) to keep atomic traffic
//!   negligible compared to the SHA-256 work.
//! * We check the shutdown / solution flags once per 4096 hashes to keep the
//!   hot loop branch-predictor friendly.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Instant;

use sha2::{Digest, Sha256};
use tracing::{debug, trace};

use crate::metrics::Metrics;
use crate::protocol::trailing_zero_bits;

pub struct Found {
    pub nonce: u64,
    pub elapsed_ms: u64,
    pub hashes: u64,
}

/// Run the search on `threads` OS threads. Returns `Some(Found)` on success,
/// `None` if cancelled via the `shutdown` flag.
pub fn search(
    prefix: Vec<u8>,
    difficulty_bits: u32,
    threads: usize,
    metrics: Arc<Metrics>,
    shutdown: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
) -> Option<Found> {
    let threads = threads.max(1);
    let start = Instant::now();

    let found_flag = Arc::new(AtomicBool::new(false));
    let found_nonce = Arc::new(AtomicU64::new(0));
    let total_hashes = Arc::new(AtomicU64::new(0));

    let mut handles = Vec::with_capacity(threads);

    for tid in 0..threads {
        let prefix = prefix.clone();
        let shutdown = shutdown.clone();
        let cancel = cancel.clone();
        let found_flag = found_flag.clone();
        let found_nonce = found_nonce.clone();
        let metrics = metrics.clone();
        let total_hashes = total_hashes.clone();
        let stride = threads as u64;

        let h = thread::Builder::new()
            .name(format!("rpow-hash-{tid}"))
            .stack_size(64 * 1024)
            .spawn(move || {
                hash_worker(
                    tid as u64,
                    stride,
                    &prefix,
                    difficulty_bits,
                    shutdown,
                    cancel,
                    found_flag,
                    found_nonce,
                    metrics,
                    total_hashes,
                );
            })
            .expect("spawn hash worker");
        handles.push(h);
    }

    for h in handles {
        let _ = h.join();
    }

    let hashes = total_hashes.load(Ordering::Relaxed);
    if found_flag.load(Ordering::Relaxed) {
        Some(Found {
            nonce: found_nonce.load(Ordering::Relaxed),
            elapsed_ms: start.elapsed().as_millis() as u64,
            hashes,
        })
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn hash_worker(
    tid: u64,
    stride: u64,
    prefix: &[u8],
    difficulty_bits: u32,
    shutdown: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    found_flag: Arc<AtomicBool>,
    found_nonce: Arc<AtomicU64>,
    metrics: Arc<Metrics>,
    total_hashes: Arc<AtomicU64>,
) {
    // Layout: [prefix bytes ... | 8 bytes LE nonce]
    let plen = prefix.len();
    let mut buf = Vec::with_capacity(plen + 8);
    buf.extend_from_slice(prefix);
    buf.extend_from_slice(&[0u8; 8]);

    let mut nonce: u64 = tid;
    let mut local_hashes: u64 = 0;

    // Two-level batching:
    //   * `local_hashes` flushed to the shared counter every 1024.
    //   * Shutdown / found flags checked every 4096.
    const BATCH_COUNTER: u64 = 1024;
    const BATCH_FLAGS: u64 = 4096;

    loop {
        // Encode nonce as 8 little-endian bytes at the tail of buf.
        let le = nonce.to_le_bytes();
        // Safe: we know buf has >= 8 trailing bytes.
        buf[plen..plen + 8].copy_from_slice(&le);

        // One-shot SHA-256. `Sha256::digest` is internally optimized and
        // allocates nothing on the heap for typical inputs.
        let digest = Sha256::digest(&buf);
        let digest: [u8; 32] = digest.into();

        if trailing_zero_bits(&digest) >= difficulty_bits {
            // Winner. Store nonce and signal everyone. Use compare_exchange to
            // ensure only the first finder wins (ties don't matter — any valid
            // nonce is accepted — but we want deterministic logging).
            if found_flag
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                found_nonce.store(nonce, Ordering::SeqCst);
                metrics.solution_found();
                trace!(tid, nonce, "solution found");
            }
            // Flush counter and exit.
            total_hashes.fetch_add(local_hashes + 1, Ordering::Relaxed);
            metrics.add_hashes(local_hashes + 1);
            return;
        }

        nonce = nonce.wrapping_add(stride);
        local_hashes += 1;

        if local_hashes % BATCH_COUNTER == 0 {
            metrics.add_hashes(BATCH_COUNTER);
            total_hashes.fetch_add(BATCH_COUNTER, Ordering::Relaxed);
        }
        if local_hashes % BATCH_FLAGS == 0
            && (shutdown.load(Ordering::Relaxed)
                || cancel.load(Ordering::Relaxed)
                || found_flag.load(Ordering::Relaxed))
        {
            debug!(tid, local_hashes, "hash worker exiting");
            // Flush the remainder.
            let rem = local_hashes % BATCH_COUNTER;
            if rem > 0 {
                metrics.add_hashes(rem);
                total_hashes.fetch_add(rem, Ordering::Relaxed);
            }
            return;
        }
    }
}
