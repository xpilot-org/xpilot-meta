use crate::types::ServerRecord;

/// Error raised when a classic program-port dump cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingParseError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for ListingParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ListingParseError {}

/// Parse a classic meta program-port (TCP 4401) dump into server records.
///
/// Each line is 18 colon-separated fields (the colon is sanitised out of
/// field values by the meta, so a straight split is safe):
///
/// `version:host:port:users:map:mapSize:author:mode:bases:fps:players:sound:stime:teams:timing:ip:free:queue`
pub fn parse_program_listing(text: &str) -> Result<Vec<ServerRecord>, ListingParseError> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim().trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        // Classic sometimes prefixes a banner; skip anything that does not
        // look like a listing line (too few fields).
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() != 18 {
            return Err(ListingParseError {
                line: idx + 1,
                message: format!("expected 18 colon-separated fields, got {}", fields.len()),
            });
        }
        let port = parse_i64(fields[2]).map_err(|e| ListingParseError {
            line: idx + 1,
            message: format!("port: {e}"),
        })?;
        let rec = ServerRecord {
            host: fields[1].to_string(),
            port,
            ip: fields[15].to_string(),
            version: fields[0].to_string(),
            users: parse_i64(fields[3]).unwrap_or(0),
            map: fields[4].to_string(),
            map_size: fields[5].to_string(),
            author: fields[6].to_string(),
            mode: fields[7].to_string(),
            bases: parse_i64(fields[8]).unwrap_or(0),
            fps: parse_i64(fields[9]).unwrap_or(0),
            players: fields[10].to_string(),
            sound: fields[11].to_string(),
            stime: parse_i64(fields[12]).unwrap_or(0),
            teams: parse_i64(fields[13]).unwrap_or(-1),
            timing: parse_i64(fields[14]).unwrap_or(-1),
            free: fields[16].to_string(),
            queue: parse_i64(fields[17]).unwrap_or(0),
            status: String::new(),
            transports: None,
            last_seen: None,
            expires_at: None,
            source: Some("meta-udp-bridge".into()),
        }
        .sanitize()
        .map_err(|message| ListingParseError {
            line: idx + 1,
            message,
        })?;
        out.push(rec);
    }
    Ok(out)
}

fn parse_i64(s: &str) -> Result<i64, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(0);
    }
    s.parse::<i64>().map_err(|_| format!("not an integer: {s}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
5.1.0tng:game1.xpilot.org:15346:0:The Globe:170x170:Bjørn Stabell:ok:11:50::yes:7534:0:0:157.230.15.236:=11:0
4.5.5:game1.xpilot.org:15345:0:Tournament: 80x 80:Ken Ronny Schouten:ok:9:14::yes:42299:0:0:157.230.15.236:=9:0
4.7.3ng:gombert.local:15345:1:New Dark Hell-Next Generation:200x200:PeaceMaker, poly by Throat:ok:16:50:Whd=whd@gombert.local:yes:730400:0:0:76.33.235.226:=15:0
";

    #[test]
    fn parses_classic_program_port() {
        let list = parse_program_listing(SAMPLE).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].host, "game1.xpilot.org");
        assert_eq!(list[0].port, 15346);
        assert_eq!(list[0].ip, "157.230.15.236");
        assert_eq!(list[0].map, "The Globe");
        assert_eq!(list[0].author, "Bjørn Stabell");
        assert_eq!(list[0].free, "=11");
        assert_eq!(list[1].map, "Tournament");
        assert_eq!(list[1].map_size, "80x 80");
        assert_eq!(list[2].users, 1);
        assert_eq!(list[2].players, "Whd=whd@gombert.local");
        assert_eq!(list[2].source.as_deref(), Some("meta-udp-bridge"));
    }

    #[test]
    fn rejects_bad_field_count() {
        let err = parse_program_listing("not-a-listing\n").unwrap_err();
        assert_eq!(err.line, 1);
        assert!(err.message.contains("18"));
    }
}
