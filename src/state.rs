//! In-memory, stateless server registry.
//!
//! "Stateless" in the project sense: no nickname/player-name database and no
//! persistence. The only state is the set of game servers currently reporting,
//! held in memory, keyed by (source IP, advertised port).

use std::net::Ipv4Addr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::protocol::{self, atoi, clip};

/// One registered game server. Fields mirror the classic meta's `Server`.
#[derive(Clone, Debug)]
pub struct Server {
    pub ip: Ipv4Addr,   // source IP of the registration datagram
    pub ipname: String, // dotted-quad string, field 15 of a listing
    pub host: String,   // advertised hostname (field 1)
    pub port: i64,      // advertised port (field 2)
    pub version: String,
    pub users: i64,
    pub map: String,
    pub map_size: String,
    pub author: String,
    pub mode: String,
    pub bases: i64,
    pub fps: i64,
    pub players: String,
    pub sound: String,
    pub stime: i64,
    pub teams: i64,
    pub timing: i64,
    pub free: String,
    pub queue: i64,
    pub status: String,
    pub last_seen: Instant,
    pub last_seen_wall: SystemTime,
    // Reachability (see ServerPinger in src/probe.rs). `reachable` gates
    // listing when probing is enabled; it is carried across updates.
    pub reachable: bool,
    pub last_probe: Option<Instant>,
    pub rtt: Option<Duration>,
}

impl Server {
    fn new(ip: Ipv4Addr, port: i64) -> Self {
        Server {
            ip,
            ipname: ip.to_string(),
            host: String::new(),
            port,
            version: String::new(),
            users: 0,
            map: String::new(),
            map_size: String::new(),
            author: String::new(),
            mode: String::new(),
            bases: 0,
            fps: 0,
            players: String::new(),
            sound: "NA".to_string(),
            stime: 0,
            teams: -1,
            timing: -1,
            free: String::new(),
            queue: 0,
            status: String::new(),
            last_seen: Instant::now(),
            last_seen_wall: SystemTime::now(),
            reachable: false,
            last_probe: None,
            rtt: None,
        }
    }

    /// Program-port / report line (field separator `:`, bare `\n`, 18 fields).
    pub fn program_line(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}\n",
            self.version,
            self.host,
            self.port,
            self.users,
            self.map,
            self.map_size,
            self.author,
            self.mode,
            self.bases,
            self.fps,
            self.players,
            self.sound,
            self.stime,
            self.teams,
            self.timing,
            self.ipname,
            self.free,
            self.queue,
        )
    }

    /// Interactive `list` line (CRLF, fixed-width columns).
    pub fn listing_line(&self) -> String {
        format!(
            "{:<15}:{:<30}:{:<6}:{:<3}:{:<10}:{}\r\n",
            clip(&self.version, 15),
            clip(&self.host, 30),
            self.port,
            self.users,
            uptime(self.stime),
            self.map,
        )
    }
}

/// Classic uptime formatting: `NA`, `H.MM`, or `Nd H.MM`.
fn uptime(stime: i64) -> String {
    if stime <= 0 {
        return "NA".to_string();
    }
    let mut s = String::new();
    if stime > 86400 {
        s.push_str(&format!("{}d ", stime / 86400));
    }
    let hour = (stime % 86400) / 3600;
    let min = (stime % 3600) / 60;
    s.push_str(&format!("{}.{:02}", hour, min));
    s
}

pub struct Registry {
    servers: Vec<Server>,
    max_silent: Duration,
    // When true, only servers confirmed reachable by the pinger are listed.
    probe: bool,
}

impl Registry {
    pub fn new(max_silent: Duration) -> Self {
        Registry {
            servers: Vec::new(),
            max_silent,
            probe: false,
        }
    }

    /// Enable/disable reachability filtering of listings.
    pub fn set_probe_enabled(&mut self, enabled: bool) {
        self.probe = enabled;
    }

    /// A server is listable unless reachability filtering is on and it has not
    /// been confirmed reachable (new or currently-unreachable servers).
    fn listable(&self, s: &Server) -> bool {
        !self.probe || s.reachable
    }

