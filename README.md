# xpilot-meta

An open-source, **stateless** reimplementation of the XPilot meta server.

XPilot clients discover public game servers by talking to a meta server. The
classic meta server is **not** open source (copyright Bert Gijsbers and Ken
Ronny Schouten) and still speaks this protocol on `meta.xpilot.org`. This is a
new, clean-room implementation that is wire-compatible with the classic meta
protocol. No classic code is used; it was written from the protocol spec in
[`docs/PROTOCOL.md`](docs/PROTOCOL.md), derived from the classic meta's
behaviour and the GPL XPilot 4.5.5 game server and client.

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
expired automatically. The classic `nick`/`removenick` commands are accepted but
do nothing, and port 4403 is always empty. See the end of `docs/PROTOCOL.md` for
the full list of deliberate differences from the classic server.

## Language choice: Rust

Bjørn suggested Bun (TypeScript) or Rust. **Rust was chosen.**

The meta server is a small, long-running network daemon with six listeners
(two UDP, four TCP) that is directly exposed to the public internet and to
hostile, malformed UDP input. Writing the acceptance suite first turned up the
decisive point: the classic C++ meta **segfaults** on several trivially
malformed datagrams (a `NULL` dereference in `Check_version()` and in the
report-port parser, triggered by empty, NUL-only or all-control-character
packets). Reliability against untrusted input is the single most important
property here.

- **Robustness / safety.** Rust's memory safety eliminates exactly the class of
  crash the classic server suffers. The daemon must stay up for months facing
  arbitrary packets; the robustness suite (`acceptance/test_robustness.py`)
  passes on this implementation and is an expected failure on the classic one.
- **Small static binary.** A statically linked musl build runs on `scratch`
  (a ~`few`-MB image, no runtime, no interpreter), which fits the project's
  infrastructure-as-code goal far better than shipping a Bun/Node runtime.
- **Robust async UDP + TCP.** Tokio gives clean concurrent handling of the UDP
  registration/report sockets and the TCP query ports with no GC pauses.
- **Operational simplicity.** One binary, no dependencies to keep patched at
  runtime, trivial to drop onto the DigitalOcean droplet or a container host.

Bun would have been quicker to write, but for a public-facing, hostile-input,
long-lived daemon that must be a drop-in for a server whose main weakness is
crashing on bad packets, Rust's safety and small static footprint win.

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
only over the network ports and runs against both this implementation and the
classic reference. It is the definition of "compatible", and was written before
this server was implemented.

```sh
# against this implementation
scripts/acceptance.sh xpilot-meta:dev new 20 -- --expire 20

# against the classic reference oracle (built from the private classic checkout)
GAMESERVER_IMAGE=xpilot-classic-server:4.5.5 \
GAMESERVER_META_IMAGE=xpilot-meta-classic-oracle:default \
  scripts/acceptance.sh xpilot-meta-classic-oracle:short classic 20
```

See [`acceptance/README.md`](acceptance/README.md).

## License

[GNU General Public License version 2.0](LICENSE) (GPL-2.0), matching classic
XPilot.
