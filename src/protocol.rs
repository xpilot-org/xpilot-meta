//! Wire-format helpers for the classic XPilot meta protocol.
//!
//! Clean-room implementation written to `docs/PROTOCOL.md`. No code is taken
//! from the (closed-source) classic meta server.

/// Classic port assignments.
pub const UDP_SERVER_PORT: u16 = 5500; // registrations/updates/removals
pub const UDP_REPORT_PORT: u16 = 4401; // report queries
pub const TCP_USER_PORT: u16 = 4400; // interactive
pub const TCP_PROG_PORT: u16 = 4401; // list dump
pub const TCP_FAQ_PORT: u16 = 4402;
pub const TCP_NICK_PORT: u16 = 4403;

/// Largest registration datagram the classic meta reads (8192 bytes).
pub const MAX_DATAGRAM: usize = 8192;
/// Largest report-request datagram (128 bytes).
pub const MAX_REPORT: usize = 128;

/// Sanitise a raw datagram exactly like the classic meta:
///  * everything up to the first NUL is kept;
///  * every byte below 0x20 except `\n` becomes a space;
///  * every `:` becomes `;` (the field separator in listings).
pub fn sanitise(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let mut out = String::with_capacity(end);
    for &b in &raw[..end] {
        let c = if b == b':' {
            ';'
        } else if b == b'\n' {
            '\n'
        } else if b < b' ' {
            ' '
        } else {
            b as char // Latin-1
        };
        out.push(c);
    }
    out
}

/// Split one line into (verb, key, arg) on runs of spaces, like the classic
/// parser. `arg` keeps embedded spaces.
pub fn split_line(line: &str) -> (&str, &str, &str) {
    let s = line;
    let s = s.trim_start_matches(' ');
    let (verb, rest) = split_word(s);
    let rest = rest.trim_start_matches(' ');
    let (key, rest) = split_word(rest);
    (verb, key, rest)
}

fn split_word(s: &str) -> (&str, &str) {
    match s.find(' ') {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    }
}

/// `atoi`-style parse: leading optional sign, then digits, stop at the first
/// non-digit; empty/garbage is 0.
pub fn atoi(s: &str) -> i64 {
    let s = s.trim_start();
    let (neg, digits) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let mut v: i64 = 0;
    let mut any = false;
    for c in digits.chars() {
        if let Some(d) = c.to_digit(10) {
            v = v.saturating_mul(10).saturating_add(d as i64);
            any = true;
        } else {
            break;
        }
    }
    if !any {
        0
    } else if neg {
        -v
    } else {
        v
    }
}

/// Clip a string to `max` characters (bytes, Latin-1).
pub fn clip(s: &str, max: usize) -> String {
    if s.len() > max {
        s[..max].to_string()
    } else {
        s.to_string()
    }
}

/// Reproduce the classic `Domain()`: the host labels after the first, reversed
/// and dot-joined. `a.example.org` -> `org.example`. Used only for list order.
pub fn domain(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() <= 1 {
        return String::new();
    }
    labels[1..]
        .iter()
        .rev()
        .cloned()
        .collect::<Vec<_>>()
        .join(".")
}

/// Normalise and validate a reported version string, matching the classic
/// `AddEntry("version", ...)` sanitising (positions 0,2,4 digits; 1,3 dots),
/// then clip to 14 characters. `None` means no version was sent.
pub fn normalise_version(arg: Option<&str>) -> String {
    let arg = match arg {
        None => return "?.?.?".to_string(),
        Some(a) => a,
    };
    let mut b: Vec<u8> = arg.bytes().collect();
    // Treat positions beyond the string as NUL (the C code reads a NUL-
    // terminated buffer).
    let at = |b: &Vec<u8>, i: usize| -> u8 { *b.get(i).unwrap_or(&0) };
    while b.len() < 5 {
        b.push(0);
    }
    let mut bad = 0;
    if !at(&b, 0).is_ascii_digit() {
        bad += 1;
        b[0] = b'?';
    }
    if at(&b, 1) != b'.' {
        bad += 1;
        b[1] = b'.';
    }
    if !at(&b, 2).is_ascii_digit() {
        bad += 1;
        b[2] = b'?';
    }
    if at(&b, 3) != b'.' {
        bad += 1;
        b[3] = b'.';
    }
    if !at(&b, 4).is_ascii_digit() {
        bad += 1;
        b[4] = b'?';
    }
    if bad > 0 {
        b.truncate(5);
    }
    // drop any NUL padding we added
    while b.last() == Some(&0) {
        b.pop();
    }
    let s: String = b.iter().map(|&c| c as char).collect();
    clip(&s, 14)
}

/// Stock releases older than 4.5.1 are refused for security reasons (exactly
/// the classic `Check_version` rule): a bare `X.Y.Z` or `X.Y.Z-NT` with
/// `100X+10Y+Z <= 450`.
pub fn version_refused(ver: &str) -> bool {
    let b = ver.as_bytes();
    if b.len() < 5 {
        return false;
    }
    let digit = |c: u8| {
        if c.is_ascii_digit() {
            (c - b'0') as i32
        } else {
            -1
        }
    };
    let (maj, min, pat) = (digit(b[0]), digit(b[2]), digit(b[4]));
    if maj < 0 || min < 0 || pat < 0 {
        return false;
    }
    if 100 * maj + 10 * min + pat > 450 {
        return false;
    }
    b.len() == 5 || (b.len() >= 8 && &b[5..8] == b"-NT")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoi_like_c() {
        assert_eq!(atoi("7abc"), 7);
        assert_eq!(atoi("x"), 0);
        assert_eq!(atoi(" 25"), 25);
        assert_eq!(atoi(""), 0);
        assert_eq!(atoi("-3"), -3);
    }

    #[test]
    fn domains() {
        assert_eq!(domain("a.example.org"), "org.example");
        assert_eq!(domain("x.zz.net"), "net.zz");
        assert_eq!(domain("host"), "");
        assert_eq!(domain("junk.invalid"), "invalid");
    }

    #[test]
    fn versions() {
        assert!(version_refused("4.5.0"));
        assert!(version_refused("4.5.0-NT"));
        assert!(version_refused("3.8.2"));
        assert!(!version_refused("4.5.1"));
        assert!(!version_refused("4.5.5"));
        assert!(!version_refused("4.5.0-custom"));
        assert!(!version_refused("4.5.4X"));
        assert_eq!(normalise_version(None), "?.?.?");
        assert_eq!(normalise_version(Some("4.5.5")), "4.5.5");
        assert_eq!(
            normalise_version(Some(&format!("4.5.5-{}", "v".repeat(30)))).len(),
            14
        );
    }

    #[test]
    fn sanitising() {
        assert_eq!(sanitise(b"a:b\tc"), "a;b c");
        assert_eq!(sanitise(b"keep\nme\0dropped"), "keep\nme");
    }
}
