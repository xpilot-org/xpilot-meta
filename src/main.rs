//! A modern, Rust-based reimagining of the XPilot meta server, compatible with
//! the classic meta protocol (see `docs/PROTOCOL.md`). Stateless by design.
//! Listens on the classic ports:
//!   UDP 5500  game-server registration/updates/removals
//!   UDP 4401  report queries
//!   TCP 4400  interactive user port
//!   TCP 4401  program port (list dump)
//!   TCP 4402  FAQ port
//!   TCP 4403  nick port (always empty)

mod probe;
mod protocol;
mod state;
mod text;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::task::JoinSet;

use protocol::*;
use state::Registry;

type Shared = Arc<Mutex<Registry>>;

struct Config {
    bind: Ipv4Addr,
    expire: Duration,
    server_port: u16,
    report_port: u16,
    user_port: u16,
    prog_port: u16,
    faq_port: u16,
    nick_port: u16,
    probe: bool,
    probe_interval: Duration,
    probe_timeout: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bind: Ipv4Addr::UNSPECIFIED,
            expire: Duration::from_secs(370),
            server_port: UDP_SERVER_PORT,
            report_port: UDP_REPORT_PORT,
            user_port: TCP_USER_PORT,
            prog_port: TCP_PROG_PORT,
            faq_port: TCP_FAQ_PORT,
            nick_port: TCP_NICK_PORT,
            probe: true,
            probe_interval: Duration::from_secs(60),
            probe_timeout: Duration::from_secs(2),
        }
    }
}

