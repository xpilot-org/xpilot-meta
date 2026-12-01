//! Shared `notices` array for the HTTPS meta API v1.
//!
//! Configured on the Worker via the `NOTICES_JSON` env var (a JSON array,
//! default `[]`). Expired and audience-mismatched notices are dropped when
//! serving `GET /v1/servers.json` (`client`) and `POST /v1/heartbeat`
//! (`server`).

use serde::{Deserialize, Serialize};

use crate::parse_rfc3339_ms;
use crate::types::{clip, clip_opt};

/// Audience tag for directory listings (`GET /v1/servers.json`).
pub const AUDIENCE_CLIENT: &str = "client";
/// Audience tag for heartbeat responses (`POST /v1/heartbeat`).
pub const AUDIENCE_SERVER: &str = "server";

const MAX_ID: usize = 128;
const MAX_TEXT: usize = 2048;
const MAX_URL: usize = 512;
const MAX_AUDIENCE: usize = 16;
const MAX_AUDIENCE_TAG: usize = 32;

/// One announcement projected to modern and legacy clients/servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub id: String,
    pub level: String,
    pub audience: Vec<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl Notice {
    /// Normalize and validate a notice. Returns `None` if it cannot be served.
    pub fn sanitized(self) -> Option<Self> {
        let id = clip(self.id.trim(), MAX_ID);
        if id.is_empty() {
            return None;
        }
        let level = clip(&self.level.trim().to_ascii_lowercase(), MAX_ID);
        if !matches!(level.as_str(), "info" | "warning" | "critical") {
            return None;
        }
        let mut audience = Vec::new();
        for tag in self.audience {
            let tag = clip(&tag.trim().to_ascii_lowercase(), MAX_AUDIENCE_TAG);
            if tag.is_empty() {
                continue;
            }
            if !audience.iter().any(|t| t == &tag) {
                audience.push(tag);
            }
            if audience.len() == MAX_AUDIENCE {
                break;
            }
        }
        if audience.is_empty() {
            return None;
        }
        let text = clip(self.text.trim(), MAX_TEXT);
        if text.is_empty() {
            return None;
        }
        let url = clip_opt(self.url, MAX_URL);
        let expires_at = match clip_opt(self.expires_at, 64) {
            None => None,
            Some(raw) => {
                // Drop notices whose expiry cannot be parsed so a typo cannot
                // pin a stale banner forever.
                parse_rfc3339_ms(&raw)?;
                Some(raw)
            }
        };
        Some(Notice {
            id,
            level,
            audience,
            text,
            url,
            expires_at,
        })
    }

    pub fn is_for_audience(&self, audience: &str) -> bool {
        let want = audience.trim().to_ascii_lowercase();
        self.audience.iter().any(|t| t.eq_ignore_ascii_case(&want))
    }

    /// `true` when `expiresAt` is present and `<= now_ms`.
    pub fn is_expired(&self, now_ms: i64) -> bool {
        match self.expires_at.as_deref().and_then(parse_rfc3339_ms) {
            Some(exp) => exp <= now_ms,
            None => false,
        }
    }
}

/// Parse a `NOTICES_JSON` value. The document must be a JSON array.
///
/// Well-formed, sanitizable objects are kept (first `id` wins). Invalid
/// JSON fails; individual malformed entries are skipped.
pub fn parse_notices_json(raw: &str) -> Result<Vec<Notice>, String> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid notices JSON: {e}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| "NOTICES_JSON must be a JSON array".to_string())?;
    let mut out = Vec::new();
    for item in arr {
        let parsed: Notice = match serde_json::from_value(item.clone()) {
            Ok(n) => n,
            Err(_) => continue,
        };
        let Some(notice) = parsed.sanitized() else {
            continue;
        };
        if out.iter().any(|n: &Notice| n.id == notice.id) {
            continue;
        }
        out.push(notice);
    }
    Ok(out)
}

