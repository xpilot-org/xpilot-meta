# XPilot classic meta protocol

The HTTPS API served at `https://meta2.xpilot.org` (Cloudflare Worker +
Durable Object, plus the UDP/TCP compat bridge) is documented in
[`xpilot-web/protocols/HTTPS-API.md`](https://github.com/xpilot-org/xpilot-web/blob/main/protocols/HTTPS-API.md).

This describes the wire protocol spoken by the classic XPilot meta server
(`meta.xpilot.org`, the `meta2` daemon), the XPilot 4.5.x game server
(`src/server/metaserver.c`) and the classic client (`src/client/welcome.c`).
It was written by observing the classic daemon's behaviour and reading the GPL
game server and client. It is the specification for this implementation and for
the black-box acceptance suite in [`acceptance/`](../acceptance).

Statements marked **classic quirk** are observable classic behaviour that no
known client depends on. The new implementation may differ there; see
"Deliberate differences" at the end.

## Ports

| Port | Proto | Name | Who talks to it |
| --- | --- | --- | --- |
| 5500 | UDP | server port | game servers register, update and unregister |
| 4401 | UDP | report port | `report` queries (used by meta replicas) |
| 4400 | TCP | user port | interactive telnet interface |
| 4401 | TCP | program port | dumps the server list and closes; used by clients |
| 4402 | TCP | FAQ port | dumps the FAQ and closes |
| 4403 | TCP | nick port | dumps the nickname list and closes (empty: no nick database) |

Game servers and clients find the meta by DNS (`meta.xpilot.org` and
`meta2.xpilot.org`) with compiled-in fallback IPs. Both names are contacted;
servers send every update to both, clients merge both lists.

## 1. Game server registration (UDP 5500)

### Datagram format

A datagram is a sequence of `\n`-terminated text lines, usually followed by a
single NUL byte (the game server sends `strlen + 1` bytes). The meta reads at
most 8192 bytes per datagram; anything beyond is lost.

Before parsing, the meta sanitises the whole datagram:

* every byte below 0x20 except `\n` becomes a space (the first NUL ends the text);
* every `:` becomes `;` (the colon is the field separator in listings).

Each line is split into three parts on runs of spaces: a verb, a key and the
rest of the line (the argument, which may contain spaces). Empty lines are
skipped.

### Registration / update

The 4.5.5 game server sends (one datagram, values from `Meta_update()`):

```
add server <hostname>
add users <active human players>
add version <version, e.g. 4.5.5>
add map <map name>
add sizeMap <w>x<h>            (printf "%3dx%3d")
add author <map author>
add bases <number of bases>
add fps <frames per second>
add port <contact port, normally 15345>
add mode <ok | locked | shutting down | locked and shutting down>
add teams <number of team bases>
add free <free bases: "=N", or "T=N,T=N,..." in team play>
add timing <0 | 1 (race map)>
add stime <seconds since server start>
add queue <queued players>
add sound <yes | no>
add players <nick>=<realname>@<host>[{team}],...   (omitted if nobody plays)
add status <free text, may span lines, runs to the end of the datagram>
```

Processing rules:

1. The first line must be `add server <hostname>`. A datagram whose first
   non-empty line is another `add` key is ignored. A datagram whose first verb
   is not `add` is a removal (below).
2. A server is identified by **source IP address and port number**. On
   `add server` the meta looks for an existing entry with the datagram's source
   IP and a port equal to the source port. If none exists a new entry is
   created with port = source port; otherwise its "last heard" time is
   refreshed. The game server sends from its contact socket, so source port and
   advertised port are the same.
3. `add port N` sets the advertised port. Any *other* entry with the same IP
   and port N is dropped, so there is at most one entry per IP:port.
4. Hostname: lower-cased. If it contains a dot it is used as is, otherwise the
   classic meta substitutes a reverse-DNS lookup of the source IP (falling back
   to the dotted IP).
5. Values are clipped: `version` 14, `mode` 30, `map` 30, `sizeMap` 10,
   `author` 40, `players` 1024, `sound` 10, `free` 50 characters. Numeric keys
   (`users bases fps port teams timing queue stime`) are parsed like C `atoi`:
   leading digits, otherwise 0.
6. `add users` also clears the player list, so `players` must come after it.
7. `add status` takes the rest of the datagram (all following lines included)
   as the status text and ends parsing.
8. Unknown keys are ignored.
9. **Version filter**: after parsing, a server whose version is exactly
   `X.Y.Z` (or `X.Y.Z-NT`) with `100X + 10Y + Z <= 450` is removed and not
   listed (stock releases older than 4.5.1 are refused for security reasons
   since 2002). Versions with any other suffix are kept. A malformed version is
   shown as `?.?.?`.

Defaults for keys a server never sent: version, map, sizeMap, author, mode,
players and free are empty; users, bases, fps, queue and stime are 0; teams
and timing are -1; sound is `NA`.

### Update frequency and expiry

* The game server sends an update on every relevant change (player joins or
  leaves, map change, lock, shutdown) and otherwise at least every 180 s
  (`GIVE_META_SERVER_A_HINT`), or sooner (min. 5 s) when the queue length
  changes.
* The meta drops a server it has not heard an `add server` from for more than
  **370 s** (`MAX_SILENT`). Expiry is checked lazily whenever a list is
  produced, so an expired server never appears in any output.

### Removal

On shutdown the game server sends:

```
server <hostname>
remove
```

(plus the trailing NUL). The meta removes the entry whose IP and port equal
the datagram's source IP and port; the hostname is not trusted. **Classic
quirk:** any datagram whose first verb is not `add` removes the entry
registered from that source IP:port.

## 2. Program port (TCP 4401): the list clients use

On connect the meta drops expired servers, writes one line per server and
closes the connection. It reads nothing. With no servers it closes without
sending anything. Lines end in a bare `\n`:

```
version:hostname:port:users:map:sizeMap:author:mode:bases:fps:players:sound:stime:teams:timing:ip:free:queue
```

| # | Field | Source |
| --- | --- | --- |
| 0 | version | `add version` |
| 1 | hostname | `add server` (after rule 4) |
| 2 | port | `add port` (or source port) |
| 3 | users | `add users` |
| 4 | map name | `add map` |
| 5 | map size | `add sizeMap` |
| 6 | author | `add author` |
| 7 | status | `add mode` (the client calls this "status") |
| 8 | bases | `add bases` |
| 9 | fps | `add fps` |
| 10 | player list | `add players` |
| 11 | sound | `add sound` |
| 12 | uptime | `add stime` (seconds) |
| 13 | team bases | `add teams` |
| 14 | timing | `add timing` |
| 15 | IP | datagram source IPv4 address, dotted quad |
| 16 | free bases | `add free` |
| 17 | queue | `add queue` |

Example:

```
4.5.5:xpilot.example.org:15345:2:My;Map:100x100:Me:ok:4:14:a=b@c,d=e@f:no:90000:0:0:203.0.113.7:=2:0
```

Servers are listed ordered by their *domain*: the hostname's labels after the
first one, reversed (`a.example.org` sorts as `org.example`). A new server goes
before existing servers with an equal domain.

### How the classic client reads it

`welcome.c` (`Get_meta_data` / `Add_meta_line`) connects to TCP 4401 on both
metas, reads until EOF, splits the data on `\n` (stripping one trailing `\r`)
and for each line:

* splits on `:` keeping empty fields, but a trailing empty field is not
  counted; it needs at least 18 fields (extra fields are ignored) and silently
  skips shorter lines;
* parses fields 2, 3, 8, 9, 12, 13 and 17 with `%u` and field 15 with
  `%u.%u.%u.%u` (each part <= 255); any failure discards the line;
* de-duplicates on (IP, port), keeping the entry with the larger uptime, and
  sorts by IP and port.

So every list line must have exactly 18 fields, colons must never appear inside
a value, and the IP field must be IPv4.

## 3. Report port (UDP 4401)

A request datagram (max 128 bytes) has the form `report <arg>`:

* `report all`: reply with one datagram containing the program-port lines of
  all servers heard from within the last 370 s;
* `report time=<unix time>`: the same, but only servers heard from after that
  time;
* anything else gets no reply.

The reply goes to the request's source address. It may be empty (zero-length
datagram) and is capped at about 16 KiB.

