use serde::{Deserialize, Serialize};

/// Maximum number of servers accepted in one bulk `POST /v1/heartbeat`.
pub const MAX_BULK_SERVERS: usize = 256;

const MAX_HOST: usize = 255;
const MAX_IP: usize = 45;
const MAX_VERSION: usize = 32;
const MAX_MAP: usize = 128;
const MAX_MAP_SIZE: usize = 32;
const MAX_AUTHOR: usize = 128;
const MAX_MODE: usize = 64;
const MAX_PLAYERS: usize = 2048;
const MAX_SOUND: usize = 16;
const MAX_FREE: usize = 128;
const MAX_STATUS: usize = 1024;
const MAX_URL: usize = 512;
const MAX_HASH: usize = 64;

/// Optional WebTransport / WebSocket advertisement published by `xpilot-edge`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transports {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webtransport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_hash_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket: Option<String>,
}

impl Transports {
    pub fn is_empty(&self) -> bool {
        self.webtransport.is_none() && self.cert_hash_sha256.is_none() && self.websocket.is_none()
    }

    pub fn sanitized(self) -> Option<Self> {
        let t = Transports {
            webtransport: clip_opt(self.webtransport, MAX_URL),
            cert_hash_sha256: clip_opt(self.cert_hash_sha256, MAX_HASH),
            websocket: clip_opt(self.websocket, MAX_URL),
        };
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    }
}

/// One live game server in the HTTPS directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerRecord {
    pub host: String,
    pub port: i64,
    pub ip: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default)]
    pub users: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub map: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub map_size: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(default)]
    pub bases: i64,
    #[serde(default)]
    pub fps: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub players: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sound: String,
    /// Advertised seconds since the game server started (`stime` on the wire).
    #[serde(default)]
    pub stime: i64,
    #[serde(default)]
    pub teams: i64,
    #[serde(default)]
    pub timing: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub free: String,
    #[serde(default)]
    pub queue: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transports: Option<Transports>,
    /// Unix epoch milliseconds of the last accepted heartbeat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<i64>,
    /// Unix epoch milliseconds after which the entry must not be listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl ServerRecord {
    pub fn sanitize(mut self) -> Result<Self, String> {
        self.host = clip(self.host.trim(), MAX_HOST);
        if self.host.is_empty() {
            return Err("host is required".into());
        }
        if self.port < 1 || self.port > 65535 {
            return Err("port must be 1-65535".into());
        }
        self.ip = clip(self.ip.trim(), MAX_IP);
        if self.ip.is_empty() {
            return Err("ip is required".into());
        }
        if !is_ipv4(&self.ip) {
            return Err("ip must be a dotted-quad IPv4 address".into());
        }
        self.version = clip(&self.version, MAX_VERSION);
        self.map = clip(&self.map, MAX_MAP);
        self.map_size = clip(&self.map_size, MAX_MAP_SIZE);
        self.author = clip(&self.author, MAX_AUTHOR);
        self.mode = clip(&self.mode, MAX_MODE);
        self.players = clip(&self.players, MAX_PLAYERS);
        self.sound = clip(&self.sound, MAX_SOUND);
        self.free = clip(&self.free, MAX_FREE);
        self.status = clip(&self.status, MAX_STATUS);
        self.transports = self.transports.and_then(Transports::sanitized);
        if let Some(src) = self.source.take() {
            let src = clip(src.trim(), 64);
            if !src.is_empty() {
                self.source = Some(src);
            }
        }
        Ok(self)
    }
}

/// Incoming `POST /v1/heartbeat` body: a single server or a bulk wrapper.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum HeartbeatRequest {
    Bulk(BulkHeartbeat),
    One(HeartbeatServer),
}

#[derive(Debug, Clone, Deserialize)]
pub struct BulkHeartbeat {
    pub servers: Vec<HeartbeatServer>,
    #[serde(default)]
    pub source: Option<String>,
}

/// A heartbeat upsert or removal. Flattened fields match [`ServerRecord`].
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatServer {
    pub host: Option<String>,
    pub port: Option<i64>,
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub users: Option<i64>,
    #[serde(default)]
    pub map: Option<String>,
    #[serde(default)]
    pub map_size: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub bases: Option<i64>,
    #[serde(default)]
    pub fps: Option<i64>,
    #[serde(default)]
    pub players: Option<String>,
    #[serde(default)]
    pub sound: Option<String>,
    #[serde(default)]
    pub stime: Option<i64>,
    #[serde(default)]
    pub teams: Option<i64>,
    #[serde(default)]
    pub timing: Option<i64>,
    #[serde(default)]
    pub free: Option<String>,
    #[serde(default)]
    pub queue: Option<i64>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub transports: Option<Transports>,
    #[serde(default)]
    pub source: Option<String>,
    /// When true, delete the `(ip, port)` (or `(host, port)` if ip is absent) entry.
    #[serde(default)]
    pub remove: Option<bool>,
}

