# xpilot-meta

A modern, **Rust-based** reimagining of the XPilot meta server, compatible with
the classic meta protocol, plus the HTTPS meta at `meta2.xpilot.org`.

Part of bringing XPilot to the web era: see
[`xpilot-web`](https://github.com/xpilot-org/xpilot-web) for the protocol specs,
the `xpilot-edge` sidecar, and the reference server patches, and
[`xpilot-play`](https://github.com/xpilot-org/xpilot-play) /
[`xpilot-js`](https://github.com/xpilot-org/xpilot-js) for the browser lobby and
client. Overview: [www.xpilot.org/modern/](https://www.xpilot.org/modern/).

XPilot clients discover public game servers by talking to a meta server, which
keeps a live directory of the game servers currently online. `xpilot-meta`
speaks the same protocol as the meta on `meta.xpilot.org`, so existing clients
and game servers work with it unchanged. It is **stateless**: the only state is
the set of game servers currently reporting, held in memory. The protocol is
documented in [`docs/PROTOCOL.md`](docs/PROTOCOL.md).

## HTTPS API (Cloudflare Worker)

The stateful public directory for new clients lives at
[`https://meta2.xpilot.org`](https://meta2.xpilot.org/v1/servers.json): a Rust
Cloudflare Worker + SQLite Durable Object (`worker/`) that stores the live
server table across deploys. Endpoints:

| Path | Purpose |
| --- | --- |
| `GET /healthz` | Liveness + Durable Object reachability |
| `GET /v1/servers.json` | Live list (`Cache-Control: public, max-age=5`, CORS `*`) |
| `POST /v1/heartbeat` | Upsert/remove, bearer token (compat bridge) or source-IP self-report |

The full schema, including optional `transports` (`webtransport`,
`certHashSha256`, `websocket`) for servers behind the `xpilot-edge` sidecar, the `notices` array, the `meta` / `meta2` failover contract, and the
UDP end-of-life plan (end of 2027), is in
[`xpilot-web/protocols/HTTPS-API.md`](https://github.com/xpilot-org/xpilot-web/blob/main/protocols/HTTPS-API.md). The WebTransport / WebSocket
game path itself is specified in
[`xpilot-web/protocols/TRANSPORT-PROTOCOL.md`](https://github.com/xpilot-org/xpilot-web/blob/main/protocols/TRANSPORT-PROTOCOL.md).
Shared types and upsert/TTL tests live in [`crates/api`](crates/api).

### Reference patches for game servers

[`xpilot-web/patches`](https://github.com/xpilot-org/xpilot-web/tree/main/patches) has ready-to-apply, build-verified patches that make
**Classic 4.5.5, NG, TNG and Infinity** servers register with this HTTPS meta
(both `meta.xpilot.org` and `meta2.xpilot.org`, with DNS re-resolution,
`transports` and `notices` support), plus the shared C helper they are built
from. See [`xpilot-web/patches/README.md`](https://github.com/xpilot-org/xpilot-web/blob/main/patches/README.md).

Classic `meta.xpilot.org` is unchanged (DNS-only, UDP `5500` + TCP `4400–4401`
on `45.55.104.252`). The [`bridge/`](bridge) binary, running on the BeoCloud
droplet, polls that program port and mirrors every live server to
`POST https://meta2.xpilot.org/v1/heartbeat`, attaching `xpilot-edge`
transports for `game1.xpilot.org:15345` and `:15346`. New clients should try
HTTPS on `meta` and fall back to `meta2` (see the failover notes in the API
doc). After the UDP sunset at the end of 2027 the same Worker will also be
bound to `meta.xpilot.org`.


## Ports

| Port | Proto | Purpose |
| --- | --- | --- |
| 5500 | UDP | game servers register, update and unregister |
| 4401 | UDP | `report` queries (meta replicas) |
| 4400 | TCP | interactive user port (telnet) |
| 4401 | TCP | program port — dumps the server list, then closes (used by clients) |
| 4402 | TCP | FAQ port |
| 4403 | TCP | nick port (always empty — no nick database) |

## Stateless by design (UDP/TCP daemon)

The classic-protocol daemon in this repo keeps **no nickname / player-name
database** and no on-disk persistence. The only state is the set of game
servers currently reporting, held in memory and expired automatically. (The
Cloudflare Worker meta above is the opposite: it *does* persist that live
table in a Durable Object so restarts never blank the list.) The `nick`/`removenick` commands are accepted but do
nothing, and port 4403 is always empty. See the end of `docs/PROTOCOL.md` for
the full list of differences from the classic protocol.

## Reachability probing

Many game servers register while behind NAT or a firewall, so clients can't
actually reach them. With probing enabled (the default), the meta sends a short
XPilot contact probe to each registered server's advertised address and lists
only the servers that reply; unreachable ones are hidden and re-checked
periodically, so a server that goes away drops off the list and one that comes
back reappears. The wire format of the listing is unchanged, so clients need no
changes.

```sh
./target/release/xpilot-meta --no-probe              # list every server (classic behaviour)
./target/release/xpilot-meta --probe-interval 60 --probe-timeout 2
```

Options: `--probe` / `--no-probe` (default on), `--probe-interval SECONDS`
(default 60), `--probe-timeout SECONDS` (default 2). Also `XPILOT_META_PROBE`,
`XPILOT_META_PROBE_INTERVAL`, `XPILOT_META_PROBE_TIMEOUT`. See section 6 of
[`docs/PROTOCOL.md`](docs/PROTOCOL.md) for the probe packet.

## Why Rust

The meta server is a small, long-running network daemon with six listeners (two
UDP, four TCP) that is directly exposed to the public internet and to arbitrary,
malformed UDP input. Rust fits that job well:

- **Safety against hostile input.** Memory safety means malformed or malicious
  datagrams can't corrupt memory or take the daemon down, which matters for a
  service that has to stay up for months. The robustness suite
  (`acceptance/test_robustness.py`) exercises this.
- **Small static binary.** A statically linked musl build runs on `scratch`
  (a few-MB image, no runtime, no interpreter), which suits an
  infrastructure-as-code deployment.
- **Robust async UDP + TCP.** Tokio handles the UDP registration/report sockets
  and the TCP query ports concurrently with no GC pauses.
- **Operational simplicity.** One binary, nothing to keep patched at runtime,
  trivial to drop onto a droplet or container host.

## Build and run

```sh
cargo build --release
./target/release/xpilot-meta            # classic ports, 370s expiry
./target/release/xpilot-meta --expire 60
```

Options: `--expire SECONDS` (server expiry, default 370), `--bind IP`
(default all interfaces). Also `XPILOT_META_EXPIRE` and `XPILOT_META_BIND`.

### Docker (static, scratch-based)

```sh
docker build -t xpilot-meta .
docker run --rm \
  -p 5500:5500/udp -p 4401:4401/udp \
  -p 4400:4400 -p 4401:4401 -p 4402:4402 -p 4403:4403 \
  xpilot-meta
```

## Tests

Unit tests (protocol helpers): `cargo test`.

A language-agnostic, black-box [acceptance suite](acceptance/) talks to a meta
only over the network ports and defines what "compatible" means. It runs against
this implementation and against the classic meta as a compatibility reference,
and was written before this server was implemented.

```sh
# against this implementation
scripts/acceptance.sh xpilot-meta:dev new 20 -- --expire 20

# against the classic meta as a compatibility reference
GAMESERVER_IMAGE=xpilot-classic-server:4.5.5 \
GAMESERVER_META_IMAGE=xpilot-meta-classic-oracle:default \
  scripts/acceptance.sh xpilot-meta-classic-oracle:short classic 20
```

See [`acceptance/README.md`](acceptance/README.md).

## Credits

Reachability probing — pinging each registered game server and listing only the
ones that respond — was first implemented by Piotr Kamisiński (Rotunda) in his
Python XPilot meta server (GPL-2.0). The probe packet and the probe/response
logic here are ported from that work.

## License

[GNU General Public License version 2.0](LICENSE) (GPL-2.0), matching classic
XPilot.
