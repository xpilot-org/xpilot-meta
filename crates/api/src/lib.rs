//! Shared types and in-memory directory logic for the XPilot HTTPS meta API.
//!
//! The Cloudflare Worker Durable Object persists the same records in SQLite;
//! this crate is the source of truth for JSON shape, upsert/expiry rules, and
//! classic program-port listing parsing, and is covered by unit tests that do
//! not need the Workers runtime.

mod listing;
mod notices;
mod registry;
mod types;

pub use listing::{parse_program_listing, ListingParseError};
pub use notices::{
    filter_active_notices, notices_from_env, parse_notices_json, Notice, AUDIENCE_CLIENT,
    AUDIENCE_SERVER,
};
pub use registry::{server_id, MemoryDirectory, DEFAULT_TTL_SECS};
pub use types::{
    BulkHeartbeat, DirectoryList, HeartbeatItem, HeartbeatRequest, HeartbeatResponse,
    HeartbeatServer, ServerRecord, Transports, MAX_BULK_SERVERS,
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

/// Parse an RFC 3339 / ISO-8601 timestamp to Unix epoch milliseconds.
///
/// Accepts a trailing `Z` or a numeric offset (`+00:00`, `-08:00`), and an
/// optional fractional-second suffix (trimmed to millisecond precision).
/// The date/time separator may be `T`, `t`, or a single space.
pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    let split = s
        .find('T')
        .or_else(|| s.find('t'))
        .or_else(|| s.find(' '))?;
    let date = &s[..split];
    let rest = &s[split + 1..];

    let mut date_parts = date.split('-');
    let year: i32 = date_parts.next()?.parse().ok()?;
    let month: u32 = date_parts.next()?.parse().ok()?;
    let day: u32 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() {
        return None;
    }
    if !(1..=12).contains(&month) || !day_in_month(year, month, day) {
        return None;
    }

    let (hour, min, sec, millis, offset_secs) = parse_rfc3339_time(rest)?;
    let days = days_from_civil(year, month, day);
    let tod_ms =
        (hour as i64) * 3_600_000 + (min as i64) * 60_000 + (sec as i64) * 1_000 + millis as i64;
    Some(days.saturating_mul(86_400_000) + tod_ms - offset_secs.saturating_mul(1_000))
}

fn parse_rfc3339_time(rest: &str) -> Option<(u32, u32, u32, u32, i64)> {
    // HH:MM:SS[.frac][Z|+HH:MM|-HH:MM]
    if rest.len() < 8 {
        return None;
    }
    let hour: u32 = rest.get(0..2)?.parse().ok()?;
    if rest.get(2..3) != Some(":") {
        return None;
    }
    let min: u32 = rest.get(3..5)?.parse().ok()?;
    if rest.get(5..6) != Some(":") {
        return None;
    }
    let sec: u32 = rest.get(6..8)?.parse().ok()?;
    if hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let mut idx = 8;
    let mut millis = 0u32;
    let bytes = rest.as_bytes();
    if bytes.get(idx) == Some(&b'.') {
        idx += 1;
        let start = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == start {
            return None;
        }
        let frac = rest.get(start..idx)?;
        let mut padded = frac.to_string();
        padded.push_str("000");
        millis = padded.get(..3)?.parse().ok()?;
    }
    let tz = rest.get(idx..)?;
    let offset_secs = if tz == "Z" || tz == "z" {
        0
    } else if tz.starts_with('+') || tz.starts_with('-') {
        parse_tz_offset(tz)?
    } else {
        return None;
    };
    Some((hour, min, sec, millis, offset_secs))
}

fn parse_tz_offset(tz: &str) -> Option<i64> {
    let sign = if tz.starts_with('+') {
        1i64
    } else if tz.starts_with('-') {
        -1
    } else {
        return None;
    };
    let body = &tz[1..];
    let (hh, mm) = if body.len() == 4 && body.as_bytes().get(2) != Some(&b':') {
        (body.get(0..2)?, body.get(2..4)?)
    } else if body.len() == 5 && body.as_bytes().get(2) == Some(&b':') {
        (body.get(0..2)?, body.get(3..5)?)
    } else {
        return None;
    };
    let hour: i64 = hh.parse().ok()?;
    let min: i64 = mm.parse().ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&min) {
        return None;
    }
    Some(sign * (hour * 3600 + min * 60))
}

fn day_in_month(year: i32, month: u32, day: u32) -> bool {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    (1..=max).contains(&day)
}

/// Days since Unix epoch for a Gregorian civil date (Howard Hinnant).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m as i64 - 3 } else { m as i64 + 9 };
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe as i64 * 365 + yoe as i64 / 4 - yoe as i64 / 100 + doy;
    era * 146_097 + doe - 719_468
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
    fn parse_rfc3339_roundtrips_known_instants() {
        for ms in [0, 1_000, 1_796_112_969_000, 1_830_297_599_000] {
            let stamp = rfc3339_secs(ms);
            assert_eq!(parse_rfc3339_ms(&stamp), Some(ms), "{stamp}");
        }
        // Fractional seconds and numeric offsets.
        assert_eq!(
            parse_rfc3339_ms("2026-12-01T08:16:09.250Z"),
            Some(1_796_112_969_250)
        );
        assert_eq!(
            parse_rfc3339_ms("2026-12-01T00:16:09-08:00"),
            Some(1_796_112_969_000)
        );
        assert_eq!(
            parse_rfc3339_ms("2026-12-01 08:16:09+00:00"),
            Some(1_796_112_969_000)
        );
        assert_eq!(
            parse_rfc3339_ms("2027-12-31T23:59:59Z"),
            Some(1_830_297_599_000)
        );
        assert!(parse_rfc3339_ms("not-a-date").is_none());
        assert!(parse_rfc3339_ms("2027-13-01T00:00:00Z").is_none());
    }

    #[test]
    fn ttl_bounds() {
        assert_eq!(parse_ttl_secs(None), 370);
        assert_eq!(parse_ttl_secs(Some("60")), 60);
        assert_eq!(parse_ttl_secs(Some("0")), 370);
        assert_eq!(parse_ttl_secs(Some("nope")), 370);
    }
}
