use std::collections::BTreeMap;

use crate::types::ServerRecord;

/// Classic meta expiry: a game server is dropped after 370s of silence
/// (just over the typical 5-minute heartbeat interval).
pub const DEFAULT_TTL_SECS: u64 = 370;

/// Stable identity for a registered server: advertised IPv4 + contact port.
pub fn server_id(ip: &str, port: i64) -> String {
    format!("{ip}:{port}")
}

/// In-memory directory used by unit tests (and as the reference for the
/// Durable Object's upsert / expiry rules).
#[derive(Debug, Default, Clone)]
pub struct MemoryDirectory {
    servers: BTreeMap<String, ServerRecord>,
    ttl_ms: i64,
}

impl MemoryDirectory {
    pub fn new(ttl_secs: u64) -> Self {
        Self {
            servers: BTreeMap::new(),
            ttl_ms: (ttl_secs.max(1) as i64).saturating_mul(1000),
        }
    }

    pub fn ttl_ms(&self) -> i64 {
        self.ttl_ms
    }

    pub fn upsert(&mut self, mut rec: ServerRecord, now_ms: i64) -> ServerRecord {
        rec.last_seen = Some(now_ms);
        rec.expires_at = Some(now_ms.saturating_add(self.ttl_ms));
        let id = server_id(&rec.ip, rec.port);
        // Preserve transports if a later heartbeat omits them (e.g. a
        // plain UDP mirror refresh after an earlier edge /info attach).
        if rec.transports.is_none() {
            if let Some(prev) = self.servers.get(&id) {
                rec.transports = prev.transports.clone();
            }
        }
        self.servers.insert(id, rec.clone());
        rec
    }

    pub fn remove(&mut self, ip: &str, port: i64) -> bool {
        self.servers.remove(&server_id(ip, port)).is_some()
    }

    /// Drop expired entries. Returns the number of rows removed.
    pub fn expire(&mut self, now_ms: i64) -> usize {
        let before = self.servers.len();
        self.servers
            .retain(|_, rec| rec.expires_at.unwrap_or(0) > now_ms);
        before - self.servers.len()
    }

    pub fn list(&self, now_ms: i64) -> Vec<ServerRecord> {
        let mut out: Vec<ServerRecord> = self
            .servers
            .values()
            .filter(|rec| rec.expires_at.unwrap_or(0) > now_ms)
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            a.host
                .cmp(&b.host)
                .then(a.port.cmp(&b.port))
                .then(a.ip.cmp(&b.ip))
        });
        out
    }

    pub fn len(&self) -> usize {
        self.servers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.servers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Transports;

    fn rec(host: &str, ip: &str, port: i64) -> ServerRecord {
        ServerRecord {
            host: host.into(),
            port,
            ip: ip.into(),
            version: "4.5.5".into(),
            users: 0,
            map: "Tournament".into(),
            map_size: "80x80".into(),
            author: "Ken".into(),
            mode: "ok".into(),
            bases: 9,
            fps: 14,
            players: String::new(),
            sound: "yes".into(),
            stime: 10,
            teams: 0,
            timing: 0,
            free: "=9".into(),
            queue: 0,
            status: String::new(),
            transports: None,
            last_seen: None,
            expires_at: None,
            source: Some("test".into()),
        }
    }

    #[test]
    fn upsert_and_list() {
        let mut dir = MemoryDirectory::new(370);
        let now = 1_000_000;
        dir.upsert(rec("game1.xpilot.org", "157.230.15.236", 15345), now);
        dir.upsert(rec("game1.xpilot.org", "157.230.15.236", 15346), now);
        let list = dir.list(now);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].port, 15345);
        assert_eq!(list[1].port, 15346);
        assert_eq!(list[0].expires_at, Some(now + 370_000));
    }

    #[test]
    fn later_heartbeat_resets_ttl_and_keeps_transports() {
        let mut dir = MemoryDirectory::new(370);
        let now = 1_000_000;
        let mut first = rec("game1.xpilot.org", "157.230.15.236", 15346);
        first.transports = Some(Transports {
            webtransport: Some("https://game1.xpilot.org:4433/udp".into()),
            cert_hash_sha256: Some("abc=".into()),
            websocket: Some("wss://game1.xpilot.org:4433/udp".into()),
        });
        dir.upsert(first, now);
        let second = rec("game1.xpilot.org", "157.230.15.236", 15346);
        dir.upsert(second, now + 60_000);
        let listed = dir.list(now + 60_000);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].expires_at, Some(now + 60_000 + 370_000));
        assert_eq!(
            listed[0]
                .transports
                .as_ref()
                .unwrap()
                .webtransport
                .as_deref(),
            Some("https://game1.xpilot.org:4433/udp")
        );
    }

    #[test]
    fn expire_drops_stale_and_keeps_fresh() {
        let mut dir = MemoryDirectory::new(10);
        dir.upsert(rec("old.example", "1.1.1.1", 15345), 0);
        dir.upsert(rec("new.example", "2.2.2.2", 15345), 8_000);
        assert_eq!(dir.expire(10_000), 1);
        let list = dir.list(10_000);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].host, "new.example");
        // Exactly at expiry the entry is already unlisted (expires_at is exclusive).
        dir.upsert(rec("edge.example", "3.3.3.3", 15345), 0);
        assert!(dir.list(10_000).iter().all(|s| s.host != "edge.example"));
    }

    #[test]
    fn remove_by_ip_port() {
        let mut dir = MemoryDirectory::new(370);
        dir.upsert(rec("a.example", "1.2.3.4", 15345), 0);
        assert!(dir.remove("1.2.3.4", 15345));
        assert!(!dir.remove("1.2.3.4", 15345));
        assert!(dir.list(0).is_empty());
    }
}
