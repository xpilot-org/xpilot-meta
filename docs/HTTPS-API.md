# XPilot HTTPS meta API

This is the public protocol for the stateful Cloudflare Worker + Durable
Object meta at **`https://meta2.xpilot.org`**. Legacy desktop clients and
game servers keep talking raw TCP/UDP to **`meta.xpilot.org`**
(`45.55.104.252`, DNS-only). A small compat bridge on the BeoCloud
droplet reads the classic program port and mirrors every live server into
this API, so the two names stay in sync during the 3–6 month UDP sunset.

New clients and servers should try HTTPS against both names and fail over
from one to the other:

1. `https://meta.xpilot.org` (will speak this API after UDP end-of-life,
   when the same Worker is bound to that hostname)
2. `https://meta2.xpilot.org` (this API, today)

During the transition `meta.xpilot.org` still only speaks classic
UDP `5500` + TCP `4400–4401`, so a new client that gets a connection
error or a non-JSON response on `meta` should fall back to `meta2`.

The classic wire protocol remains documented in [`PROTOCOL.md`](PROTOCOL.md).

## Endpoints

All HTTPS endpoints send `Access-Control-Allow-Origin: *` and answer
`OPTIONS` preflight requests. JSON uses UTF-8 and camelCase field names.

### `GET /healthz`

Liveness + Durable Object reachability. `Cache-Control` is not set
(do not cache).

```json
{
  "ok": true,
  "service": "xpilot-meta",
  "storage": "durable-object",
  "count": 19
}
```

### `GET /v1/servers.json`

Live directory. Response headers include
`Cache-Control: public, max-age=5`.

```json
{
  "meta": "meta2.xpilot.org",
  "updatedAt": "2026-12-01T08:16:09Z",
  "count": 2,
  "servers": [
    {
      "host": "game1.xpilot.org",
      "port": 15346,
      "ip": "157.230.15.236",
      "version": "5.1.0tng",
      "users": 0,
      "map": "The Globe",
      "mapSize": "170x170",
      "author": "Bjørn Stabell",
      "mode": "ok",
      "bases": 11,
      "fps": 50,
      "sound": "yes",
      "stime": 7534,
      "teams": 0,
      "timing": 0,
      "free": "=11",
      "queue": 0,
      "transports": {
        "webtransport": "https://game1.xpilot.org:4433/udp",
        "certHashSha256": "dxnbiRhNzVwk42szpZaBXis1RXwlcv3jheRibcxuONA=",
        "websocket": "wss://game1.xpilot.org:4433/udp"
      },
      "lastSeen": 1764576969000,
      "expiresAt": 1764577339000,
      "source": "meta-udp-bridge"
    }
  ]
}
```

Standard listing fields match the classic program-port columns
(`version`, `host`, `port`, `users`, `map`, `mapSize`, `author`,
`mode`, `bases`, `fps`, `players`, `sound`, `stime`, `teams`,
`timing`, `ip`, `free`, `queue`), plus:

| Field | Meaning |
| --- | --- |
| `status` | Free-text status when the source provided one (often empty when mirrored from TCP 4401) |
| `transports.webtransport` | `xpilot-edge` WebTransport URL (`https://host:4433/udp`) |
| `transports.certHashSha256` | Standard Base64 of SHA-256(cert DER), for `serverCertificateHashes` |
| `transports.websocket` | `xpilot-edge` WSS fallback URL (`wss://host:4433/udp`) |
| `lastSeen` / `expiresAt` | Unix epoch milliseconds; entries vanish once `expiresAt` is reached |
| `source` | `meta-udp-bridge` for mirrored classic registrations, or a direct publisher's label |

Servers are identified by `(ip, port)`. The default TTL is **370
seconds** (just over a typical 5-minute game-server heartbeat),
configurable on the Worker as `SERVER_TTL_SECS`. A Durable Object alarm
sweeps expired rows; listings also filter by `expiresAt` so a delayed
alarm cannot resurrect a stale server.

An empty `transports` object is omitted. Clients that only speak classic
UDP can ignore the field; browser clients should prefer WebTransport
when `certHashSha256` is present and fall back to `websocket`.

### `POST /v1/heartbeat`

Upsert (or remove) one or more servers. Body must be JSON, at most 64 KiB,
with at most 256 servers per request.

**Single server (self-report):**

```json
{
  "host": "game1.xpilot.org",
  "port": 15346,
  "ip": "157.230.15.236",
  "version": "5.1.0tng",
  "map": "The Globe",
  "mapSize": "170x170",
  "transports": {
    "webtransport": "https://game1.xpilot.org:4433/udp",
    "certHashSha256": "<standard base64 SHA-256>",
    "websocket": "wss://game1.xpilot.org:4433/udp"
  }
}
```

The Worker requires either:

- `Authorization: Bearer <proxy-token>` — used by the `meta.xpilot.org`
  compat bridge (and any operator bulk mirror). The token is a Cloudflare
  Worker secret and is **never** committed to git. Bulk payloads are only
  accepted with this token.
- No token, a single server, and a matching `CF-Connecting-IP` — the
  advertised `ip` must equal the connecting source IP (the usual path
  for a patched game server or `xpilot-edge` reporting itself).

If `ip` is omitted, it defaults to the connecting source IP. A later
heartbeat for the same `(ip, port)` refreshes `expiresAt`. If the new
body omits `transports`, the previously stored transports are kept so a
plain UDP mirror cannot wipe an edge advertisement.

**Bulk (bridge):**

```json
{
  "source": "meta-udp-bridge",
  "servers": [ { "host": "...", "port": 15345, "ip": "..." } ]
}
```

**Removal:**

```json
{ "host": "game1.xpilot.org", "port": 15346, "ip": "157.230.15.236", "remove": true }
```

Success:

```json
{ "ok": true, "upserted": 19, "removed": 0 }
```

`400` on malformed JSON or fields, `401` on a missing/invalid token for
bulk requests, `403` when a self-report IP does not match the client,
`413` when the body is too large.

## Failover and UDP end-of-life

| Audience | Today | After UDP EOL (3–6 months) |
| --- | --- | --- |
| Classic clients / servers | UDP `5500` + TCP `4400/4401` on `meta.xpilot.org` (and historically `meta2`) | Talk to `meta.xpilot.org` over this HTTPS API (or a still-supported read-only TCP 4401 if we keep it briefly) |
| New clients / `xpilot-web` | `GET https://meta2.xpilot.org/v1/servers.json`, fail over from `https://meta.xpilot.org` if it does not speak HTTPS yet | Same two URLs, both bound to this Worker; no client change |
| Compat bridge | Mirrors classic `meta.xpilot.org:4401` → `POST /v1/heartbeat` | Deleted with the UDP/TCP proxy VM |

`meta.xpilot.org` stays a DNS-only record on `45.55.104.252` until EOL.
`meta2.xpilot.org` is intentionally proxied through Cloudflare (HTTPS
only; raw UDP/TCP to `meta2` is dropped at the edge, which is the
point). Community servers that still send UDP 5500 to both names
continue to reach classic `meta`; the `meta2` UDP packets are ignored
and the bridge keeps the Worker in sync.

## Implementation

- Worker + Durable Object: [`worker/`](../worker) (`workers-rs` 0.9,
  SQLite class `MetaDirectory`, binding `META`)
- Shared types, upsert/TTL rules, and the classic listing parser:
  [`crates/api`](../crates/api) (`cargo test -p xpilot-meta-api`)
- BeoCloud compat bridge: [`bridge/`](../bridge), configured by
  `/etc/xpilot-meta-bridge.env` (mode `0600`, not in git)
