//! Cloudflare Worker front door for the XPilot HTTPS meta API.
//!
//! A single SQLite-backed Durable Object (`MetaDirectory`) holds the live
//! server table so deploys and evictions never blank the list. Alarms expire
//! stale rows after the configured TTL (default 370s).

use std::time::Duration;

use serde::Deserialize;
use wasm_bindgen::JsValue;
use worker::*;
use xpilot_meta_api::{
    notices_from_env, parse_bearer, parse_ttl_secs, rfc3339_secs, server_id, token_eq,
    DirectoryList, HeartbeatItem, HeartbeatRequest, HeartbeatResponse, ServerRecord, Transports,
    AUDIENCE_CLIENT, AUDIENCE_SERVER,
};

const MAX_BODY_BYTES: usize = 64 * 1024;
const ALARM_EVERY: Duration = Duration::from_secs(30);

fn cors() -> Cors {
    Cors::new()
        .with_origins(["*"])
        .with_methods([Method::Get, Method::Post, Method::Options, Method::Head])
        .with_allowed_headers(["content-type", "authorization", "accept"])
        .with_max_age(86_400)
}

fn apply_cors(resp: Result<Response>) -> Result<Response> {
    resp.and_then(|r| r.with_cors(&cors()))
}

fn json_response(status: u16, value: &impl serde::Serialize) -> Result<Response> {
    let mut resp = Response::from_json(value)?.with_status(status);
    resp.headers_mut()
        .set("content-type", "application/json; charset=utf-8")?;
    Ok(resp)
}

fn error_json(status: u16, message: &str) -> Result<Response> {
    json_response(status, &serde_json::json!({ "error": message }))
}

#[worker::event(fetch, respond_with_errors)]
pub async fn main(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    apply_cors(handle(req, env).await)
}

async fn handle(req: Request, env: Env) -> Result<Response> {
    let path = req.path();
    let method = req.method();

    if method == Method::Options {
        return Response::empty()?.with_cors(&cors());
    }

    if path == "/healthz" || path == "/healthz/" {
        // Also poke the DO so a cold object is created and we know storage is reachable.
        return forward(req, &env).await;
    }

    match (method, path.as_str()) {
        (Method::Get | Method::Head, "/") => json_response(
            200,
            &serde_json::json!({
                "service": "xpilot-meta",
                "docs": "https://github.com/xpilot-org/xpilot-meta/blob/main/docs/HTTPS-API.md",
                "endpoints": ["/healthz", "/v1/servers.json", "/v1/heartbeat"],
            }),
        ),
        (Method::Get | Method::Head, "/v1/servers.json") => {
            // Notices are applied here in the front door so a warm Durable
            // Object isolate (kept alive by the 30s expiry alarm) cannot
            // serve a pre-deploy script that predates the notices field.
            attach_notices(
                forward(req, &env).await?,
                &env,
                AUDIENCE_CLIENT,
                Some("public, max-age=5"),
            )
            .await
        }
        (Method::Post, "/v1/heartbeat") => heartbeat(req, &env).await,
        (Method::Get | Method::Head, "/v1/heartbeat") => {
            error_json(405, "POST JSON heartbeats to this path")
        }
        _ => error_json(404, "not found"),
    }
}

async fn forward(req: Request, env: &Env) -> Result<Response> {
    let namespace = env.durable_object("META")?;
    let stub = namespace.id_from_name("directory")?.get_stub()?;
    stub.fetch_with_request(req).await
}

