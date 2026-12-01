# XPilot HTTPS meta API v1

This is the public protocol for the stateful Cloudflare Worker + Durable
Object meta published at **`https://meta2.xpilot.org`**. It is the live
server directory for new clients (`xpilot-web`, patched desktop clients)
and for game servers (or sidecars) that register over HTTPS.

Legacy desktop clients and unpatched game servers keep talking raw TCP/UDP
to **`meta.xpilot.org`** (`45.55.104.252`, DNS-only). A small compat
bridge on that host reads the classic program port (TCP `4401`) and
mirrors every live server into this API, so the two names stay in sync
until the raw-UDP sunset at the **end of 2027**.

The classic UDP/TCP wire protocol remains documented in
[`PROTOCOL.md`](PROTOCOL.md). The WebTransport / WebSocket game path
advertised in each server's optional `transports` object is documented in
the [`xpilot-edge` transport specification](https://github.com/xpilot-org/xpilot-edge/blob/main/docs/TRANSPORT-PROTOCOL.md).

## Hosts and failover

New clients and servers **must try HTTPS against both names**, in this
order, and fail over from one to the other:

1. `https://meta.xpilot.org` — will speak this same API after UDP
   end-of-life, when the Worker is also bound to that hostname.
2. `https://meta2.xpilot.org` — speaks this API today.

During the transition, `meta.xpilot.org` still only speaks classic
UDP `5500` + TCP `4400–4401`. A client that gets a connection error, a
TLS failure, a non-JSON body, or a response that is not a directory
envelope on `meta` must fall back to `meta2`. After end-of-life both
hostnames serve this API, so **clients and servers written to this
failover contract never need a code or config change**.

`meta2.xpilot.org` is orange-clouded on Cloudflare (HTTPS only). Raw
UDP/TCP to `meta2` is dropped at the edge. Community servers that still
send UDP `5500` to both names continue to reach classic `meta`; the
`meta2` UDP packets are ignored and the compat bridge keeps the Worker
in sync.

### DNS re-resolution

Long-running servers and clients **must not** cache the resolved IPv4
address of `meta.xpilot.org` or `meta2.xpilot.org` for the lifetime of
the process. Resolve DNS fresh for each new connection, or at least
**once every 24 hours**, then reconnect using the newly resolved
address. The cutover of `meta.xpilot.org` onto the Cloudflare Worker
will change the address behind that name; a process that pins the IP at
startup would keep talking to the retired VM.

## Conventions

- JSON is UTF-8 with **camelCase** field names.
- All HTTPS endpoints send `Access-Control-Allow-Origin: *`, allow
  methods `GET`, `POST`, `OPTIONS`, `HEAD`, allow headers
  `content-type`, `authorization`, `accept`, and answer `OPTIONS`
  preflight with `Access-Control-Max-Age: 86400`.
- Successful JSON responses use `Content-Type: application/json; charset=utf-8`.
- Error bodies are a single object: `{ "error": "<message>" }`.
- `GET` routes also accept `HEAD`.
- String fields are clipped to the limits below and have ASCII control
  characters replaced with spaces. Extra properties in a request are
  ignored.
- IPv4 only: `ip` must be a dotted-quad address (for example
  `157.230.15.236`). IPv6 is not accepted in v1.
- A server is identified by the pair **`(ip, port)`**, not by hostname.

### Error status codes

| Status | When |
| --- | --- |
| `400` | Malformed JSON, missing/invalid fields, or more than 256 servers in a bulk heartbeat |
| `401` | Missing or invalid `Authorization: Bearer` token for a bulk request, a presented token that does not match, or a self-report with no client IP |
| `403` | Self-report whose advertised `ip` does not match `CF-Connecting-IP` |
| `404` | Unknown path |
| `405` | `GET` (or any non-`POST`) on `/v1/heartbeat` |
| `413` | Heartbeat body larger than 64 KiB |

## Endpoints

### `GET /`

Discovery document (not cached as a directory). Useful as a
reachability check that also points at this specification.

```json
{
  "service": "xpilot-meta",
  "docs": "https://github.com/xpilot-org/xpilot-meta/blob/main/docs/HTTPS-API.md",
  "endpoints": ["/healthz", "/v1/servers.json", "/v1/heartbeat"]
}
```

### `GET /healthz`

Liveness plus Durable Object reachability. This pokes the object so a
cold start is created, expires any stale rows, and returns the current
active count. `Cache-Control` is not set (do not cache).

```json
{
  "ok": true,
  "service": "xpilot-meta",
  "storage": "durable-object",
  "count": 19
}
```

`ok` is `true` only when the Durable Object answered. `count` is the
number of unexpired servers that would appear in `/v1/servers.json`.

### `GET /v1/servers.json`

Live directory. Response headers include
`Cache-Control: public, max-age=5`.

```json
{
  "meta": "meta2.xpilot.org",
  "updatedAt": "2026-12-01T08:31:15Z",
  "count": 2,
  "servers": [
    {
      "host": "game1.xpilot.org",
      "port": 15346,
      "ip": "157.230.15.236",
      "version": "5.1.0tng",
      "users": 3,
      "map": "The Globe",
      "mapSize": "170x170",
      "author": "Bjørn Stabell",
      "mode": "ok",
      "bases": 11,
      "fps": 50,
      "players": "Vf7442=web@xpilot.org,Vf15976=web@xpilot.org",
      "sound": "yes",
      "stime": 8321,
      "teams": 0,
      "timing": 0,
      "free": "=8",
      "queue": 0,
      "transports": {
        "webtransport": "https://game1.xpilot.org:4433/udp",
        "certHashSha256": "dxnbiRhNzVwk42szpZaBXis1RXwlcv3jheRibcxuONA=",
        "websocket": "wss://game1.xpilot.org:4433/udp"
      },
      "lastSeen": 1796113869415,
      "expiresAt": 1796114239415,
      "source": "meta-udp-bridge"
    }
  ],
  "notices": []
}
```

#### Envelope

| Field | Type | Meaning |
| --- | --- | --- |
| `meta` | string | Hostname this Worker thinks it is (`META_NAME`, today `meta2.xpilot.org`) |
| `updatedAt` | string | UTC timestamp of the listing, RFC 3339 / ISO-8601 with a trailing `Z` and second precision (`2026-12-01T08:31:15Z`) |
| `count` | integer | `servers.length` after expiry filtering |
| `servers` | array | Active servers, sorted by `host`, then `port`, then `ip` |
| `notices` | array | Active `client` notices; always present (possibly `[]`) |

Empty optional strings (`version`, `map`, `mapSize`, `author`, `mode`,
`players`, `sound`, `free`, `status`) and empty `transports` / `source`
are omitted from the JSON. Numeric listing fields are always present.

#### Server record

Standard listing fields match the classic program-port columns
(`version:host:port:users:map:mapSize:author:mode:bases:fps:players:sound:stime:teams:timing:ip:free:queue`).

| Field | Type | Limit | Meaning |
| --- | --- | --- | --- |
| `host` | string | 255 | Advertised DNS name (or the IP, if the server has no hostname) |
| `port` | integer | 1–65535 | Contact UDP port of the game server (typically `15345` or `15346`) |
| `ip` | string | dotted-quad IPv4 | Advertised IPv4 address; identity key with `port` |
| `version` | string | 32 | Server version string, e.g. `4.5.5`, `4.7.3ng`, `5.1.0tng` |
| `users` | integer | | Active human players |
| `map` | string | 128 | Map name |
| `mapSize` | string | 32 | Map dimensions, e.g. `170x170` or ` 80x 80` (classic padding is preserved) |
| `author` | string | 128 | Map author |
| `mode` | string | 64 | `ok`, `locked`, `shutting down`, or `locked and shutting down` |
| `bases` | integer | | Number of bases |
| `fps` | integer | | Server frames per second |
| `players` | string | 2048 | `nick=realname@host[{team}],...` (omitted when empty) |
| `sound` | string | 16 | `yes` or `no` |
| `stime` | integer | | Seconds since the game server started |
| `teams` | integer | | Number of team bases (classic `0` / team count; heartbeat default if omitted is `-1`) |
| `timing` | integer | | `1` on a race map, otherwise `0` (heartbeat default if omitted is `-1`) |
| `free` | string | 128 | Free bases: `=N`, or `T=N,T=N,...` in team play |
| `queue` | integer | | Queued players waiting for a base |
| `status` | string | 1024 | Free-text status when the source provided one (often empty when mirrored from TCP `4401`) |
| `transports` | object | | Optional WebTransport / WebSocket advertisement; omitted when empty |
| `lastSeen` | integer | | Unix epoch **milliseconds** of the last accepted heartbeat |
| `expiresAt` | integer | | Unix epoch **milliseconds** after which the entry must not be listed (exclusive) |
| `source` | string | 64 | `meta-udp-bridge` for mirrored classic registrations, or a direct publisher's label |

#### `transports` object

| Field | Type | Limit | Meaning |
| --- | --- | --- | --- |
| `webtransport` | string | 512 | `xpilot-edge` WebTransport base URL, e.g. `https://game1.xpilot.org:4433/udp` |
| `certHashSha256` | string | 64 | Standard Base64 (RFC 4648, with padding) of `SHA-256(leaf certificate DER)`, for the browser `serverCertificateHashes` option |
| `websocket` | string | 512 | `xpilot-edge` WSS fallback base URL, e.g. `wss://game1.xpilot.org:4433/udp` |

Any combination of the three fields may be present; an object in which
all three are missing is omitted from the listing. Values are clipped
to the limits above.

The URLs are **base paths**. Clients must append `?port=<contactPort>`
(the server's `port` field) if the URL does not already include it:

```js
const url = `${server.transports.webtransport}?port=${server.port}`;
```

Clients that only speak classic UDP can ignore `transports`. Browser
clients should prefer WebTransport when `certHashSha256` is present,
then fall back to `websocket` (when the sidecar presents a publicly
trusted certificate) and finally to the legacy `play.xpilot.org`
gateway — see the [transport specification](https://github.com/xpilot-org/xpilot-edge/blob/main/docs/TRANSPORT-PROTOCOL.md#client-fallback-order).

### `POST /v1/heartbeat`

Upsert or remove one or more servers. The body must be JSON, at most
**64 KiB**, with at most **256** servers per request.

#### Authorization

The Worker accepts a heartbeat if **either**:

- `Authorization: Bearer <proxy-token>` — used by the `meta.xpilot.org`
  compat bridge (and any operator bulk mirror). The token is a
  Cloudflare Worker secret (`PROXY_TOKEN`) and is **never** committed
  to git. **Bulk payloads are only accepted with this token.** A
  presented token that does not match is rejected with `401`, even for
  a single-server body.
- No token, a **single** server, and a matching `CF-Connecting-IP` —
  the advertised `ip` must equal the connecting source IP. This is the
  usual path for a patched game server or `xpilot-edge` reporting
  itself.

If `ip` is omitted, it defaults to the connecting source IP.

#### Single server (self-report)

Required fields: `host`, `port`. `ip` defaults to the client address.

```json
{
  "host": "game1.xpilot.org",
  "port": 15346,
  "ip": "157.230.15.236",
  "version": "5.1.0tng",
  "map": "The Globe",
  "mapSize": "170x170",
  "users": 3,
  "author": "Bjørn Stabell",
  "mode": "ok",
  "bases": 11,
  "fps": 50,
  "sound": "yes",
  "stime": 8321,
  "teams": 0,
  "timing": 0,
  "free": "=8",
  "queue": 0,
  "transports": {
    "webtransport": "https://game1.xpilot.org:4433/udp",
    "certHashSha256": "<standard base64 SHA-256 of cert DER>",
    "websocket": "wss://game1.xpilot.org:4433/udp"
  }
}
```

A later heartbeat for the same `(ip, port)` replaces the stored record
and refreshes `lastSeen` / `expiresAt`. If the new body **omits**
`transports`, the previously stored transports are kept so a plain UDP
mirror (or a game server that does not yet know about `xpilot-edge`)
cannot wipe an edge advertisement. Sending an empty `transports`
object is treated as omitted. To change transports, send a new
non-empty object.

`lastSeen` and `expiresAt` in a request body are ignored; the Worker
always assigns them.

#### Bulk (compat bridge)

Requires a valid bearer token.

```json
{
  "source": "meta-udp-bridge",
  "servers": [
    { "host": "game1.xpilot.org", "port": 15345, "ip": "157.230.15.236" }
  ]
}
```

`source` on the wrapper is applied to each item that does not set its
own `source`. Each element of `servers` has the same shape as a single
heartbeat (including optional `remove: true`).

#### Removal

```json
{ "host": "game1.xpilot.org", "port": 15346, "ip": "157.230.15.236", "remove": true }
```

`host` is ignored for deletion; `(ip, port)` is the identity. If `ip`
is omitted, the connecting source IP is used (self-report) or, for a
bulk item, that same fallback.

#### Success

```json
{ "ok": true, "upserted": 19, "removed": 0, "notices": [] }
```

`upserted` and `removed` count items in **this** request, not the
directory size. Removing an unknown `(ip, port)` is still `200` with
`removed: 0`. `notices` is always present (possibly `[]`) and contains
the active `server` notices described below. Extra fields on the
success body are additive; existing publishers that ignore unknown
properties stay compatible.

Suggested heartbeat interval is the same as classic: about every **5
minutes**. The default TTL is 370 seconds, so a single missed beat is
tolerated and two missed beats drop the server.

## Notices

The directory carries a single `notices` array so modern and legacy
clients and servers can share one source of truth for announcements
(protocol sunsets, release notes, security advisories, tournament
alerts). The field is **always present** on `GET /v1/servers.json` and
`POST /v1/heartbeat` responses (an empty list is `"notices": []`).

Existing clients and servers that ignore unknown JSON fields remain
compatible.

### Notice object

```json
{
  "id": "udp-sunset-2027",
  "level": "info",
  "audience": ["client", "server"],
  "text": "Raw UDP meta sunsets end of 2027. Upgrade guide:",
  "url": "https://www.xpilot.org/modern/#upgrade",
  "expiresAt": "2027-12-31T23:59:59Z"
}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | string (128) | Stable identifier. Clients dismiss a notice by storing this `id` (for example in `localStorage`); servers log a matching notice at most once per day per `id`. |
| `level` | string | `info`, `warning`, or `critical` |
| `audience` | array of strings | Who should see it: `client`, `server`, or both. The array is kept on each returned object. |
| `text` | string (2048) | Human-readable message |
| `url` | string (512), optional | Link for more detail, typically `https://www.xpilot.org/modern/#upgrade`. Omitted when empty. |
| `expiresAt` | string, optional | RFC 3339 / ISO-8601 UTC timestamp (`2027-12-31T23:59:59Z`). The notice is omitted when `expiresAt <= now`. A missing `expiresAt` means the notice does not expire on its own. Omitted when empty. |

`GET /v1/servers.json` returns only active notices whose `audience`
includes `client`. `POST /v1/heartbeat` returns only active notices
whose `audience` includes `server`.

### How clients and servers should handle notices

- **Modern clients** (`play.xpilot.org`, `xpilot-web`, patched desktop
  clients): show a dismissible banner (or equivalent) for each `client`
  notice. Remember dismissal by `id` so the same notice is not shown
  again on that device.
- **Modern servers** (`xpilot-edge`, patched `xpilots`): on each
  heartbeat response, log any matching `server` notice at most **once
  per calendar day** per `id` (for example to stdout or the server log).
- **Legacy desktop clients** (Classic / NG / TNG talking TCP `4401` to
  `meta.xpilot.org`): the compat bridge projects any active `client`
  notice into one pinned, read-only informational line in the classic
  program-port listing (map name / status pointing at
  `https://www.xpilot.org/modern`). The listing parsers of Classic 4.5.5
  and NG/TNG must be checked so the extra row cannot crash a client.
- **Legacy unpatched servers** (UDP `5500` only): classic registration
  is fire-and-forget and has no response channel. A weekly headless
  announcement bot reads active `server` notices from this API and posts
  them in-game on servers that are still registering only via UDP `5500`
  (honouring empty servers, operator presence, and an opt-out when one
  is published).

The `4401` projection and the weekly bot are companion services; they
consume the same `notices` array and do not have their own source of
truth. They are not part of this Worker.

### Configuration

Notices are configured on the Worker with the `NOTICES_JSON`
environment variable: a JSON array of notice objects (default `[]`).
The empty default is intentional so no banner is shown until upgrade
documentation is ready. Edit the variable in
[`worker/wrangler.toml`](../worker/wrangler.toml) or the Cloudflare
dashboard and redeploy. The Worker front door applies `notices` on
every response so a change takes effect immediately, even if the
Durable Object isolate is still warm from its 30-second expiry alarm.

Invalid JSON, or an individual malformed notice (missing `id` / `text`,
unknown `level`, unparseable `expiresAt`), is ignored: the directory
still serves, with only the well-formed, unexpired, audience-matching
notices. Duplicate `id`s keep the first entry.

Example (do not set this until the upgrade guide is ready):

```toml
[vars]
NOTICES_JSON = '''
[{"id":"udp-sunset-2027","level":"info","audience":["client","server"],"text":"Raw UDP meta sunsets end of 2027. Upgrade guide:","url":"https://www.xpilot.org/modern/#upgrade","expiresAt":"2027-12-31T23:59:59Z"}]
'''
```

## Identity, TTL, and expiry

- Identity is `(ip, port)` (for example `157.230.15.236:15346`).
- Default TTL is **370 seconds** (just over a typical 5-minute
  heartbeat), configurable on the Worker as `SERVER_TTL_SECS` (accepted
  range 1–86400; invalid values fall back to 370).
- A Durable Object alarm sweeps expired rows about every **30
  seconds**. Listings also filter by `expiresAt > now`, so a delayed
  alarm cannot resurrect a stale server. Expiry is exclusive: at
  exactly `expiresAt` the entry is already unlisted.
- The live table is stored in SQLite inside a single Durable Object
  (`MetaDirectory`, binding `META`, id name `directory`), so deploys
  and evictions never blank the list.

## Client failover contract

Implement this once; it keeps working across the UDP sunset.

```js
const METAS = [
  "https://meta.xpilot.org",
  "https://meta2.xpilot.org",
];

async function fetchDirectory() {
  let lastError;
  for (const base of METAS) {
    try {
      const res = await fetch(`${base}/v1/servers.json`, {
        headers: { Accept: "application/json" },
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const data = await res.json();
      if (!data || !Array.isArray(data.servers)) {
        throw new Error("not a directory envelope");
      }
      return data;
    } catch (err) {
      lastError = err;
    }
  }
  throw lastError;
}
```

Treat as failure (and fall through to the next host): DNS/TCP/TLS
errors, a non-2xx status, a non-JSON body, or a JSON value that lacks a
`servers` array. Do not fail over merely because `count` is `0` — an
empty directory is valid. Ignore unknown envelope fields (including an
absent or empty `notices` array) so older clients stay compatible.

Re-resolve `meta.xpilot.org` / `meta2.xpilot.org` on every new
connection, or at least once every 24 hours — never cache the IP for
the lifetime of the process (see [DNS re-resolution](#dns-re-resolution)).

Game servers posting heartbeats should use the same host order:
`POST https://meta.xpilot.org/v1/heartbeat` first, and if that host
does not yet speak this API, `POST https://meta2.xpilot.org/v1/heartbeat`.

## Server migration guide

There are three supported ways to stay listed, from least to most
change.

### 1. Do nothing until contacted (transition only)

Keep sending classic UDP `5500` registrations to `meta.xpilot.org`
(and, if your server already does, to `meta2.xpilot.org` — those UDP
packets are dropped by Cloudflare and are harmless). The compat bridge
mirrors the classic TCP `4401` listing into this API every 15 seconds,
so your server already appears on `GET /v1/servers.json`.

This path is temporary. Before raw UDP is turned off you need option 2
or 3.

### 2. Post an HTTPS heartbeat (recommended)

From the game server — or a 5-minute cron / sidecar on the same public
IP — `POST` a single-server JSON body as shown above, with **no**
bearer token. The Worker keys the entry on your source IP.

```sh
curl -sS -X POST https://meta2.xpilot.org/v1/heartbeat \
  -H "Content-Type: application/json" \
  -d '{"host":"example.org","port":15345,"version":"4.5.5","map":"Tournament"}'
```

Once `meta.xpilot.org` speaks HTTPS, try that host first and fall back
to `meta2` as in the client contract. Send a `{ "remove": true, "port":
15345 }` body when the server shuts down cleanly.

Drop-in patches, prebuilt binaries, and Docker images for Classic
4.5.5, XPilot NG, and TNG will replace the UDP `5500` sender with this
POST (still also sending UDP during the overlap window).

### 3. Advertise a browser transport with `xpilot-edge`

Run the co-located [`xpilot-edge`](https://github.com/xpilot-org/xpilot-edge)
sidecar next to `xpilots`. It speaks WebTransport and WebSocket on
TCP/UDP `4433` and publishes `/info` with `certHashSha256`. Include a
`transports` object on your heartbeat (or let a reporter copy `/info`):

```json
"transports": {
  "webtransport": "https://YOUR.HOST:4433/udp",
  "certHashSha256": "<from GET /info>",
  "websocket": "wss://YOUR.HOST:4433/udp"
}
```

Unmodified game servers can keep their classic UDP contact port and
put `xpilot-edge` in front; the sidecar is not a public UDP relay and
only forwards to the co-located game ports. See the
[transport specification](https://github.com/xpilot-org/xpilot-edge/blob/main/docs/TRANSPORT-PROTOCOL.md)
for certificate rotation, framing, and the client fallback order.

Until a server has its own sidecar, browser clients should keep using
the legacy `play.xpilot.org` gateway to reach its classic UDP port.

## UDP end-of-life timeline

The raw-UDP sunset is **end of 2027** (**December 31, 2027**). The
exact cutover date will be announced to the remaining server operators
in advance, including via the `notices` array (legacy TCP `4401` pinned
entry and the weekly UDP `5500` announcement bot).

| Audience | Today | After UDP EOL |
| --- | --- | --- |
| Classic clients / unpatched servers | UDP `5500` + TCP `4400` / `4401` on `meta.xpilot.org` (and historically `meta2`) | Talk to `meta.xpilot.org` over this HTTPS API (a short read-only TCP `4401` overlap may be kept briefly if needed) |
| New clients / `xpilot-web` / patched servers | Try `GET`/`POST` `https://meta.xpilot.org/...`, fail over to `https://meta2.xpilot.org/...` | Same two URLs, both bound to this Worker; no client or server change |
| Compat bridge | Mirrors classic `meta.xpilot.org:4401` → `POST /v1/heartbeat`, and attaches `xpilot-edge` transports for known sidecars | Deleted with the UDP/TCP proxy VM |

Before the UDP port is closed:

1. The bridge will log which servers are still registering only over
   UDP `5500` (no direct HTTPS heartbeat).
2. Operators of those servers will be contacted — through the weekly
   in-game announcement bot, the `notices` array, and the
   [`#upgrade` guide](https://www.xpilot.org/modern/#upgrade) — and
   offered the patches / binaries / sidecar from the migration guide.
3. `meta.xpilot.org` is cut over to the same Cloudflare Worker (orange
   cloud, HTTPS only). The VM proxy is retired.

## Implementation

- Reference patches and a C client helper for Classic, NG, TNG and
  Infinity game servers: [`patches/`](../patches)
- Worker + Durable Object: [`worker/`](../worker) (`workers-rs`,
  SQLite class `MetaDirectory`, binding `META`, route
  `meta2.xpilot.org/*`). Notices are read from the `NOTICES_JSON`
  Worker var (default `[]` in `worker/wrangler.toml`).
- Shared types, upsert/TTL rules, notice filtering, and the classic
  listing parser: [`crates/api`](../crates/api)
  (`cargo test -p xpilot-meta-api`)
- BeoCloud compat bridge: [`bridge/`](../bridge), configured by
  `/etc/xpilot-meta-bridge.env` (mode `0600`, not in git). The bridge
  will also project active `client` notices into the classic TCP
  `4401` listing.
- The weekly UDP `5500` announcement bot is a companion service that
  reads `server` notices from this API; it is not part of this Worker.