fn parse_args() -> Config {
    let mut c = Config::default();
    if let Ok(v) = std::env::var("XPILOT_META_EXPIRE") {
        if let Ok(n) = v.parse::<u64>() {
            c.expire = Duration::from_secs(n);
        }
    }
    if let Ok(v) = std::env::var("XPILOT_META_BIND") {
        if let Ok(a) = v.parse() {
            c.bind = a;
        }
    }
    if let Ok(v) = std::env::var("XPILOT_META_PROBE") {
        match v.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "no" | "off" => c.probe = false,
            "1" | "true" | "yes" | "on" => c.probe = true,
            _ => {}
        }
    }
    if let Ok(v) = std::env::var("XPILOT_META_PROBE_INTERVAL") {
        if let Ok(n) = v.parse::<u64>() {
            c.probe_interval = Duration::from_secs(n.max(1));
        }
    }
    if let Ok(v) = std::env::var("XPILOT_META_PROBE_TIMEOUT") {
        if let Ok(n) = v.parse::<u64>() {
            c.probe_timeout = Duration::from_secs(n.max(1));
        }
    }
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--expire" => {
                if let Some(v) = args.next() {
                    if let Ok(n) = v.parse::<u64>() {
                        c.expire = Duration::from_secs(n);
                    }
                }
            }
            "--bind" => {
                if let Some(v) = args.next() {
                    if let Ok(addr) = v.parse() {
                        c.bind = addr;
                    }
                }
            }
            "--probe" => c.probe = true,
            "--no-probe" => c.probe = false,
            "--probe-interval" => {
                if let Some(v) = args.next() {
                    if let Ok(n) = v.parse::<u64>() {
                        c.probe_interval = Duration::from_secs(n.max(1));
                    }
                }
            }
            "--probe-timeout" => {
                if let Some(v) = args.next() {
                    if let Ok(n) = v.parse::<u64>() {
                        c.probe_timeout = Duration::from_secs(n.max(1));
                    }
                }
            }
            "--help" | "-h" => {
                eprintln!(
                    "xpilot-meta [--expire SECONDS] [--bind IP]\n\
                     \t[--probe|--no-probe] [--probe-interval SECONDS] [--probe-timeout SECONDS]\n\
                     Env: XPILOT_META_EXPIRE, XPILOT_META_BIND, XPILOT_META_PROBE,\n\
                     \tXPILOT_META_PROBE_INTERVAL, XPILOT_META_PROBE_TIMEOUT"
                );
                std::process::exit(0);
            }
            other => eprintln!("ignoring unknown argument: {other}"),
        }
    }
    c
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let cfg = parse_args();
    let reg: Shared = Arc::new(Mutex::new(Registry::new(cfg.expire)));
    if let Ok(mut r) = reg.lock() {
        r.set_probe_enabled(cfg.probe);
    }

    // Background expiry sweep so report/list stay consistent even when idle.
    {
        let reg = reg.clone();
        let period = (cfg.expire / 4).max(Duration::from_secs(1));
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(period);
            loop {
                tick.tick().await;
                if let Ok(mut r) = reg.lock() {
                    r.clean();
                }
            }
        });
    }

    // Background reachability pinger: probe each registered server's advertised
    // address and list only those that reply. Ported from Piotr Kamisiński's
    // Python meta server (see src/probe.rs and README Credits).
    if cfg.probe {
        let reg = reg.clone();
        let interval = cfg.probe_interval;
        let timeout = cfg.probe_timeout;
        tokio::spawn(async move {
            // Tick often so newly registered servers are probed promptly;
            // `due_for_probe` enforces the per-server interval.
            let tick_period = interval.min(Duration::from_secs(2)).max(Duration::from_secs(1));
            let mut tick = tokio::time::interval(tick_period);
            loop {
                tick.tick().await;
                let due: Vec<(Ipv4Addr, i64)> = match reg.lock() {
                    Ok(r) => r.due_for_probe(interval),
                    Err(_) => continue,
                };
                if due.is_empty() {
                    continue;
                }
                let mut set: JoinSet<(Ipv4Addr, i64, Option<Duration>)> = JoinSet::new();
                for (ip, port) in due {
                    if !(1..=65535).contains(&port) {
                        // Un-probeable advertised port; mark unreachable.
                        if let Ok(mut r) = reg.lock() {
                            r.mark_probe(ip, port, None);
                        }
                        continue;
                    }
                    set.spawn(async move {
                        let target = SocketAddr::from((ip, port as u16));
                        let rtt = probe::probe_once(target, timeout).await;
                        (ip, port, rtt)
                    });
                }
                while let Some(res) = set.join_next().await {
                    if let Ok((ip, port, rtt)) = res {
                        if let Ok(mut r) = reg.lock() {
                            r.mark_probe(ip, port, rtt);
                        }
                    }
                }
            }
        });
    }

    let server = UdpSocket::bind((cfg.bind, cfg.server_port)).await?;
    let report = UdpSocket::bind((cfg.bind, cfg.report_port)).await?;
    let user = TcpListener::bind((cfg.bind, cfg.user_port)).await?;
    let prog = TcpListener::bind((cfg.bind, cfg.prog_port)).await?;
    let faq = TcpListener::bind((cfg.bind, cfg.faq_port)).await?;
    let nick = TcpListener::bind((cfg.bind, cfg.nick_port)).await?;

    eprintln!(
        "xpilot-meta listening (udp {} reg, udp {} report, tcp {} user, tcp {} prog, tcp {} faq, tcp {} nick); expire {}s",
        cfg.server_port, cfg.report_port, cfg.user_port, cfg.prog_port, cfg.faq_port, cfg.nick_port,
        cfg.expire.as_secs()
    );
    if cfg.probe {
        eprintln!(
            "reachability probing on: only servers that answer a contact probe are listed (interval {}s, timeout {}s)",
            cfg.probe_interval.as_secs(),
            cfg.probe_timeout.as_secs()
        );
    } else {
        eprintln!("reachability probing off: all registered servers are listed");
    }

    tokio::select! {
        r = udp_server_loop(server, reg.clone()) => r?,
        r = report_loop(report, reg.clone()) => r?,
        r = accept_loop(user, reg.clone(), Handler::User) => r?,
        r = accept_loop(prog, reg.clone(), Handler::Program) => r?,
        r = accept_loop(faq, reg.clone(), Handler::Faq) => r?,
        r = accept_loop(nick, reg.clone(), Handler::Nick) => r?,
        _ = tokio::signal::ctrl_c() => {},
    }
    Ok(())
}

fn ipv4_of(addr: SocketAddr) -> Ipv4Addr {
    match addr.ip() {
        std::net::IpAddr::V4(a) => a,
        std::net::IpAddr::V6(a) => a.to_ipv4().unwrap_or(Ipv4Addr::UNSPECIFIED),
    }
}

// ---- UDP 5500: registration ----------------------------------------------