## 4. User port (TCP 4400): interactive interface

On connect the meta sends a welcome banner (CRLF line endings) ending with the
prompt `>`:

```

Welcome to the XPilot Meta server.

These are the available ports on the Meta server:
4400:   This port.  The interactive user port.
4401:   The program port.  It lists all info in one go and terminates.
...
Type "help" to list possible commands.
...
>
```

Input is processed one read at a time and **only the first line of each read
is used** (clients must wait for the prompt before sending the next command).
Telnet `IAC` option sequences, backspace processing and leading whitespace are
stripped and commands are case-insensitive. After every command the prompt `>`
is sent again. The connection is closed after 30 minutes idle. At most 40
interactive sessions are served at once.

| Command | Reply |
| --- | --- |
| `help` | command overview, starting with `Possible commands:` |
| `help <cmd>` | help for one command, starting with `HELP <CMD>` |
| `list` | one line per server (below), or `There are no servers reported to the Meta server.` |
| `2list` | like `list` but only servers with at least one user |
| `server` | the selected server's hostname, or `No server set yet` |
| `server <prefix>` | select the first server whose hostname starts with prefix (no output) |
| `status` | the selected server's `add status` text, or `No server set yet` |
| `faq` | the FAQ |
| `news` | the meta server news |
| `nicks` | the nickname list (empty: no nick database) |
| `quit`, `exit`, `done`, Ctrl-D | close the connection |
| anything else | nothing (just the prompt) |