/// Active notices matching `audience` (`client` or `server`) at `now_ms`.
pub fn filter_active_notices(notices: &[Notice], audience: &str, now_ms: i64) -> Vec<Notice> {
    notices
        .iter()
        .filter(|n| n.is_for_audience(audience) && !n.is_expired(now_ms))
        .cloned()
        .collect()
}

/// Load notices from a Worker env var (or `None` / empty / invalid → `[]`).
pub fn notices_from_env(raw: Option<&str>, audience: &str, now_ms: i64) -> Vec<Notice> {
    let raw = raw.unwrap_or("").trim();
    if raw.is_empty() {
        return Vec::new();
    }
    match parse_notices_json(raw) {
        Ok(all) => filter_active_notices(&all, audience, now_ms),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rfc3339_secs, DirectoryList, HeartbeatResponse};

    fn sample(expires_at: Option<&str>, audience: &[&str]) -> Notice {
        Notice {
            id: "udp-sunset-2027".into(),
            level: "info".into(),
            audience: audience.iter().map(|s| (*s).to_string()).collect(),
            text: "Raw UDP meta sunsets end of 2027. Upgrade guide:".into(),
            url: Some("https://www.xpilot.org/modern/#upgrade".into()),
            expires_at: expires_at.map(|s| s.to_string()),
        }
        .sanitized()
        .expect("sample notice")
    }

    #[test]
    fn json_camel_case_roundtrip_skips_absent_optionals() {
        let notice = sample(None, &["client", "server"]);
        let json = serde_json::to_string(&notice).unwrap();
        assert!(json.contains("\"id\""));
        assert!(json.contains("\"level\""));
        assert!(json.contains("\"audience\""));
        assert!(json.contains("\"text\""));
        assert!(json.contains("\"url\""));
        assert!(json.contains("expiresAt") == false);
        assert!(!json.contains("expires_at"));
        let back: Notice = serde_json::from_str(&json).unwrap();
        assert_eq!(back, notice);

        let with_exp = sample(Some("2027-12-31T23:59:59Z"), &["client"]);
        let json = serde_json::to_string(&with_exp).unwrap();
        assert!(json.contains("\"expiresAt\":\"2027-12-31T23:59:59Z\""));
        let back: Notice = serde_json::from_str(&json).unwrap();
        assert_eq!(back, with_exp);
    }

    #[test]
    fn directory_and_heartbeat_always_include_notices_array() {
        let listing = DirectoryList {
            meta: "meta2.xpilot.org".into(),
            updated_at: "2026-12-01T18:00:00Z".into(),
            count: 0,
            servers: vec![],
            notices: vec![],
        };
        let json = serde_json::to_string(&listing).unwrap();
        assert!(json.contains("\"notices\":[]"));
        assert!(json.contains("\"updatedAt\""));
        let back: DirectoryList =
            serde_json::from_str(r#"{"meta":"m","updatedAt":"t","count":0,"servers":[]}"#).unwrap();
        assert!(back.notices.is_empty());

        let hb = HeartbeatResponse {
            ok: true,
            upserted: 1,
            removed: 0,
            notices: vec![],
        };
        let json = serde_json::to_string(&hb).unwrap();
        assert_eq!(json, r#"{"ok":true,"upserted":1,"removed":0,"notices":[]}"#);
        let back: HeartbeatResponse =
            serde_json::from_str(r#"{"ok":true,"upserted":1,"removed":0}"#).unwrap();
        assert!(back.notices.is_empty());
    }

    #[test]
    fn expires_at_is_exclusive_and_missing_never_expires() {
        let now = 1_796_112_969_000; // 2026-12-01T08:16:09Z
        let stamp = rfc3339_secs(now);
        let at_now = sample(Some(&stamp), &["client"]);
        assert!(at_now.is_expired(now), "expiresAt == now must be dropped");
        assert!(!at_now.is_expired(now - 1));

        let later = sample(Some("2027-12-31T23:59:59Z"), &["client"]);
        assert!(!later.is_expired(now));
        // 2027-12-31T23:59:59Z in ms:
        let end = parse_rfc3339_ms("2027-12-31T23:59:59Z").unwrap();
        assert!(later.is_expired(end));
        assert!(!later.is_expired(end - 1));

        let forever = sample(None, &["client"]);
        assert!(!forever.is_expired(now));
        assert!(!forever.is_expired(i64::MAX));
    }

    #[test]
    fn audience_filter_keeps_matching_notices() {
        let now = 1_000_000;
        let client_only = sample(None, &["client"]);
        let server_only = Notice {
            id: "server-note".into(),
            level: "warning".into(),
            audience: vec!["server".into()],
            text: "Please post HTTPS heartbeats.".into(),
            url: None,
            expires_at: None,
        }
        .sanitized()
        .unwrap();
        let both = sample(None, &["client", "server"]);
        // different id so parse uniqueness does not collide — construct a vec directly
        let both = Notice {
            id: "both-note".into(),
            ..both
        };
        let all = vec![client_only.clone(), server_only.clone(), both.clone()];

        let clients = filter_active_notices(&all, AUDIENCE_CLIENT, now);
        assert_eq!(
            clients.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["udp-sunset-2027", "both-note"]
        );
        let servers = filter_active_notices(&all, AUDIENCE_SERVER, now);
        assert_eq!(
            servers.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            ["server-note", "both-note"]
        );
        // Audience is preserved on each object.
        assert_eq!(clients[0].audience, ["client"]);
        assert_eq!(clients[1].audience, ["client", "server"]);
        assert_eq!(servers[0].audience, ["server"]);
        assert_eq!(servers[1].audience, ["client", "server"]);
    }

    #[test]
    fn parse_skips_malformed_and_defaults_env_to_empty() {
        let raw = r#"[
            {"id":"ok","level":"info","audience":["client"],"text":"Hello"},
            {"id":"no-text","level":"info","audience":["client"]},
            {"id":"bad-level","level":"debug","audience":["client"],"text":"x"},
            {"id":"bad-expiry","level":"info","audience":["client"],"text":"x","expiresAt":"not-a-date"},
            {"id":"ok","level":"warning","audience":["server"],"text":"duplicate id dropped"},
            "not-an-object"
        ]"#;
        let parsed = parse_notices_json(raw).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "ok");
        assert_eq!(parsed[0].level, "info");

        assert!(parse_notices_json("{[]}").is_err());
        assert!(notices_from_env(None, AUDIENCE_CLIENT, 0).is_empty());
        assert!(notices_from_env(Some(""), AUDIENCE_CLIENT, 0).is_empty());
        assert!(notices_from_env(Some("not-json"), AUDIENCE_CLIENT, 0).is_empty());
        assert!(notices_from_env(Some("[]"), AUDIENCE_CLIENT, 0).is_empty());
    }

    #[test]
    fn notices_from_env_filters_expiry_and_audience() {
        let raw = r#"[{
            "id":"udp-sunset-2027",
            "level":"INFO",
            "audience":["Client","server"],
            "text":" Raw UDP meta sunsets end of 2027. ",
            "url":"https://www.xpilot.org/modern/#upgrade",
            "expiresAt":"2027-12-31T23:59:59Z"
        }]"#;
        let now = parse_rfc3339_ms("2026-12-01T08:16:09Z").unwrap();
        let clients = notices_from_env(Some(raw), AUDIENCE_CLIENT, now);
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].level, "info");
        assert_eq!(clients[0].audience, ["client", "server"]);
        assert_eq!(clients[0].text, "Raw UDP meta sunsets end of 2027.");

        let after = parse_rfc3339_ms("2027-12-31T23:59:59Z").unwrap();
        assert!(notices_from_env(Some(raw), AUDIENCE_CLIENT, after).is_empty());
        assert!(notices_from_env(Some(raw), AUDIENCE_SERVER, now).len() == 1);
    }
}