async fn udp_server_loop(sock: UdpSocket, reg: Shared) -> std::io::Result<()> {
    let mut buf = vec![0u8; MAX_DATAGRAM];
    loop {
        let (n, from) = match sock.recv_from(&mut buf).await {
            Ok(v) => v,
            Err(_) => continue,
        };
        let text = sanitise(&buf[..n]);
        let ip = ipv4_of(from);
        if let Ok(mut r) = reg.lock() {
            r.apply_datagram(ip, from.port(), &text);
        }
    }
}

// ---- UDP 4401: report -----------------------------------------------------

async fn report_loop(sock: UdpSocket, reg: Shared) -> std::io::Result<()> {
    let mut buf = vec![0u8; MAX_REPORT];
    loop {
        let (n, from) = match sock.recv_from(&mut buf).await {
            Ok(v) => v,
            Err(_) => continue,
        };
        let text = sanitise(&buf[..n]);
        let reply = report_reply(&text, &reg);
        if let Some(body) = reply {
            // An empty datagram is a valid reply (e.g. a future time filter).
            let _ = sock.send_to(body.as_bytes(), from).await;
        }
    }
}

fn report_reply(text: &str, reg: &Shared) -> Option<String> {
    let line = text.lines().next().unwrap_or("");
    let mut it = line.split_whitespace();
    if it.next() != Some("report") {
        return None;
    }
    let arg = it.next()?;
    let mut r = reg.lock().ok()?;
    r.clean();
    if arg == "all" {
        Some(r.program_lines_since(None))
    } else if let Some(t) = arg.strip_prefix("time=") {
        Some(r.program_lines_after_wall(atoi(t)))
    } else {
        None
    }
}

// ---- TCP accept -----------------------------------------------------------

#[derive(Clone, Copy)]
enum Handler {
    User,
    Program,
    Faq,
    Nick,
}

async fn accept_loop(listener: TcpListener, reg: Shared, kind: Handler) -> std::io::Result<()> {
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(_) => continue,
        };
        let reg = reg.clone();
        tokio::spawn(async move {
            let _ = match kind {
                Handler::User => handle_user(stream, reg).await,
                Handler::Program => handle_program(stream, reg).await,
                Handler::Faq => handle_text(stream, text::FAQ).await,
                Handler::Nick => handle_text(stream, "").await,
            };
            let _ = peer;
        });
    }
}

// ---- TCP 4401: program port -----------------------------------------------

async fn handle_program(mut stream: TcpStream, reg: Shared) -> std::io::Result<()> {
    let body = {
        let mut r = reg.lock().map_err(|_| std::io::ErrorKind::Other)?;
        r.clean();
        r.program_lines()
    };
    stream.write_all(body.as_bytes()).await?;
    stream.shutdown().await
}

// ---- TCP 4402 / 4403: fixed text ------------------------------------------

async fn handle_text(mut stream: TcpStream, body: &str) -> std::io::Result<()> {
    if !body.is_empty() {
        stream.write_all(body.as_bytes()).await?;
    }
    stream.shutdown().await
}

// ---- TCP 4400: interactive ------------------------------------------------

async fn handle_user(mut stream: TcpStream, reg: Shared) -> std::io::Result<()> {
    stream.write_all(text::BANNER.as_bytes()).await?;
    let mut selected: Option<String> = None;
    let mut buf = [0u8; 2048];
    let mut pending: Vec<u8> = Vec::new();
    let deadline = Duration::from_secs(30 * 60);

    loop {
        let read = tokio::time::timeout(deadline, stream.read(&mut buf)).await;
        let n = match read {
            Ok(Ok(0)) | Err(_) => break, // EOF or idle timeout
            Ok(Ok(n)) => n,
            Ok(Err(_)) => break,
        };
        pending.extend_from_slice(&buf[..n]);

        // Process whole lines; wait for more bytes if no line yet. A CRLF (or
        // lone CR/LF) ends one line; Ctrl-D closes the session.
        while let Some(pos) = pending.iter().position(|&b| b == b'\n' || b == b'\r') {
            let raw: Vec<u8> = pending.drain(..=pos).collect();
            // consume any paired line terminators so CRLF is one line
            while matches!(pending.first(), Some(b'\r') | Some(b'\n')) {
                pending.remove(0);
            }
            if raw.first() == Some(&0x04) {
                return stream.shutdown().await;
            }
            let line = clean_telnet_line(&raw[..raw.len() - 1]);
            match dispatch(&line, &mut selected, &reg) {
                Response::Close => return stream.shutdown().await,
                Response::Reply(body) => {
                    if !body.is_empty() {
                        stream.write_all(body.as_bytes()).await?;
                    }
                    stream.write_all(b">").await?;
                }
            }
        }
    }
    Ok(())
}