    /// (ip, advertised port) of every server due for a reachability probe:
    /// never probed, or last probed more than `interval` ago.
    pub fn due_for_probe(&self, interval: Duration) -> Vec<(Ipv4Addr, i64)> {
        let now = Instant::now();
        self.servers
            .iter()
            .filter(|s| match s.last_probe {
                None => true,
                Some(t) => now.duration_since(t) >= interval,
            })
            .map(|s| (s.ip, s.port))
            .collect()
    }

    /// Record a probe result for (ip, port) if that server still exists.
    /// `rtt == Some` means a reply came back (reachable); `None` means timeout.
    pub fn mark_probe(&mut self, ip: Ipv4Addr, port: i64, rtt: Option<Duration>) {
        if let Some(i) = self.find_ip_port(ip, port) {
            let s = &mut self.servers[i];
            s.reachable = rtt.is_some();
            s.rtt = rtt;
            s.last_probe = Some(Instant::now());
        }
    }

    /// Drop servers not heard from within `max_silent`.
    pub fn clean(&mut self) {
        let max = self.max_silent;
        let now = Instant::now();
        self.servers
            .retain(|s| now.duration_since(s.last_seen) <= max);
    }

    fn find_ip_port(&self, ip: Ipv4Addr, port: i64) -> Option<usize> {
        self.servers
            .iter()
            .position(|s| s.ip == ip && s.port == port)
    }

    fn remove_ip_port(&mut self, ip: Ipv4Addr, port: i64) {
        if let Some(i) = self.find_ip_port(ip, port) {
            self.servers.remove(i);
        }
    }

    /// Insert ordered by domain (new entry before existing equal-domain ones),
    /// after dropping any entry with the same ip:port.
    fn insert(&mut self, s: Server) {
        self.remove_ip_port(s.ip, s.port);
        let d = protocol::domain(&s.host);
        let pos = self
            .servers
            .iter()
            .position(|e| protocol::domain(&e.host) >= d)
            .unwrap_or(self.servers.len());
        self.servers.insert(pos, s);
    }

    /// Program-port / report snapshot (already-cleaned callers).
    pub fn program_lines(&self) -> String {
        self.servers
            .iter()
            .filter(|s| self.listable(s))
            .map(|s| s.program_line())
            .collect()
    }

    pub fn program_lines_since(&self, since: Option<Instant>) -> String {
        let now = Instant::now();
        self.servers
            .iter()
            .filter(|s| self.listable(s))
            .filter(|s| match since {
                Some(t) => s.last_seen >= t,
                None => now.duration_since(s.last_seen) <= self.max_silent,
            })
            .map(|s| s.program_line())
            .collect()
    }

    /// Report-port snapshot for `report time=<unix seconds>`.
    pub fn program_lines_after_wall(&self, unix_secs: i64) -> String {
        self.servers
            .iter()
            .filter(|s| self.listable(s))
            .filter(|s| {
                let secs = s
                    .last_seen_wall
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                secs > unix_secs
            })
            .map(|s| s.program_line())
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.servers.is_empty()
    }

    /// Interactive `list`/`2list`.
    pub fn listing(&self, min_users: i64) -> String {
        self.servers
            .iter()
            .filter(|s| self.listable(s))
            .filter(|s| s.users >= min_users)
            .map(|s| s.listing_line())
            .collect()
    }

    pub fn status_of(&self, host: &str) -> Option<String> {
        self.servers
            .iter()
            .find(|s| s.host == host)
            .map(|s| s.status.clone())
    }

    /// Select the first server whose hostname starts with `prefix`.
    pub fn select(&self, prefix: &str) -> Option<String> {
        self.servers
            .iter()
            .find(|s| s.host.starts_with(prefix))
            .map(|s| s.host.clone())
    }

