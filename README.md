# xpilot-meta

A modern, **Rust-based** reimagining of the XPilot meta server, compatible with
the classic meta protocol.

XPilot clients discover public game servers by talking to a meta server, which
keeps a live directory of the game servers currently online. `xpilot-meta`
speaks the same protocol as the meta on `meta.xpilot.org`, so existing clients
and game servers work with it unchanged. It is **stateless**: the only state is
the set of game servers currently reporting, held in memory. The protocol is
documented in [`docs/PROTOCOL.md`](docs/PROTOCOL.md).

## Ports

| Port | Proto | Purpose |
| --- | --- | --- |
| 5500 | UDP | game servers register, update and unregister |
| 4401 | UDP | `report` queries (meta replicas) |
| 4400 | TCP | interactive user port (telnet) |
| 4401 | TCP | program port — dumps the server list, then closes (used by clients) |
| 4402 | TCP | FAQ port |
| 4403 | TCP | nick port (always empty — no nick database) |

## Stateless by design

This meta keeps **no nickname / player-name database** and no persistence. The
only state is the set of game servers currently reporting, held in memory and
expired automatically. The `nick`/`removenick` commands are accepted but do
nothing, and port 4403 is always empty. See the end of `docs/PROTOCOL.md` for
the full list of differences from the classic protocol.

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

## License

[GNU General Public License version 2.0](LICENSE) (GPL-2.0), matching classic
XPilot.