`list` line format (C printf, CRLF):

```
%-15s:%-30s:%-6d:%-3d:%-10s:%s\r\n   version:hostname:port:users:uptime:map
```

Uptime is `NA` when stime is 0, otherwise `H.MM`, prefixed by `Nd ` when
stime exceeds one day (90000 s is `1d 1.00`, 3720 s is `1.02`). Example:

```
4.5.5          :test.example.org              :15345 :2  :1d 1.00   :My;Map
```

The classic daemon also accepts a nickname registration dialog (`nick`,
`removenick`) and unauthenticated operator commands prefixed by `meta`
(`meta users`, `meta who`, `meta time`, `meta quitm`, ...). These are not part
of this specification.

## 5. FAQ (TCP 4402) and nick (TCP 4403) ports

Both write a text file with CRLF line endings and close. At most 10 concurrent
connections each. The nick list is empty because the database is gone (the
Docker build of the classic meta already runs without it).

## 6. Reachability probing (optional)

Many game servers register while sitting behind NAT or a firewall, so clients
cannot actually reach them. When reachability probing is enabled, the meta
sends a short XPilot *contact* probe to each registered server's advertised
address and lists only the servers that reply; unanswered servers are hidden and
re-checked periodically, so a server that becomes unreachable drops off the list
and one that comes back reappears.

The probe is a 9-byte UDP datagram sent to the server's `(IP, advertised port)`:

```
offset  bytes        meaning
0..3    00 00 F4 ED  contact magic, big-endian (low 16 bits are the real
                     magic word, 0xF4ED; see src/common/pack.h in the game
                     source). The high (version) bits are zero.
4       70 ('p')     packet type
5       00
6..7    <src port>   big-endian UDP source port of the probe socket
8       01
```

A live XPilot server recognises the magic word and answers — with a contact
reply, or, because the version bits are zero, a version-mismatch reply. Either
reply proves the server is reachable; the meta only checks that *some* datagram
comes back within a timeout. No reply within the timeout marks the server
unreachable.

This mirrors the behaviour first implemented by Piotr Kamisiński's Python meta
server (GPL-2.0). It is off in the classic protocol (which lists every
registered server) and configurable here.

## Deliberate differences in the new implementation

* Stateless: no nickname database. `nick`/`removenick` answer that
  registration is not supported; `nicks` and port 4403 are empty.
* No `meta ...` operator commands (the classic ones are unauthenticated and
  include `meta quitm`, which stops the daemon).
* Hostnames without a dot are replaced by the source IP instead of a reverse
  DNS lookup (blocking lookups are slow, and the IP always works for clients).
* No legacy forwarding (`metaforward` from source port 5500), no hard-coded
  address blocks, no replica mode.
* Malformed versions are sanitised without touching neighbouring lines, and
  listings are never served from a stale per-second cache.
* Only a datagram whose first line is `server ...` followed by `remove`
  removes a server; other junk is ignored.
* Optional reachability probing (section 6): when enabled, only servers that
  answer a contact probe are listed. Off by convention in the classic protocol.