async fn heartbeat(mut req: Request, env: &Env) -> Result<Response> {
    let connecting_ip = req
        .headers()
        .get("cf-connecting-ip")?
        .or_else(|| req.headers().get("CF-Connecting-IP").ok().flatten());
    let authorization = req.headers().get("authorization")?;
    let configured = env.secret("PROXY_TOKEN").ok().map(|s| s.to_string());
    let presented = parse_bearer(authorization.as_deref());

    let proxy_ok = match (configured.as_deref(), presented) {
        (Some(expected), Some(got)) if !expected.is_empty() && token_eq(got, expected) => true,
        (Some(_), Some(_)) => {
            return error_json(401, "invalid bearer token");
        }
        _ => false,
    };

    let bytes = req.bytes().await?;
    if bytes.len() > MAX_BODY_BYTES {
        return error_json(413, "heartbeat body too large");
    }
    let parsed: HeartbeatRequest = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(e) => return error_json(400, &format!("invalid JSON: {e}")),
    };
    let (items, _source, is_bulk) = match parsed.into_items(connecting_ip.as_deref()) {
        Ok(v) => v,
        Err(e) => return error_json(400, &e),
    };

    if is_bulk && !proxy_ok {
        return error_json(
            401,
            "bulk heartbeats require a valid Authorization: Bearer token",
        );
    }
    if !proxy_ok {
        for item in &items {
            let ip = match item {
                HeartbeatItem::Upsert(s) => s.ip.as_str(),
                HeartbeatItem::Remove { ip, .. } => ip.as_str(),
            };
            match connecting_ip.as_deref() {
                Some(peer) if peer == ip => {}
                Some(_) => {
                    return error_json(
                        403,
                        "source IP must match the advertised server ip (or use the proxy token)",
                    );
                }
                None => {
                    return error_json(401, "missing client IP and no proxy token");
                }
            }
        }
    }

    // Forward a sanitized body to the Durable Object (already authorized).
    let forwarded = serde_json::json!({ "items": items_as_json(&items) });
    let url = req.url()?;
    let mut init = worker::RequestInit::new();
    init.with_method(Method::Post);
    init.with_body(Some(JsValue::from_str(&forwarded.to_string())));
    let headers = worker::Headers::new();
    headers.set("content-type", "application/json")?;
    headers.set("x-meta-authorized", "1")?;
    init.with_headers(headers);
    // Preserve the path so the DO can route.
    let do_url = format!("https://directory.internal{}/v1/heartbeat", {
        // path already ends without query for this route
        ""
    });
    let _ = url;
    let do_req = Request::new_with_init(&format!("{do_url}"), &init)?;
    attach_notices(forward(do_req, env).await?, env, AUDIENCE_SERVER, None).await
}

/// Overlay the audience-filtered `notices` array onto a JSON object body.
///
/// The Durable Object also attaches notices once it is running the new
/// class, but the front door always overwrites the field so clients see
/// the current `NOTICES_JSON` immediately after a deploy.
async fn attach_notices(
    mut resp: Response,
    env: &Env,
    audience: &str,
    cache_control: Option<&str>,
) -> Result<Response> {
    let status = resp.status_code();
    if !(200..300).contains(&status) {
        return Ok(resp);
    }
    let mut body: serde_json::Value = resp.json().await?;
    if !body.is_object() {
        return json_response(status, &body);
    }
    let raw = env.var("NOTICES_JSON").ok().map(|v| v.to_string());
    let notices = notices_from_env(raw.as_deref(), audience, now_ms());
    body["notices"] = serde_json::to_value(&notices).unwrap_or_else(|_| serde_json::json!([]));
    let mut out = json_response(status, &body)?;
    if let Some(cc) = cache_control {
        out.headers_mut().set("cache-control", cc)?;
    }
    Ok(out)
}

fn items_as_json(items: &[HeartbeatItem]) -> serde_json::Value {
    let arr: Vec<serde_json::Value> = items
        .iter()
        .map(|item| match item {
            HeartbeatItem::Upsert(s) => serde_json::json!({ "upsert": s }),
            HeartbeatItem::Remove { ip, port } => {
                serde_json::json!({ "remove": { "ip": ip, "port": port } })
            }
        })
        .collect();
    serde_json::Value::Array(arr)
}

#[durable_object]
pub struct MetaDirectory {
    state: State,
    env: Env,
    sql: worker::SqlStorage,
}