    /// Apply one sanitised registration/removal datagram from `src`.
    ///
    /// Returns nothing; malformed input is simply ignored (never a crash).
    pub fn apply_datagram(&mut self, src_ip: Ipv4Addr, src_port: u16, text: &str) {
        let src_port = src_port as i64;
        // `tmp` is the server being built/updated, held OUT of the registry
        // until the datagram is fully processed.
        let mut tmp: Option<Server> = None;
        let mut reinsert = true;

        let mut lines = text.split('\n').peekable();
        while let Some(raw_line) = lines.next() {
            let (verb, key, arg) = protocol::split_line(raw_line);
            if verb.is_empty() {
                continue;
            }

            if verb != "add" {
                // Removal: trust the source ip:port, not the hostname.
                self.remove_ip_port(src_ip, src_port);
                // Whatever we were building is irrelevant now.
                return;
            }

            match key {
                "status" => {
                    if let Some(s) = tmp.as_mut() {
                        // Status is the rest of the datagram, newline-terminated.
                        let mut rest = arg.to_string();
                        for more in lines.by_ref() {
                            rest.push('\n');
                            rest.push_str(more);
                        }
                        rest.push('\n');
                        s.status = rest;
                    }
                    break;
                }
                "server" => {
                    if tmp.is_some() {
                        // A second `server` line ends the datagram. If it names
                        // our own source port, treat it as a removal.
                        if tmp.as_ref().map(|s| s.port) == Some(src_port) {
                            reinsert = false;
                        }
                        break;
                    }
                    if arg.is_empty() {
                        return;
                    }
                    let name = arg.to_ascii_lowercase();
                    // Re-home an existing entry for this source, else create.
                    let existing = self
                        .find_ip_port(src_ip, src_port)
                        .map(|i| self.servers.remove(i));
                    let mut s = match existing {
                        Some(mut s) => {
                            s.last_seen = Instant::now();
                            s.last_seen_wall = SystemTime::now();
                            s
                        }
                        None => Server::new(src_ip, src_port),
                    };
                    // Hostname: dotted name as given, otherwise the source IP
                    // (we do not do a blocking reverse-DNS lookup).
                    s.host = if name.contains('.') {
                        name
                    } else {
                        src_ip.to_string()
                    };
                    tmp = Some(s);
                }
                _ => {
                    let s = match tmp.as_mut() {
                        Some(s) => s,
                        None => return, // key before any `add server`
                    };
                    apply_entry(self, key, arg, s);
                }
            }
        }

        let mut s = match tmp {
            Some(s) => s,
            None => return,
        };
        if !reinsert {
            return;
        }
        // Version gate (stock pre-4.5.1 refused).
        if protocol::version_refused(&s.version) {
            return;
        }
        s.last_seen = Instant::now();
        s.last_seen_wall = SystemTime::now();
        self.insert(s);
    }
}

/// `add <key> <arg>` for keys other than `server`/`status`.
fn apply_entry(reg: &mut Registry, key: &str, arg: &str, s: &mut Server) {
    let a = if arg.is_empty() { None } else { Some(arg) };
    match key {
        "users" => {
            s.users = a.map(atoi).unwrap_or(0);
            s.players.clear();
        }
        "bases" => s.bases = a.map(atoi).unwrap_or(0),
        "fps" => s.fps = a.map(atoi).unwrap_or(0),
        "port" => {
            let new_port = a.map(atoi).unwrap_or(0);
            if new_port != s.port {
                reg.remove_ip_port(s.ip, new_port);
            }
            s.port = new_port;
        }
        "teams" => s.teams = a.map(atoi).unwrap_or(0),
        "timing" => s.timing = a.map(atoi).unwrap_or(0),
        "queue" => s.queue = a.map(atoi).unwrap_or(0),
        "stime" => s.stime = a.map(atoi).unwrap_or(0),
        "version" => s.version = protocol::normalise_version(a),
        "mode" => s.mode = a.map(|x| clip(x, 30)).unwrap_or_default(),
        "map" => s.map = a.map(|x| clip(x, 30)).unwrap_or_default(),
        "sizeMap" => s.map_size = a.map(|x| clip(x, 10)).unwrap_or_default(),
        "author" => s.author = a.map(|x| clip(x, 40)).unwrap_or_default(),
        "players" => s.players = a.map(|x| clip(x, 1024)).unwrap_or_default(),
        "sound" => s.sound = a.map(|x| clip(x, 10)).unwrap_or_else(|| "no".to_string()),
        "free" => s.free = a.map(|x| clip(x, 50)).unwrap_or_default(),
        _ => {} // unknown keys ignored
    }
}
