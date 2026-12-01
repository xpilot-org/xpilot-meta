# Acceptance suite

A black-box, language-agnostic conformance suite for an XPilot meta server. It
talks to a meta **only over the network ports** described in
[`docs/PROTOCOL.md`](../docs/PROTOCOL.md), so the same suite runs against the
classic meta (used as a compatibility reference oracle) and against this
implementation.

Written to this suite *before* the server was implemented. It is the definition
of "compatible".

## What it covers

| Module / class | Area |
| --- | --- |
| `test_meta.T01Registration` | game-server registration over UDP 5500, record fields, defaults, undotted hostnames, advertised vs source port |
| `test_meta.T02Updates` | updates, player-list clearing, removal, removal authorised by source ip:port |
| `test_meta.T03Expiry` | expiry after `MAX_SILENT`, staying alive while updating |
| `test_meta.T04MultipleServers` | many servers, same host on different ports, domain ordering |
| `test_meta.T05Sanitising` | colon/control-char cleaning, field length limits, numeric parsing, old-version refusal, multi-line status |
| `test_meta.T06Malformed` | malformed-but-tolerated packets, orphan `add` lines, oversize datagrams |
| `test_meta.T07ProgramPort` | TCP 4401 dump-and-close, ignores input, concurrent clients, parses exactly like the classic client (`welcome.c`) |
| `test_meta.T08ReportPort` | UDP 4401 `report all` / `report time=` / bad requests |
| `test_meta.T09UserPort` | TCP 4400 banner, `help`, `list`/`2list` formatting, `server`/`status`, telnet negotiation, quit, many sessions |
| `test_meta.T10TextPorts` | FAQ (4402) and nick (4403) ports |
| `test_meta.T11GameServer` | a real `xpilot-classic-server:4.5.5` registers and is listed |
| `test_meta.T12Differences` | documented differences (nick/operator commands) |
| `test_robustness` | hostile packets that must not crash the meta |
| `test_reachability` | reachability probing: reachable server listed, unreachable not, flapping (new impl, probing on) |

The `client_parse()` helper in `test_meta.py` re-implements the classic client's
`Add_meta_line()` line parser (GPL, `src/client/welcome.c`), so program-port
output is checked against what a real client would accept.

## Reference oracle

No classic code is vendored here. `oracle/Dockerfile.classic` builds the classic
meta from a local checkout of the classic meta source (closed source, not public), used
only to confirm the suite describes real classic behaviour. Its one build-time
change shortens the hard-coded `MAX_SILENT` expiry so the expiry tests finish
quickly.

```sh
# build the oracle from the private classic checkout (two expiry variants)
docker build -f oracle/Dockerfile.classic --build-arg MAX_SILENT=20 \
  -t xpilot-meta-classic-oracle:short   /path/to/classic-meta-source
docker build -f oracle/Dockerfile.classic --build-arg MAX_SILENT=370 \
  -t xpilot-meta-classic-oracle:default /path/to/classic-meta-source
```

## Running

```sh
# against the classic reference
GAMESERVER_IMAGE=xpilot-classic-server:4.5.5 \
GAMESERVER_META_IMAGE=xpilot-meta-classic-oracle:default \
  scripts/acceptance.sh xpilot-meta-classic-oracle:short classic 20

# against this implementation (built image listens on all meta ports;
# a short expiry is passed as a runtime flag)
GAMESERVER_IMAGE=xpilot-classic-server:4.5.5 \
  scripts/acceptance.sh xpilot-meta:dev new 20 -- --expire 20
```

`scripts/acceptance.sh` runs everything on throwaway docker networks and
publishes nothing. Phase 1 runs the conformance + robustness suite against a
short-expiry meta; phase 2 (optional) runs a real classic game server against a
normal 370 s-expiry meta, because a real game server only re-reports every
~180 s.

You can also point the suite at a meta reachable on the network directly:

```sh
META_HOST=127.0.0.1 python3 -m unittest -v acceptance.test_meta acceptance.test_robustness

# reachability tests need a meta started with probing on (new impl):
META_HOST=127.0.0.1 META_PROBE=1 python3 -m unittest -v acceptance.test_reachability
```

See the docstrings in `test_meta.py` for every environment variable.

## Result on the classic reference

The protocol conformance (`test_meta`) passes in full against the classic
oracle. The `test_robustness` module is **expected to fail on classic**: the
classic daemon crashes (a NULL dereference in `Check_version()` and in the
report-port parser) on empty, NUL-only or all-control-character datagrams. The
suite records these as expected failures when `META_IMPL=classic` and requires
them to pass when `META_IMPL=new`.
