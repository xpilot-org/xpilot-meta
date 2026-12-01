//! Compat bridge: poll the classic meta program port and mirror the live
//! server table to the Cloudflare Worker HTTPS API.
//!
//! The classic daemon on `meta.xpilot.org` is never modified. This process
//! only *reads* TCP 4401 and POSTs to `/v1/heartbeat` with a shared bearer
//! token. For `game1.xpilot.org` it also attaches `xpilot-edge` transports
//! from `/info`.

use std::io::Read;
use std::net::TcpStream;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::Deserialize;
use xpilot_meta_api::{parse_program_listing, ServerRecord, Transports};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EdgeInfo {
    webtransport: Option<String>,
    #[serde(rename = "certHashSha256")]
    cert_hash_sha256: Option<String>,
    wss: Option<String>,
    websocket: Option<String>,
    #[serde(default)]
    game_ports: Vec<i64>,
    #[serde(default)]
    games: Vec<EdgeGame>,
    game_addr: Option<String>,
    host: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EdgeGame {
    port: Option<i64>,
}

struct Config {
    meta_tcp: String,
    heartbeat_url: String,
    proxy_token: String,
    edge_info_url: String,
    interval: Duration,
    source: String,
}

impl Config {
    fn from_env() -> Result<Self> {
        let interval_secs = std::env::var("BRIDGE_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(15u64)
            .clamp(5, 120);
        let proxy_token = std::env::var("PROXY_TOKEN")
            .context("PROXY_TOKEN is required (see /etc/xpilot-meta-bridge.env)")?;
        if proxy_token.trim().is_empty() {
            anyhow::bail!("PROXY_TOKEN is empty");
        }
        Ok(Self {
            meta_tcp: std::env::var("META_TCP").unwrap_or_else(|_| "127.0.0.1:4401".into()),
            heartbeat_url: std::env::var("HEARTBEAT_URL")
                .unwrap_or_else(|_| "https://meta2.xpilot.org/v1/heartbeat".into()),
            proxy_token,
            edge_info_url: std::env::var("EDGE_INFO_URL")
                .unwrap_or_else(|_| "https://127.0.0.1:4433/info".into()),
            interval: Duration::from_secs(interval_secs),
            source: std::env::var("BRIDGE_SOURCE").unwrap_or_else(|_| "meta-udp-bridge".into()),
        })
    }
}

fn main() -> Result<()> {
    let cfg = Config::from_env()?;
    eprintln!(
        "xpilot-meta-bridge: polling {} every {}s -> {}",
        cfg.meta_tcp,
        cfg.interval.as_secs(),
        cfg.heartbeat_url
    );
    loop {
        let started = Instant::now();
        match sync_once(&cfg) {
            Ok(n) => eprintln!(
                "mirrored {n} servers in {}ms",
                started.elapsed().as_millis()
            ),
            Err(e) => eprintln!("sync error: {e:#}"),
        }
        let spent = started.elapsed();
        if spent < cfg.interval {
            std::thread::sleep(cfg.interval - spent);
        }
    }
}

fn sync_once(cfg: &Config) -> Result<usize> {
    let listing = fetch_listing(&cfg.meta_tcp)?;
    let mut servers = parse_program_listing(&listing).context("parse classic listing")?;
    match fetch_edge_info(&cfg.edge_info_url) {
        Ok(info) => attach_transports(&mut servers, &info),
        Err(e) => {
            eprintln!("edge /info unavailable ({e:#}); publishing listing without transports")
        }
    }
    post_heartbeat(cfg, &servers)?;
    Ok(servers.len())
}

fn fetch_listing(addr: &str) -> Result<String> {
    let mut stream = TcpStream::connect_timeout(
        &addr.parse().context("META_TCP is not host:port")?,
        Duration::from_secs(5),
    )
    .with_context(|| format!("connect {addr}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .with_context(|| format!("read {addr}"))?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn fetch_edge_info(url: &str) -> Result<EdgeInfo> {
    // The sidecar currently serves /info with a short-lived self-signed
    // certificate, so we use curl -k against a loopback/known URL only.
    let output = Command::new("curl")
        .args(["-skS", "--max-time", "8", "--fail", url])
        .output()
        .context("spawn curl for edge /info")?;
    if !output.status.success() {
        anyhow::bail!(
            "curl {url} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    serde_json::from_slice(&output.stdout).context("decode edge /info JSON")
}

fn attach_transports(servers: &mut [ServerRecord], info: &EdgeInfo) {
    let mut ports: Vec<i64> = info.game_ports.clone();
    for g in &info.games {
        if let Some(p) = g.port {
            if !ports.contains(&p) {
                ports.push(p);
            }
        }
    }
    if ports.is_empty() {
        ports.extend([15345, 15346]);
    }
    let host = info
        .host
        .as_deref()
        .unwrap_or("game1.xpilot.org")
        .to_ascii_lowercase();
    let ip = info.game_addr.as_deref();
    let transports = Transports {
        webtransport: info.webtransport.clone(),
        cert_hash_sha256: info.cert_hash_sha256.clone(),
        websocket: info.websocket.clone().or_else(|| info.wss.clone()),
    }
    .sanitized();
    let Some(transports) = transports else {
        return;
    };
    for rec in servers.iter_mut() {
        let host_match = rec.host.eq_ignore_ascii_case(&host);
        let ip_match = ip.map(|i| rec.ip == i).unwrap_or(false);
        if (host_match || ip_match) && ports.contains(&rec.port) {
            rec.transports = Some(transports.clone());
        }
    }
}

fn post_heartbeat(cfg: &Config, servers: &[ServerRecord]) -> Result<()> {
    let mut slim = Vec::with_capacity(servers.len());
    for s in servers {
        // lastSeen / expiresAt are assigned by the Worker; don't send them.
        let mut rec = s.clone();
        rec.last_seen = None;
        rec.expires_at = None;
        slim.push(rec);
    }
    let body = serde_json::json!({
        "source": cfg.source,
        "servers": slim,
    });
    let resp = ureq::post(&cfg.heartbeat_url)
        .set(
            "Authorization",
            &format!("Bearer {}", cfg.proxy_token.trim()),
        )
        .set("Content-Type", "application/json")
        .set("User-Agent", "xpilot-meta-bridge/0.1")
        .timeout(Duration::from_secs(15))
        .send_json(body)
        .map_err(|e| anyhow::anyhow!("POST {}: {e}", cfg.heartbeat_url))?;
    let status = resp.status();
    if !(200..300).contains(&status) {
        let text = resp.into_string().unwrap_or_default();
        anyhow::bail!("POST {} returned {status}: {text}", cfg.heartbeat_url);
    }
    let _ = now_ms();
    Ok(())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