impl DurableObject for MetaDirectory {
    fn new(state: State, env: Env) -> Self {
        let sql = state.storage().sql();
        sql.exec(
            "CREATE TABLE IF NOT EXISTS servers (
                id TEXT PRIMARY KEY NOT NULL,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                ip TEXT NOT NULL,
                version TEXT NOT NULL DEFAULT '',
                users INTEGER NOT NULL DEFAULT 0,
                map TEXT NOT NULL DEFAULT '',
                map_size TEXT NOT NULL DEFAULT '',
                author TEXT NOT NULL DEFAULT '',
                mode TEXT NOT NULL DEFAULT '',
                bases INTEGER NOT NULL DEFAULT 0,
                fps INTEGER NOT NULL DEFAULT 0,
                players TEXT NOT NULL DEFAULT '',
                sound TEXT NOT NULL DEFAULT '',
                stime INTEGER NOT NULL DEFAULT 0,
                teams INTEGER NOT NULL DEFAULT -1,
                timing INTEGER NOT NULL DEFAULT -1,
                free TEXT NOT NULL DEFAULT '',
                queue INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT '',
                transports_json TEXT,
                last_seen_ms INTEGER NOT NULL,
                expires_at_ms INTEGER NOT NULL,
                source TEXT
            );",
            None,
        )
        .expect("create servers table");
        sql.exec(
            "CREATE INDEX IF NOT EXISTS servers_expires ON servers(expires_at_ms);",
            None,
        )
        .expect("create expiry index");
        Self { state, env, sql }
    }

    async fn fetch(&self, mut req: Request) -> Result<Response> {
        let path = req.path();
        match (req.method(), path.as_str()) {
            (Method::Get | Method::Head, "/healthz")
            | (Method::Get | Method::Head, "/healthz/") => {
                self.expire_now()?;
                self.ensure_alarm().await?;
                let count = self.active_count()?;
                json_response(
                    200,
                    &serde_json::json!({
                        "ok": true,
                        "service": "xpilot-meta",
                        "storage": "durable-object",
                        "count": count,
                    }),
                )
            }
            (Method::Get | Method::Head, "/v1/servers.json") => {
                self.expire_now()?;
                self.ensure_alarm().await?;
                let servers = self.list_active()?;
                let now = now_ms();
                let meta = self
                    .env
                    .var("META_NAME")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|_| "meta2.xpilot.org".into());
                let body = DirectoryList {
                    meta,
                    updated_at: rfc3339_secs(now),
                    count: servers.len(),
                    servers,
                    notices: self.notices_for(AUDIENCE_CLIENT, now),
                };
                let mut resp = json_response(200, &body)?;
                resp.headers_mut()
                    .set("cache-control", "public, max-age=5")?;
                Ok(resp)
            }
            (Method::Post, "/v1/heartbeat") => {
                if req.headers().get("x-meta-authorized")? != Some("1".into()) {
                    return error_json(
                        500,
                        "heartbeat must be authorized by the Worker front door",
                    );
                }
                let body = req.bytes().await?;
                let parsed: DoHeartbeat = match serde_json::from_slice(&body) {
                    Ok(v) => v,
                    Err(e) => return error_json(400, &format!("invalid DO payload: {e}")),
                };
                let now = now_ms();
                let ttl_ms = (self.ttl_secs() as i64).saturating_mul(1000);
                let mut upserted = 0usize;
                let mut removed = 0usize;
                for item in parsed.items {
                    match item {
                        DoItem::Upsert { upsert } => {
                            self.upsert(upsert, now, ttl_ms)?;
                            upserted += 1;
                        }
                        DoItem::Remove { remove } => {
                            if self.remove(&remove.ip, remove.port)? {
                                removed += 1;
                            }
                        }
                    }
                }
                self.ensure_alarm().await?;
                json_response(
                    200,
                    &HeartbeatResponse {
                        ok: true,
                        upserted,
                        removed,
                        notices: self.notices_for(AUDIENCE_SERVER, now),
                    },
                )
            }
            _ => error_json(404, "not found"),
        }
    }

    async fn alarm(&self) -> Result<Response> {
        let dropped = self.expire_now().unwrap_or(0);
        self.state.storage().set_alarm(ALARM_EVERY).await?;
        json_response(200, &serde_json::json!({ "expired": dropped }))
    }
}

impl MetaDirectory {
    fn ttl_secs(&self) -> u64 {
        let raw = self.env.var("SERVER_TTL_SECS").ok().map(|v| v.to_string());
        parse_ttl_secs(raw.as_deref())
    }

    fn notices_for(&self, audience: &str, now: i64) -> Vec<xpilot_meta_api::Notice> {
        let raw = self.env.var("NOTICES_JSON").ok().map(|v| v.to_string());
        notices_from_env(raw.as_deref(), audience, now)
    }

    async fn ensure_alarm(&self) -> Result<()> {
        if self.state.storage().get_alarm().await?.is_none() {
            self.state.storage().set_alarm(ALARM_EVERY).await?;
        }
        Ok(())
    }

    fn expire_now(&self) -> Result<usize> {
        let now = now_ms();
        self.sql.exec(
            "DELETE FROM servers WHERE expires_at_ms <= ?;",
            vec![now.into()],
        )?;
        // SQLite's changes() is the number of rows modified by the last statement.
        let rows: Vec<CountRow> = self.sql.exec("SELECT changes() AS n;", None)?.to_array()?;
        Ok(rows.first().map(|r| r.n as usize).unwrap_or(0))
    }

    fn active_count(&self) -> Result<usize> {
        let now = now_ms();
        let rows: Vec<CountRow> = self
            .sql
            .exec(
                "SELECT COUNT(*) AS n FROM servers WHERE expires_at_ms > ?;",
                vec![now.into()],
            )?
            .to_array()?;
        Ok(rows.first().map(|r| r.n as usize).unwrap_or(0))
    }

    fn list_active(&self) -> Result<Vec<ServerRecord>> {
        let now = now_ms();
        let rows: Vec<ServerRow> = self
            .sql
            .exec(
                "SELECT host, port, ip, version, users, map, map_size, author, mode,
                        bases, fps, players, sound, stime, teams, timing, free, queue,
                        status, transports_json, last_seen_ms, expires_at_ms, source
                 FROM servers
                 WHERE expires_at_ms > ?
                 ORDER BY host COLLATE NOCASE, port, ip;",
                vec![now.into()],
            )?
            .to_array()?;
        Ok(rows.into_iter().map(ServerRow::into_record).collect())
    }

