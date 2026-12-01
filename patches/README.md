# Reference patches: HTTPS meta for every XPilot server family

These are **reference patches**. They let an existing XPilot server register
with the HTTPS meta ([`docs/HTTPS-API.md`](../docs/HTTPS-API.md)) next to, not
instead of, the classic UDP `5500` report, so a server keeps working before,
during and after the raw-UDP sunset (end of 2027). Nothing here has been sent
upstream; no pull requests have been opened. Maintainers and operators can
apply a patch as is, or lift [`common/meta_https.c`](common/meta_https.c) into
their own tree.

| Server family | Patch | Pinned upstream | Also adds |
| --- | --- | --- | --- |
| Classic 4.5.5 | [`classic-4.5.5-https-meta.patch`](classic-4.5.5-https-meta.patch) | [`xpilot-org/xpilot`](https://github.com/xpilot-org/xpilot) `d64906a` | |
| XPilot NG 4.7.3 | [`ng-https-meta.patch`](ng-https-meta.patch) | [`ksoderbl/xpilot-ng`](https://github.com/ksoderbl/xpilot-ng) `058b50d` (GitHub mirror of the SourceForge CVS) | daily meta DNS re-resolve (UDP path) |
| XPilot TNG 5.1.0 | [`tng-https-meta.patch`](tng-https-meta.patch) | [`birgander2/XPilot-TNG`](https://github.com/birgander2/XPilot-TNG) `9afa711` (the commit `game1.xpilot.org:15346` runs) | daily meta DNS re-resolve (UDP path); CMake option `META_HTTPS` |
| XPilot Infinity 5.4.0 | [`infinity-https-meta-and-multiorigin.patch`](infinity-https-meta-and-multiorigin.patch) | [`kekyo/xpilot-infinity`](https://github.com/kekyo/xpilot-infinity) `8f6b23c` | multi-origin `-webOrigin`; `-metaWebsocketUrl`; one record per listener; daily meta DNS re-resolve (UDP path) |

[`xpilot-org/xpilot-servers`](https://github.com/xpilot-org/xpilot-servers) is
not a fifth server: it holds the Docker images that *build* these families
from their upstream sources (branch `classic` = Classic 4.5.5 at
`game1.xpilot.org:15345`, branch `tng` = TNG 5.1.0 at `:15346`, `main` = a
Nix set-up for NG and BloodsPilot). The patches target the upstream sources,
so a Dockerfile only has to add `libcurl4-openssl-dev` (build) / `libcurl4`
(runtime) and one more `patch -p1` step. BloodsPilot has no patch yet.

## What every patch does

Every patch adds the same two files, `src/server/meta_https.c` and
`meta_https.h` (a verbatim copy of [`common/`](common)), and a small hook in
that server's `metaserver.c`:

* **`Meta_update`** builds the same listing it already sends over UDP
  (`version`, `map`, `mapSize`, `author`, `users`, `bases`, `fps`, `players`,
  `free`, `stime`, `queue`, ...) as JSON and queues
  `POST /v1/heartbeat`. The UDP report is unchanged and still sent.
* **`Meta_gone`** sends `{"host":..,"port":..,"remove":true}` and waits for
  the queue to drain (bounded, see "Behaviour to know about"), so a clean shutdown disappears
  from the directory immediately instead of after the 370 s TTL.
* **Both hosts, always.** Each heartbeat goes to **`https://meta.xpilot.org`
  and `https://meta2.xpilot.org`**, just like classic XPilot always reported
  to both names. Today only `meta2` speaks this API (`meta` is still UDP/TCP
  only and fails TLS); the failed host is logged once per six hours and the
  other one is used. When `meta.xpilot.org` is cut over to the Worker the
  patched servers need **no change and no restart**.
* **No cached DNS.** Every request uses a fresh libcurl handle with the DNS
  cache disabled, so the `meta.xpilot.org` cutover is picked up on the next
  heartbeat. (NG, TNG and Infinity resolved the *UDP* meta addresses once at
  startup; those patches re-resolve them every 24 h like Classic already did.)
* **Never blocks the game.** Heartbeats are sent from one background thread
  (POSIX threads, all signals blocked in it). Pending updates are coalesced
  per contact port; a `remove` is never overwritten by a later update.
* **Notices.** Active `server` notices in the heartbeat response (and
  `client` notices in a directory fetch) are logged to stderr, at most once
  per UTC day per notice `id`, e.g.
  `meta-https: notice [info] udp-sunset-2027: Raw UDP meta sunsets end of 2027. Upgrade guide: https://www.xpilot.org/modern/#upgrade`
* **Optional `transports` advertisement** (`xpilot-edge` / WebSocket) from
  environment variables, so an operator who runs `xpilot-edge` in front of an
  unmodified server can publish `wt://` / `wss://` URLs:

  | Variable | Becomes |
  | --- | --- |
  | `XPILOT_WEBTRANSPORT_URL` | `transports.webtransport`, e.g. `https://game.example:4433/udp` |
  | `XPILOT_WEBTRANSPORT_CERT_HASH` | `transports.certHashSha256` (from `xpilot-edge` `GET /info`) |
  | `XPILOT_WEBSOCKET_URL` | `transports.websocket`, e.g. `wss://game.example:4433/udp` |

* **Safe text handling.** Strings are JSON-escaped; classic maps are Latin-1
  (`Bj\xF8rn`), so any byte sequence that is not valid UTF-8 is converted from
  Latin-1 instead of being rejected by the Worker.
* **Identity.** `ip` is omitted, so the Worker uses the connecting address
  (it must equal the advertised one for a self-report). `host` is the
  `Server.host` the server already reports over UDP.

Run-time switches (all optional):

| Variable | Effect |
| --- | --- |
| `XPILOT_META_HTTPS=0` (`off`, `no`, `false`) | Disable HTTPS meta entirely (UDP only, as before) |
| `XPILOT_META_HTTPS_HOSTS=a,b,...` | Override the host list (default `meta.xpilot.org,meta2.xpilot.org`; at most 4, HTTPS only) |

Reporting is still gated by the server's existing `reportToMetaServer` /
`-reportMeta` option, exactly like the UDP report.

## The common helper

[`common/meta_https.h`](common/meta_https.h) / [`meta_https.c`](common/meta_https.c)
(C, libcurl + POSIX threads; GPL-2.0-or-later like XPilot) implement the
[HTTPS API v1](../docs/HTTPS-API.md):

* `meta_https_heartbeat()` / `_heartbeat_sync()`: `POST /v1/heartbeat` to
  every configured host (upsert or `remove`), with `transports`;
* `meta_https_fetch_servers()`: `GET /v1/servers.json` with **ordered
  failover** (`meta`, then `meta2`) on connect/TLS errors, non-200 status, or
  a body that is not a directory envelope; usable by a client;
* `meta_https_log_notices()`, `meta_https_shutdown()`, `meta_https_enabled()`.

It needs only POSIX.1-2008 (it `#undef`s `_GNU_SOURCE`) and libcurl >= 7.34;
`-DXPILOT_NO_META_HTTPS` turns it into an empty translation unit for builds
without libcurl (Windows/WASM).
[`common/meta_https_fetch.c`](common/meta_https_fetch.c) is a 20-line demo
that prints the live directory.

> **Not included:** patches that make an existing *client* (`xpilot`,
> `xpilot-ng-x11`, the SDL clients) list servers from `/v1/servers.json`.
> The fetch half of the helper is there for that, and `xpilot-web` already
> uses the API, but wiring each client's server browser is separate work.

## Applying

```sh
# build deps (Debian/Ubuntu); curl-dev is the only new one
sudo apt install libcurl4-openssl-dev

cd path/to/upstream-checkout        # at, or near, the pinned commit
git apply --check /path/to/xpilot-meta/patches/tng-https-meta.patch
git apply         /path/to/xpilot-meta/patches/tng-https-meta.patch
# straight from GitHub:
curl -L https://raw.githubusercontent.com/xpilot-org/xpilot-meta/main/patches/tng-https-meta.patch | git apply
```

Then build as usual. Per family:

| Family | Build notes |
| --- | --- |
| **Classic** | `make -C src -f Makefile.std linux`. Adds `META_HTTPS_LIBS = -lcurl -lpthread` to `src/Makefile.std` and `Imakefile`. A pristine `xpilot-org/xpilot` tree needs the modern-toolchain build patches from [`xpilot-servers`](https://github.com/xpilot-org/xpilot-servers/tree/classic/patches) (`0002`, `0003`) to build on a current glibc/binutils; they do not conflict with this patch. |
| **NG** | Autotools: `./configure && make` (the patch edits `Makefile.am` **and** the generated `Makefile.in`, so no `autoreconf` is needed). CMake: `find_package(CURL)` is added to `src/server/CMakeLists.txt`. |
| **TNG** | CMake: on by default except on Windows; `-DMETA_HTTPS=OFF` builds without libcurl (the code is under `#ifdef XPILOT_META_HTTPS`). |
| **Infinity** | Autotools (`Makefile.am` + `Makefile.in` edited). Without libcurl: `make META_HTTPS_DEFS=-DXPILOT_NO_META_HTTPS META_HTTPS_LIBS=`. Also sets `DEFAULT_INCLUDES = -I$(top_builddir)` for `src/server` so its local `sched.h` no longer shadows the system `<sched.h>` that `<pthread.h>` needs. |

### Infinity: `webOrigin` list and `metaWebsocketUrl`

`-webOrigin` now accepts a comma-separated list (up to 8 `http(s)://host[:port]`
origins). A browser `Origin` header on `/xpilot` must equal one entry, so the
public play site can sit next to the server's own origin:

```sh
xpilot-infinity-server -listen udp:15345,websocket:15347 \
  -webOrigin "https://game.example,https://play.xpilot.org" \
  -metaWebsocketUrl wss://game.example/xpilot -reportMeta
```

`-metaWebsocketUrl` (or `$XPILOT_WEBSOCKET_URL`) is advertised as
`transports.websocket` for WebSocket listeners only. Infinity sends one
heartbeat per listener (`udp:15345` and `websocket:15347` are separate
`(ip, port)` records); other listeners advertise no transports. `webOrigin`
with a single value behaves exactly as before (`webTrustedProxy` still
requires it).

## Verification

Everything below was run on 2026-12-01 against clean clones of the pinned
commits; [`tools/verify-patches.sh`](tools/verify-patches.sh) repeats the
apply + build + test steps (`WORK=... tools/verify-patches.sh [family...]`).

| Check | Classic | NG | TNG | Infinity |
| --- | --- | --- | --- | --- |
| `git apply --check` on the clean pinned clone | pass | pass | pass | pass |
| Server **full build + link** with libcurl (`-Wall`, no new warnings in touched files) | pass (`Makefile.std`, `-std=gnu89`; the whole `linux` target incl. client also built) | pass (autotools) | pass (CMake, `-std=gnu17`, hardening flags) | pass (autotools) |
| **Ran the patched server** against a local mock meta (one dead host + one live host): heartbeat JSON accepted, failover to the live host, server notice logged, `remove` sent on shutdown | pass | pass | pass (map *The Globe*, `Bjørn` author sent as UTF-8) | pass (two listeners -> two records; `transports.websocket` only on the WebSocket one) |
| Extra | | | `-DMETA_HTTPS=OFF` build has no `meta_https` symbols and no libcurl dependency | `tests/test_web_front.c` extended for the origin list (list, mismatch, `game.example.evil`, >8 / empty / bad scheme rejected) passes under ASan+UBSan; build with `-DXPILOT_NO_META_HTTPS` links without libcurl |

Helper tests ([`common/run-tests.sh`](common/run-tests.sh), ASan + UBSan): JSON
escaping, Latin-1 to UTF-8, `remove`, `transports` from the environment,
notice parsing and once-per-day dedupe, ordered failover (dead host,
non-directory body, good host), per-port coalescing, `remove` precedence, and
flush on `meta_https_shutdown()`, against [`mock_meta.py`](common/mock_meta.py).
A live, read-only `GET` with `meta_https_fetch_servers()` also worked:
`meta.xpilot.org` currently fails TLS (`tlsv1 alert internal error`), the
fetch logs that and succeeds on `meta2.xpilot.org` (18 servers).

**Not verified, so treat as untested:**

* The NG **CMake** change (upstream's own CMake build needs OpenGL, X11 and a
  C++ compiler and does not configure on the verification box even without
  the patch), and Classic's **`Imakefile`** change (no imake installed).
* Windows, macOS and the Infinity WASM/npm server build (the opt-out flags
  exist for them but were not exercised).
* A heartbeat against the **production** Worker. The tests use a local mock
  so no fake server was registered on `meta2.xpilot.org`; run a patched
  server with `-reportMeta` to see it appear in
  `https://meta2.xpilot.org/v1/servers.json`.

## Behaviour to know about

* The HTTPS record is created by the server's own address; a server behind
  NAT reports its public egress IP, same as UDP.
* Until `meta.xpilot.org` serves this API, every heartbeat makes one failing
  TLS attempt against it (5 s connect timeout, on the background thread). The
  first failure and then one per six hours are logged.
* On a clean shutdown the server waits for the queue to drain: worst case
  about 10 s per queued record if both meta hosts are unreachable.
* The compat bridge on `meta.xpilot.org` also mirrors UDP-registered servers
  into the same Worker. A patched server is therefore listed once: the Worker
  keys on `(ip, port)`, and a heartbeat without `transports` keeps any
  transports the bridge or `xpilot-edge` attached.
