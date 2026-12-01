//! Shared types and in-memory directory logic for the XPilot HTTPS meta API.
//!
//! The Cloudflare Worker Durable Object persists the same records in SQLite;
//! this crate is the source of truth for JSON shape, upsert/expiry rules, and
//! classic program-port listing parsing, and is covered by unit tests that do
//! not need the Workers runtime.

mod listing;
mod registry;
mod types;

pub use listing::{parse_program_listing, ListingParseError};
pub use registry::{server_id, MemoryDirectory, DEFAULT_TTL_SECS};
pub use types::{
    BulkHeartbeat, DirectoryList, HeartbeatItem, HeartbeatRequest, HeartbeatServer, ServerRecord,
    Transports, MAX_BULK_SERVERS,
};

/// Constant-time equality for bearer tokens of equal length.
///
/// If the lengths differ the comparison still walks the longer side's bytes
/// against themselves so the time cost does not leak the configured token
/// length quite as directly as an early return would.
pub fn token_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut acc = 0u8;
    let n = ab.len().max(bb.len());
    for i in 0..n {
        let x = ab.get(i).copied().unwrap_or(0);
        let y = bb.get(i).copied().unwrap_or(0);
        acc |= x ^ y;
    }
    acc == 0 && ab.len() == bb.len()
}

/// RFC 3339 / ISO-8601 UTC timestamp with a trailing `Z`, millisecond precision
/// dropped so listings stay stable and easy to read.
pub fn rfc3339_secs(unix_ms: i64) -> String {
    let secs = unix_ms.div_euclid(1000);
    let (sign, abs) = if secs >= 0 {
        ('+', secs as u64)
    } else {
        ('-', secs.unsigned_abs())
    };
    // Days since Unix epoch, then civil date (Howard Hinnant algorithm).
    let z = (abs / 86_400) as i64;
    let rem = abs % 86_400;
    let days = if sign == '+' {
        z
    } else {
        -z - if rem == 0 { 0 } else { 1 }
    };
    let tod = if sign == '+' {
        rem
    } else if rem == 0 {
        0
    } else {
        86_400 - rem
    };
    let (y, m, d) = civil_from_days(days);
    let hour = tod / 3600;
    let min = (tod % 3600) / 60;
    let sec = tod % 60;
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

pub fn parse_bearer(authorization: Option<&str>) -> Option<&str> {
    let raw = authorization?.trim();
    let (scheme, rest) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

pub fn parse_ttl_secs(raw: Option<&str>) -> u64 {
    raw.and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n > 0 && *n <= 86_400)
        .unwrap_or(DEFAULT_TTL_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_compare_accepts_equal() {
        assert!(token_eq("abc", "abc"));
        assert!(token_eq("", ""));
        assert!(!token_eq("abc", "abd"));
        assert!(!token_eq("abc", "ab"));
        assert!(!token_eq("abc", "abcd"));
    }

    #[test]
    fn bearer_header() {
        assert_eq!(parse_bearer(Some("Bearer secret")), Some("secret"));
        assert_eq!(parse_bearer(Some("bearer  secret  ")), Some("secret"));
        assert_eq!(parse_bearer(Some("Basic secret")), None);
        assert_eq!(parse_bearer(None), None);
    }

    #[test]
    fn rfc3339_known_instants() {
        assert_eq!(rfc3339_secs(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_secs(1_000), "1970-01-01T00:00:01Z");
        // 2026-12-01T08:16:09Z
        assert_eq!(rfc3339_secs(1_796_112_969_000), "2026-12-01T08:16:09Z");
    }

    #[test]
    fn ttl_bounds() {
        assert_eq!(parse_ttl_secs(None), 370);
        assert_eq!(parse_ttl_secs(Some("60")), 60);
        assert_eq!(parse_ttl_secs(Some("0")), 370);
        assert_eq!(parse_ttl_secs(Some("nope")), 370);
    }
}