impl HeartbeatServer {
    pub fn is_remove(&self) -> bool {
        self.remove == Some(true)
    }

    pub fn into_record(
        self,
        fallback_ip: Option<&str>,
        fallback_source: Option<&str>,
    ) -> Result<ServerRecord, String> {
        let host = self.host.unwrap_or_default();
        let port = self.port.unwrap_or(0);
        let ip = self
            .ip
            .filter(|s| !s.trim().is_empty())
            .or_else(|| fallback_ip.map(|s| s.to_string()))
            .unwrap_or_default();
        ServerRecord {
            host,
            port,
            ip,
            version: self.version.unwrap_or_default(),
            users: self.users.unwrap_or(0),
            map: self.map.unwrap_or_default(),
            map_size: self.map_size.unwrap_or_default(),
            author: self.author.unwrap_or_default(),
            mode: self.mode.unwrap_or_default(),
            bases: self.bases.unwrap_or(0),
            fps: self.fps.unwrap_or(0),
            players: self.players.unwrap_or_default(),
            sound: self.sound.unwrap_or_default(),
            stime: self.stime.unwrap_or(0),
            teams: self.teams.unwrap_or(-1),
            timing: self.timing.unwrap_or(-1),
            free: self.free.unwrap_or_default(),
            queue: self.queue.unwrap_or(0),
            status: self.status.unwrap_or_default(),
            transports: self.transports,
            last_seen: None,
            expires_at: None,
            source: self
                .source
                .or_else(|| fallback_source.map(|s| s.to_string())),
        }
        .sanitize()
    }
}