enum Response {
    Reply(String),
    Close,
}

/// Strip telnet IAC option sequences, backspaces and leading whitespace, up to
/// the first control character, matching the classic `ClearTelnetLine`.
fn clean_telnet_line(bytes: &[u8]) -> String {
    const IAC: u8 = 0xff;
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\n' || c == b'\r' {
            break;
        }
        if c == IAC {
            // IAC + command [+ option]
            i += 1;
            if i < bytes.len() {
                if bytes[i] != IAC {
                    i += 1; // skip the option byte too
                }
                i += 1;
            }
            continue;
        }
        if c == 0x08 || c == 0x7f {
            out.pop();
            i += 1;
            continue;
        }
        if c > 0 && c < b' ' && c != b'\t' {
            i += 1; // ignore other control chars
            continue;
        }
        if out.is_empty() && (c == b' ' || c == b'\t') {
            i += 1; // ignore leading whitespace
            continue;
        }
        out.push(c);
        i += 1;
    }
    out.iter().map(|&b| b as char).collect()
}

fn dispatch(line: &str, selected: &mut Option<String>, reg: &Shared) -> Response {
    let lower = line.to_ascii_lowercase();
    let mut it = lower.splitn(2, |c| c == ' ' || c == '\t');
    let key = it.next().unwrap_or("");
    let arg = it.next().map(|s| s.trim()).filter(|s| !s.is_empty());

    if key.is_empty() {
        return Response::Reply(String::new());
    }
    if key.starts_with('\u{4}') {
        return Response::Close;
    }
    match key {
        "quit" | "exit" | "done" => Response::Close,
        "list" | "2list" => {
            let min = if key == "2list" { 1 } else { 0 };
            let r = reg.lock().unwrap();
            let body = if r.is_empty() {
                text::NO_SERVERS.to_string()
            } else {
                r.listing(min)
            };
            Response::Reply(body)
        }
        "server" => match arg {
            None => {
                let msg = match selected {
                    Some(h) => format!("{h}\r\n"),
                    None => "No server set yet\r\n".to_string(),
                };
                Response::Reply(msg)
            }
            Some(prefix) => {
                let r = reg.lock().unwrap();
                if let Some(host) = r.select(prefix) {
                    *selected = Some(host);
                }
                Response::Reply(String::new())
            }
        },
        "status" => {
            let msg = match selected {
                None => "No server set yet\r\n".to_string(),
                Some(host) => reg.lock().unwrap().status_of(host).unwrap_or_default(),
            };
            Response::Reply(msg)
        }
        "faq" => Response::Reply(text::FAQ.to_string()),
        "news" => Response::Reply(text::NEWS.to_string()),
        "nicks" => Response::Reply(String::new()),
        "nick" | "removenick" => Response::Reply(text::NICK_UNSUPPORTED.to_string()),
        "meta" => Response::Reply(String::new()), // operator commands disabled
        "help" => Response::Reply(help_text(arg).to_string()),
        _ => Response::Reply(String::new()),
    }
}

fn help_text(arg: Option<&str>) -> &'static str {
    match arg {
        None => text::HELP,
        Some(a) => {
            if a.starts_with("list") || a.starts_with("2list") {
                text::H_LIST
            } else if a.starts_with("server") {
                text::H_SERVER
            } else if a.starts_with("status") {
                text::H_STATUS
            } else if a.starts_with("quit") {
                text::H_QUIT
            } else if a.starts_with("news") {
                text::H_NEWS
            } else if a.starts_with("faq") {
                text::H_FAQ
            } else if a.starts_with("nicks") {
                text::H_NICKS
            } else if a.starts_with("help") {
                text::H_HELP
            } else {
                text::HELP
            }
        }
    }
}