    fn upsert(&self, rec: ServerRecord, now_ms_value: i64, ttl_ms: i64) -> Result<()> {
        let expires = now_ms_value.saturating_add(ttl_ms);
        let id = server_id(&rec.ip, rec.port);
        let transports = rec
            .transports
            .as_ref()
            .map(|t| serde_json::to_string(t).unwrap_or_default())
            .filter(|s| s != "null" && s != "{}");
        let source = rec.source.clone().unwrap_or_default();
        self.sql.exec(
            "INSERT INTO servers (
                id, host, port, ip, version, users, map, map_size, author, mode,
                bases, fps, players, sound, stime, teams, timing, free, queue, status,
                transports_json, last_seen_ms, expires_at_ms, source
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                host=excluded.host,
                port=excluded.port,
                ip=excluded.ip,
                version=excluded.version,
                users=excluded.users,
                map=excluded.map,
                map_size=excluded.map_size,
                author=excluded.author,
                mode=excluded.mode,
                bases=excluded.bases,
                fps=excluded.fps,
                players=excluded.players,
                sound=excluded.sound,
                stime=excluded.stime,
                teams=excluded.teams,
                timing=excluded.timing,
                free=excluded.free,
                queue=excluded.queue,
                status=excluded.status,
                transports_json=CASE
                    WHEN excluded.transports_json IS NULL OR excluded.transports_json = ''
                    THEN servers.transports_json
                    ELSE excluded.transports_json
                END,
                last_seen_ms=excluded.last_seen_ms,
                expires_at_ms=excluded.expires_at_ms,
                source=CASE
                    WHEN excluded.source IS NULL OR excluded.source = ''
                    THEN servers.source
                    ELSE excluded.source
                END;",
            vec![
                id.into(),
                rec.host.into(),
                rec.port.into(),
                rec.ip.into(),
                rec.version.into(),
                rec.users.into(),
                rec.map.into(),
                rec.map_size.into(),
                rec.author.into(),
                rec.mode.into(),
                rec.bases.into(),
                rec.fps.into(),
                rec.players.into(),
                rec.sound.into(),
                rec.stime.into(),
                rec.teams.into(),
                rec.timing.into(),
                rec.free.into(),
                rec.queue.into(),
                rec.status.into(),
                transports.unwrap_or_default().into(),
                now_ms_value.into(),
                expires.into(),
                source.into(),
            ],
        )?;
        Ok(())
    }

    fn remove(&self, ip: &str, port: i64) -> Result<bool> {
        let id = server_id(ip, port);
        self.sql
            .exec("DELETE FROM servers WHERE id = ?;", vec![id.into()])?;
        let rows: Vec<CountRow> = self.sql.exec("SELECT changes() AS n;", None)?.to_array()?;
        Ok(rows.first().map(|r| r.n > 0).unwrap_or(false))
    }
}

#[derive(Debug, Deserialize)]
struct DoHeartbeat {
    items: Vec<DoItem>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum DoItem {
    Upsert { upsert: ServerRecord },
    Remove { remove: RemoveKey },
}

#[derive(Debug, Deserialize)]
struct RemoveKey {
    ip: String,
    port: i64,
}

#[derive(Debug, Deserialize)]
struct CountRow {
    n: i64,
}

#[derive(Debug, Deserialize)]
struct ServerRow {
    host: String,
    port: i64,
    ip: String,
    version: String,
    users: i64,
    map: String,
    map_size: String,
    author: String,
    mode: String,
    bases: i64,
    fps: i64,
    players: String,
    sound: String,
    stime: i64,
    teams: i64,
    timing: i64,
    free: String,
    queue: i64,
    status: String,
    transports_json: Option<String>,
    last_seen_ms: i64,
    expires_at_ms: i64,
    source: Option<String>,
}

impl ServerRow {
    fn into_record(self) -> ServerRecord {
        let transports = self
            .transports_json
            .as_deref()
            .filter(|s| !s.is_empty())
            .and_then(|s| serde_json::from_str::<Transports>(s).ok());
        ServerRecord {
            host: self.host,
            port: self.port,
            ip: self.ip,
            version: self.version,
            users: self.users,
            map: self.map,
            map_size: self.map_size,
            author: self.author,
            mode: self.mode,
            bases: self.bases,
            fps: self.fps,
            players: self.players,
            sound: self.sound,
            stime: self.stime,
            teams: self.teams,
            timing: self.timing,
            free: self.free,
            queue: self.queue,
            status: self.status,
            transports,
            last_seen: Some(self.last_seen_ms),
            expires_at: Some(self.expires_at_ms),
            source: self.source.filter(|s| !s.is_empty()),
        }
    }
}

fn now_ms() -> i64 {
    Date::now().as_millis() as i64
}