impl HeartbeatRequest {
    pub fn into_items(
        self,
        fallback_ip: Option<&str>,
    ) -> Result<(Vec<HeartbeatItem>, Option<String>, bool), String> {
        match self {
            HeartbeatRequest::Bulk(bulk) => {
                if bulk.servers.len() > MAX_BULK_SERVERS {
                    return Err(format!(
                        "bulk heartbeat cannot exceed {MAX_BULK_SERVERS} servers"
                    ));
                }
                let source = bulk.source;
                let items = bulk
                    .servers
                    .into_iter()
                    .map(|s| HeartbeatItem::from_server(s, fallback_ip, source.as_deref()))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((items, source, true))
            }
            HeartbeatRequest::One(one) => {
                let item = HeartbeatItem::from_server(one, fallback_ip, None)?;
                Ok((vec![item], None, false))
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum HeartbeatItem {
    Upsert(ServerRecord),
    Remove { ip: String, port: i64 },
}

impl HeartbeatItem {
    fn from_server(
        server: HeartbeatServer,
        fallback_ip: Option<&str>,
        fallback_source: Option<&str>,
    ) -> Result<Self, String> {
        if server.is_remove() {
            let port = server.port.unwrap_or(0);
            if port < 1 || port > 65535 {
                return Err("port must be 1-65535".into());
            }
            let ip = server
                .ip
                .filter(|s| !s.trim().is_empty())
                .or_else(|| fallback_ip.map(|s| s.to_string()))
                .unwrap_or_default();
            let ip = clip(ip.trim(), MAX_IP);
            if !is_ipv4(&ip) {
                return Err("ip must be a dotted-quad IPv4 address".into());
            }
            return Ok(HeartbeatItem::Remove { ip, port });
        }
        Ok(HeartbeatItem::Upsert(
            server.into_record(fallback_ip, fallback_source)?,
        ))
    }
}

/// `GET /v1/servers.json` envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryList {
    pub meta: String,
    pub updated_at: String,
    pub count: usize,
    pub servers: Vec<ServerRecord>,
    /// Active `client` notices. Always present (possibly empty).
    #[serde(default)]
    pub notices: Vec<crate::Notice>,
}

/// `POST /v1/heartbeat` success body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeartbeatResponse {
    pub ok: bool,
    pub upserted: usize,
    pub removed: usize,
    /// Active `server` notices. Always present (possibly empty).
    #[serde(default)]
    pub notices: Vec<crate::Notice>,
}

pub(crate) fn clip(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if out.len() + c.len_utf8() > max {
            break;
        }
        // Reject ASCII controls except the odd tab already sanitised upstream.
        if c.is_control() {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

pub(crate) fn clip_opt(s: Option<String>, max: usize) -> Option<String> {
    let v = clip(s.unwrap_or_default().trim(), max);
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

pub fn is_ipv4(s: &str) -> bool {
    let mut parts = s.split('.');
    let mut n = 0;
    for p in &mut parts {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        if p.len() > 1 && p.starts_with('0') {
            return false;
        }
        if p.parse::<u8>().is_err() {
            return false;
        }
        n += 1;
    }
    n == 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_rules() {
        assert!(is_ipv4("127.0.0.1"));
        assert!(is_ipv4("157.230.15.236"));
        assert!(!is_ipv4("127.0.0"));
        assert!(!is_ipv4("127.0.0.1.1"));
        assert!(!is_ipv4("127.0.0.01"));
        assert!(!is_ipv4("300.0.0.1"));
        assert!(!is_ipv4("localhost"));
    }

    #[test]
    fn sanitize_requires_host_port_ip() {
        let err = ServerRecord {
            host: "  ".into(),
            port: 15345,
            ip: "1.2.3.4".into(),
            version: String::new(),
            users: 0,
            map: String::new(),
            map_size: String::new(),
            author: String::new(),
            mode: String::new(),
            bases: 0,
            fps: 0,
            players: String::new(),
            sound: String::new(),
            stime: 0,
            teams: -1,
            timing: -1,
            free: String::new(),
            queue: 0,
            status: String::new(),
            transports: None,
            last_seen: None,
            expires_at: None,
            source: None,
        }
        .sanitize()
        .unwrap_err();
        assert_eq!(err, "host is required");
    }

    #[test]
    fn json_camel_case_roundtrip() {
        let rec = ServerRecord {
            host: "game1.xpilot.org".into(),
            port: 15346,
            ip: "157.230.15.236".into(),
            version: "5.1.0tng".into(),
            users: 0,
            map: "The Globe".into(),
            map_size: "170x170".into(),
            author: "Bjørn Stabell".into(),
            mode: "ok".into(),
            bases: 11,
            fps: 50,
            players: String::new(),
            sound: "yes".into(),
            stime: 7534,
            teams: 0,
            timing: 0,
            free: "=11".into(),
            queue: 0,
            status: String::new(),
            transports: Some(Transports {
                webtransport: Some("https://game1.xpilot.org:4433/udp".into()),
                cert_hash_sha256: Some("dxnbiRhNzVwk42szpZaBXis1RXwlcv3jheRibcxuONA=".into()),
                websocket: Some("wss://game1.xpilot.org:4433/udp".into()),
            }),
            last_seen: None,
            expires_at: None,
            source: Some("bridge".into()),
        };
        let json = serde_json::to_string(&rec).unwrap();
        assert!(json.contains("\"mapSize\""));
        assert!(json.contains("\"certHashSha256\""));
        assert!(json.contains("\"webtransport\""));
        assert!(json.contains("\"websocket\""));
        assert!(!json.contains("\"lastSeen\""));
        let back: ServerRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, rec);
    }

    #[test]
    fn heartbeat_untagged_bulk_and_one() {
        let one: HeartbeatRequest = serde_json::from_str(
            r#"{"host":"game1.xpilot.org","port":15345,"ip":"157.230.15.236","map":"Tournament"}"#,
        )
        .unwrap();
        let (items, _, bulk) = one.into_items(None).unwrap();
        assert!(!bulk);
        match &items[0] {
            HeartbeatItem::Upsert(s) => {
                assert_eq!(s.host, "game1.xpilot.org");
                assert_eq!(s.map, "Tournament");
            }
            _ => panic!("expected upsert"),
        }

        let bulk_req: HeartbeatRequest = serde_json::from_str(
            r#"{"source":"meta-udp-bridge","servers":[{"host":"a.example","port":15345,"ip":"1.2.3.4"}]}"#,
        )
        .unwrap();
        let (items, source, bulk) = bulk_req.into_items(None).unwrap();
        assert!(bulk);
        assert_eq!(source.as_deref(), Some("meta-udp-bridge"));
        assert_eq!(items.len(), 1);
    }
}
