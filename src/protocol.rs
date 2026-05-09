//! rpow2 wire protocol types and the proof-of-work check.
//!
//! Reverse-engineered from the browser bundle at rpow2.com. The relevant
//! endpoints are:
//!
//! * `POST /challenge` → `ChallengeResponse { challenge_id, nonce_prefix, difficulty_bits }`
//! * `POST /mint` with `MintRequest { challenge_id, solution_nonce: "<decimal u64>" }`
//!   → `MintResponse { token: { id, ... }, ... }` (full shape is not needed).
//!
//! The miner must find a `nonce: u64` such that
//! `SHA-256(nonce_prefix_bytes || nonce.to_le_bytes())` has **at least
//! `difficulty_bits` trailing zero bits**, counted starting from the LSB of
//! the last digest byte. This is a direct port of the site's `miner.worker`
//! algorithm — same prefix encoding, same little-endian nonce layout, same
//! trailing-zero-bit rule.

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Clone)]
pub struct ChallengeResponse {
    pub challenge_id: String,
    pub nonce_prefix: String, // lowercase hex, variable length
    pub difficulty_bits: u32,
}

#[derive(Debug, Serialize)]
pub struct MintRequest<'a> {
    pub challenge_id: &'a str,
    /// The browser sends this as a decimal string (built via BigInt.toString()),
    /// so we do too — safer across JSON number-precision quirks and matches
    /// what the backend clearly expects.
    pub solution_nonce: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
pub struct MintResponse {
    #[serde(default)]
    pub token: Option<Token>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Token {
    #[serde(default)]
    pub id: Option<String>,
}

/// Counts trailing zero bits on a SHA-256 digest, matching the browser
/// miner's algorithm exactly:
///
/// ```js
/// function BA(A){
///   let g = 0;
///   for (let I = A.length - 1; I >= 0; I--) {
///     const E = A[I];
///     if (E === 0) { g += 8; continue; }
///     let c = 0; while (!(E & (1 << c))) c++;
///     return g + c;
///   }
///   return g;
/// }
/// ```
#[inline(always)]
pub fn trailing_zero_bits(digest: &[u8; 32]) -> u32 {
    let mut total: u32 = 0;
    for &b in digest.iter().rev() {
        if b == 0 {
            total += 8;
            continue;
        }
        total += b.trailing_zeros();
        return total;
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tz_matches_browser_algorithm() {
        // All-zero digest: 256 trailing zero bits.
        let z = [0u8; 32];
        assert_eq!(trailing_zero_bits(&z), 256);

        // Last byte 0b0000_0001 -> 0 trailing zero bits.
        let mut d = [0u8; 32];
        d[31] = 0b0000_0001;
        assert_eq!(trailing_zero_bits(&d), 0);

        // Last byte 0b0000_0010 -> 1 trailing zero bit.
        let mut d = [0u8; 32];
        d[31] = 0b0000_0010;
        assert_eq!(trailing_zero_bits(&d), 1);

        // Last byte zero, second-last 0b0000_1000 -> 8 + 3 = 11.
        let mut d = [0u8; 32];
        d[31] = 0;
        d[30] = 0b0000_1000;
        assert_eq!(trailing_zero_bits(&d), 11);
    }
}
