"""Black-box acceptance suite for an XPilot meta server.

Talks to the meta only over its network ports (see docs/PROTOCOL.md), so it
runs unchanged against the classic C++ meta and against this implementation.
Python 3.9+ standard library only.

Configuration (environment):
  META_HOST           meta host name or IP (default 127.0.0.1)
  META_SERVER_PORT    UDP registration port (5500)
  META_REPORT_PORT    UDP report port (4401)
  META_USER_PORT      TCP interactive port (4400)
  META_PROG_PORT      TCP program port (4401)
  META_FAQ_PORT       TCP FAQ port (4402)
  META_NICK_PORT      TCP nick port (4403)
  META_EXPIRE         server expiry in seconds (370); the expiry test waits
                      this long, so run the meta with a short expiry
  META_IMPL           "classic" or "new": enables implementation-specific
                      tests for documented differences (default: none)
  GAMESERVER_HOST     hostname a real XPilot game server registers with;
                      enables the game-server compatibility test
  GAMESERVER_PORT     its contact port (15345)

Run:  python3 -m unittest -v acceptance/test_meta.py
"""
import os
import socket
import time
import unittest
import uuid

HOST = os.environ.get("META_HOST", "127.0.0.1")
SERVER_PORT = int(os.environ.get("META_SERVER_PORT", 5500))
REPORT_PORT = int(os.environ.get("META_REPORT_PORT", 4401))
USER_PORT = int(os.environ.get("META_USER_PORT", 4400))
PROG_PORT = int(os.environ.get("META_PROG_PORT", 4401))
FAQ_PORT = int(os.environ.get("META_FAQ_PORT", 4402))
NICK_PORT = int(os.environ.get("META_NICK_PORT", 4403))
EXPIRE = int(os.environ.get("META_EXPIRE", 370))
IMPL = os.environ.get("META_IMPL", "")
GAMESERVER_HOST = os.environ.get("GAMESERVER_HOST", "")
GAMESERVER_PORT = int(os.environ.get("GAMESERVER_PORT", 15345))

NUM_FIELDS = 18
F_VERSION, F_HOST, F_PORT, F_USERS, F_MAP, F_SIZE, F_AUTHOR, F_MODE, \
    F_BASES, F_FPS, F_PLAYERS, F_SOUND, F_STIME, F_TEAMS, F_TIMING, F_IP, \
    F_FREE, F_QUEUE = range(NUM_FIELDS)


_META_IP = None


def meta_addr(port):
    global _META_IP
    if _META_IP is None:
        _META_IP = socket.gethostbyname(HOST)
    return (_META_IP, port)


# --------------------------------------------------------------------------
# Network helpers


def tcp_dump(port, timeout=5.0):
    """Connect, read until the meta closes the connection."""
    with socket.create_connection(meta_addr(port), timeout=timeout) as s:
        chunks = []
        while True:
            b = s.recv(65536)
            if not b:
                break
            chunks.append(b)
    return b"".join(chunks)


def program_lines():
    data = tcp_dump(PROG_PORT).decode("latin-1")
    return [l for l in data.split("\n") if l]


def program_records():
    return [l.split(":") for l in program_lines()]


def wait_for(pred, timeout=3.0, step=0.1):
    deadline = time.time() + timeout
    while True:
        v = pred()
        if v:
            return v
        if time.time() > deadline:
            return v
        time.sleep(step)


class FakeServer:
    """A fake game server: one UDP socket, like the contact socket."""

    def __init__(self, host=None, port=0):
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("", port))
        self.sock.connect(meta_addr(SERVER_PORT))
        self.ip, self.port = self.sock.getsockname()
        self.host = host or "t%s.example.org" % uuid.uuid4().hex[:8]

    def send(self, data):
        if isinstance(data, str):
            data = data.encode("latin-1")
        self.sock.send(data)

    def packet(self, **kw):
        f = dict(users=0, version="4.5.5", map="Test Map", sizeMap="100x100",
                 author="Tester", bases=4, fps=14, port=self.port, mode="ok",
                 teams=0, free="=4", timing=0, stime=600, queue=0, sound="no")
        players = kw.pop("players", None)
        status = kw.pop("status", "test status")
        server = kw.pop("server", self.host)
        f.update(kw)
        lines = ["add server %s" % server]
        lines += ["add %s %s" % (k, v) for k, v in f.items() if v is not None]
        if players:
            lines.append("add players %s" % players)
        if status is not None:
            lines.append("add status %s" % status)
        return "\n".join(lines) + "\n\0"

    def register(self, **kw):
        self.send(self.packet(**kw))

    def remove(self):
        self.send("server %s\nremove\0" % self.host)

    def record(self):
        for r in program_records():
            if len(r) >= NUM_FIELDS and r[F_HOST] == self.host.lower() \
                    and r[F_PORT] == str(self.port_adv):
                return r
        return None

    port_adv = property(lambda self: getattr(self, "_adv", self.port))

    def wait_listed(self, timeout=3.0):
        return wait_for(self.record, timeout)

    def wait_unlisted(self, timeout=3.0):
        return wait_for(lambda: self.record() is None, timeout)

    def close(self):
        self.sock.close()


class Interactive:
    """Client for the TCP user port. Sends one command per prompt."""

    def __init__(self):
        self.sock = socket.create_connection(meta_addr(USER_PORT), timeout=5)
        self.banner = self.read_prompt()

    def read_prompt(self, timeout=5.0):
        buf = b""
        deadline = time.time() + timeout
        while time.time() < deadline:
            self.sock.settimeout(max(0.05, deadline - time.time()))
            try:
                b = self.sock.recv(65536)
            except socket.timeout:
                break
            if not b:
                self.closed = True
                break
            buf += b
            if buf.endswith(b">"):
                # make sure nothing else is queued behind the prompt
                self.sock.settimeout(0.15)
                try:
                    more = self.sock.recv(65536)
                except socket.timeout:
                    break
                if not more:
                    self.closed = True
                    break
                buf += more
        return buf.decode("latin-1")

    def cmd(self, line):
        if isinstance(line, str):
            line = line.encode("latin-1") + b"\r\n"
        self.sock.sendall(line)
        out = self.read_prompt()
        assert out.endswith(">"), "no prompt after %r: %r" % (line, out[-200:])
        return out[:-1]

    def is_closed(self, timeout=3.0):
        self.sock.settimeout(timeout)
        try:
            while True:
                b = self.sock.recv(65536)
                if not b:
                    return True
        except (socket.timeout, ConnectionResetError):
            return False

    def close(self):
        self.sock.close()


def report(request, timeout=2.0):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(timeout)
    try:
        s.sendto(request, meta_addr(REPORT_PORT))
        try:
            return s.recv(65536)
        except socket.timeout:
            return None
    finally:
        s.close()


def client_parse(line):
    """Re-implementation of the classic client's Add_meta_line()
    (src/client/welcome.c, GPL). Returns a dict or None if rejected."""
    if line.endswith("\r"):
        line = line[:-1]
    fields = line.split(":")
    if fields and fields[-1] == "":
        fields = fields[:-1]      # my_strtok() drops a trailing empty field
    if len(fields) < NUM_FIELDS:
        return None

    def u(s):
        s = s.strip()
        neg = s.startswith("-")
        digits = s[1:] if neg or s.startswith("+") else s
        n = ""
        for c in digits:
            if not c.isdigit():
                break
            n += c
        if not n:
            raise ValueError(s)
        v = int(n)
        return (-v) & 0xFFFFFFFF if neg else v & 0xFFFFFFFF

    try:
        r = dict(version=fields[0], hostname=fields[1], port=u(fields[2]),
                 users=u(fields[3]), map=fields[4], bases=u(fields[8]),
                 fps=u(fields[9]), uptime=u(fields[12]),
                 teambases=u(fields[13]), queue=u(fields[17]))
        parts = [u(p) for p in fields[15].split(".")[:4]]
        if len(parts) != 4 or any(p > 255 for p in parts):
            return None
        r["ip"] = ".".join(map(str, parts))
    except ValueError:
        return None
    return r


# --------------------------------------------------------------------------


class MetaTestCase(unittest.TestCase):
    def setUp(self):
        self.servers = []

    def tearDown(self):
        for s in self.servers:
            try:
                s.remove()
            except OSError:
                pass
        for s in self.servers:
            s.wait_unlisted(2)
            s.close()

    def server(self, **kw):
        s = FakeServer(**kw)
        self.servers.append(s)
        return s


class T01Registration(MetaTestCase):
    def test_register_full_record(self):
        s = self.server()
        s.register(users=2, map="Planet X", sizeMap="200x150", author="Jane Doe",
                   bases=8, fps=16, mode="ok", teams=2, free="=6", timing=1,
                   stime=12345, queue=3, sound="yes",
                   players="ann=Ann@a.example,bob=Bob@b.example",
                   status="hello world")
        r = s.wait_listed()
        self.assertIsNotNone(r, "server not listed on program port")
        self.assertEqual(len(r), NUM_FIELDS)
        expected = {F_VERSION: "4.5.5", F_HOST: s.host, F_PORT: str(s.port),
                    F_USERS: "2", F_MAP: "Planet X", F_SIZE: "200x150",
                    F_AUTHOR: "Jane Doe", F_MODE: "ok", F_BASES: "8",
                    F_FPS: "16", F_PLAYERS: "ann=Ann@a.example,bob=Bob@b.example",
                    F_SOUND: "yes", F_STIME: "12345", F_TEAMS: "2",
                    F_TIMING: "1", F_IP: s.ip, F_FREE: "=6", F_QUEUE: "3"}
        for i, v in expected.items():
            self.assertEqual(r[i], v, "field %d" % i)

    def test_exact_program_line(self):
        s = self.server()
        s.register(users=1, map="M", sizeMap="10x10", author="A", bases=2,
                   fps=12, mode="locked", teams=0, free="=1", timing=0,
                   stime=60, queue=0, sound="no", players="p=r@h")
        self.assertIsNotNone(s.wait_listed())
        want = "4.5.5:%s:%d:1:M:10x10:A:locked:2:12:p=r@h:no:60:0:0:%s:=1:0" % (
            s.host, s.port, s.ip)
        self.assertIn(want, program_lines())

    def test_minimal_registration_defaults(self):
        s = self.server()
        s.send("add server %s\n\0" % s.host)
        self.assertIsNotNone(s.wait_listed())
        want = ":%s:%d:0:::::0:0::NA:0:-1:-1:%s::0" % (s.host, s.port, s.ip)
        self.assertIn(want, program_lines())

    def test_hostname_lowercased(self):
        s = self.server(host="MiXeD.Example.ORG")
        s.register()
        s.host = s.host.lower()
        self.assertIsNotNone(s.wait_listed())

    def test_undotted_hostname_is_resolved(self):
        s = self.server(host="nodotsname%s" % uuid.uuid4().hex[:6])
        s.register(map="undotted-%s" % s.port)
        rec = wait_for(lambda: [r for r in program_records()
                                if r[F_MAP] == "undotted-%s" % s.port])
        self.assertTrue(rec, "server with undotted hostname not listed")
        self.assertTrue(rec[0][F_HOST])
        self.assertNotEqual(rec[0][F_HOST], s.host)
        s.host = rec[0][F_HOST]      # so tearDown's wait works

    def test_without_trailing_nul(self):
        s = self.server()
        s.send(s.packet().rstrip("\0"))
        self.assertIsNotNone(s.wait_listed())

    def test_advertised_port_differs_from_source(self):
        s = self.server()
        adv = 20000 + (s.port % 10000)
        s._adv = adv
        s.register(port=adv)
        r = s.wait_listed()
        self.assertIsNotNone(r)
        self.assertEqual(r[F_PORT], str(adv))
        time.sleep(1.1)
        s.register(port=adv, users=5)
        self.assertTrue(wait_for(lambda: (s.record() or [None] * 4)[F_USERS] == "5"))
        same = [x for x in program_records() if x[F_HOST] == s.host]
        self.assertEqual(len(same), 1, "duplicate entries: %r" % same)


class T02Updates(MetaTestCase):
    def test_update_replaces_fields(self):
        s = self.server()
        s.register(users=0, map="First")
        self.assertIsNotNone(s.wait_listed())
        time.sleep(1.1)
        s.register(users=3, map="Second", players="a=b@c,d=e@f,g=h@i", queue=2)
        r = wait_for(lambda: (lambda r: r if r and r[F_MAP] == "Second" else None)(s.record()))
        self.assertIsNotNone(r, "update not reflected")
        self.assertEqual(r[F_USERS], "3")
        self.assertEqual(r[F_QUEUE], "2")
        self.assertEqual(r[F_PLAYERS], "a=b@c,d=e@f,g=h@i")
        self.assertEqual(len([x for x in program_records() if x[F_HOST] == s.host]), 1)

    def test_users_clears_players(self):
        s = self.server()
        s.register(users=1, players="a=b@c")
        self.assertIsNotNone(s.wait_listed())
        time.sleep(1.1)
        s.register(users=0, players=None)
        r = wait_for(lambda: (lambda r: r if r and r[F_USERS] == "0" else None)(s.record()))
        self.assertIsNotNone(r)
        self.assertEqual(r[F_PLAYERS], "")

    def test_remove(self):
        s = self.server()
        s.register()
        self.assertIsNotNone(s.wait_listed())
        s.remove()
        self.assertTrue(s.wait_unlisted(), "server still listed after remove")

    def test_remove_from_other_port_ignored(self):
        s = self.server()
        s.register()
        self.assertIsNotNone(s.wait_listed())
        other = self.server(host=s.host)
        other.remove()
        time.sleep(0.5)
        self.assertIsNotNone(s.record(), "removed by a different source port")

    def test_reregister_after_remove(self):
        s = self.server()
        s.register()
        self.assertIsNotNone(s.wait_listed())
        s.remove()
        self.assertTrue(s.wait_unlisted())
        s.register(map="Again")
        r = s.wait_listed()
        self.assertIsNotNone(r)
        self.assertEqual(r[F_MAP], "Again")


class T03Expiry(MetaTestCase):
    def test_expiry(self):
        if EXPIRE > 60 and not os.environ.get("SLOW"):
            self.skipTest("META_EXPIRE=%d; set SLOW=1 or run the meta with a short expiry" % EXPIRE)
        s = self.server()
        s.register()
        t0 = time.time()
        self.assertIsNotNone(s.wait_listed())
        time.sleep(max(0, EXPIRE - 3 - (time.time() - t0)))
        self.assertIsNotNone(s.record(), "expired too early")
        self.assertIsNotNone(report(b"report all"))
        gone = wait_for(lambda: s.record() is None, timeout=8, step=0.5)
        self.assertTrue(gone, "not expired after %ds" % (EXPIRE + 5))
        self.assertNotIn(s.host, (report(b"report all") or b"").decode("latin-1"))

    def test_update_keeps_alive(self):
        if EXPIRE > 60 and not os.environ.get("SLOW"):
            self.skipTest("long expiry")
        s = self.server()
        s.register()
        t0 = time.time()
        self.assertIsNotNone(s.wait_listed())
        while time.time() - t0 < EXPIRE + 4:
            time.sleep(EXPIRE / 3.0)
            s.register()
        self.assertIsNotNone(s.record(), "expired despite updates")


class T04MultipleServers(MetaTestCase):
    def test_many_servers(self):
        ss = [self.server() for _ in range(12)]
        for i, s in enumerate(ss):
            s.register(users=i % 3, map="Map %d" % i)
        for s in ss:
            self.assertIsNotNone(s.wait_listed(), s.host)
        hosts = [r[F_HOST] for r in program_records()]
        for s in ss:
            self.assertEqual(hosts.count(s.host), 1)

    def test_same_host_different_ports(self):
        a = self.server(host="shared.example.org")
        b = self.server(host="shared.example.org")
        a.register(map="A")
        b.register(map="B")
        self.assertIsNotNone(a.wait_listed())
        self.assertIsNotNone(b.wait_listed())
        a.remove()
        self.assertTrue(a.wait_unlisted())
        self.assertIsNotNone(b.record())

    def test_order_by_domain(self):
        tag = uuid.uuid4().hex[:6]
        names = ["x.zz%s.net" % tag, "y.aa%s.com" % tag, "z.mm%s.com" % tag]
        ss = [self.server(host=n) for n in names]
        for s in ss:
            s.register()
        for s in ss:
            self.assertIsNotNone(s.wait_listed())
        order = [r[F_HOST] for r in program_records() if r[F_HOST] in names]
        self.assertEqual(order, ["y.aa%s.com" % tag, "z.mm%s.com" % tag, "x.zz%s.net" % tag])


class T05Sanitising(MetaTestCase):
    def test_colons_and_control_chars(self):
        s = self.server()
        s.register(map="a:b\tc", author="x:y", players="n=r@h:1")
        r = s.wait_listed()
        self.assertIsNotNone(r)
        self.assertEqual(len(r), NUM_FIELDS)
        self.assertEqual(r[F_MAP], "a;b c")
        self.assertEqual(r[F_AUTHOR], "x;y")
        self.assertEqual(r[F_PLAYERS], "n=r@h;1")

    def test_length_limits(self):
        s = self.server()
        s.register(version="4.5.5-" + "v" * 30, map="M" * 50, sizeMap="1" * 20,
                   author="A" * 60, mode="o" * 40, sound="s" * 20, free="=" + "9" * 70,
                   players="p" * 2000)
        r = s.wait_listed()
        self.assertIsNotNone(r)
        self.assertEqual(r[F_VERSION], ("4.5.5-" + "v" * 30)[:14])
        self.assertEqual(r[F_MAP], "M" * 30)
        self.assertEqual(r[F_SIZE], "1" * 10)
        self.assertEqual(r[F_AUTHOR], "A" * 40)
        self.assertEqual(r[F_MODE], "o" * 30)
        self.assertEqual(r[F_SOUND], "s" * 10)
        self.assertEqual(r[F_FREE], ("=" + "9" * 70)[:50])
        self.assertEqual(r[F_PLAYERS], "p" * 1024)

    def test_numeric_parsing(self):
        s = self.server()
        s.register(users="7abc", bases="x", fps=" 25", queue="")
        r = s.wait_listed()
        self.assertIsNotNone(r)
        self.assertEqual(r[F_USERS], "7")
        self.assertEqual(r[F_BASES], "0")
        self.assertEqual(r[F_QUEUE], "0")

    def test_old_versions_refused(self):
        for v in ("4.5.0", "4.1.0", "3.8.2", "4.5.0-NT"):
            s = self.server()
            s.register(version=v)
            time.sleep(0.4)
            self.assertIsNone(s.record(), "version %s should not be listed" % v)
        for v in ("4.5.1", "4.5.5", "4.5.0-custom", "4.5.4X"):
            s = self.server()
            s.register(version=v)
            r = s.wait_listed()
            self.assertIsNotNone(r, "version %s should be listed" % v)
            self.assertEqual(r[F_VERSION], v)

    def test_multiline_status(self):
        s = self.server()
        s.register(status="line one\nline two\nadd users 99")
        r = s.wait_listed()
        self.assertIsNotNone(r)
        self.assertEqual(r[F_USERS], "0", "text after 'add status' must not be parsed")


class T06Malformed(MetaTestCase):
    def test_garbage_does_not_break_meta(self):
        keeper = self.server()
        keeper.register(map="Keeper")
        self.assertIsNotNone(keeper.wait_listed())
        # Malformed-but-tolerated inputs (no crash on the classic reference).
        # Packets that crash the classic daemon live in test_robustness.py.
        junk = [b"\xff" * 100, b"A" * 9000, b"add\n", b"add server\n",
                b"add users 5\n", b"remove\n", b"server\n", b"add  \n\0",
                b"add server " + b"h" * 5000, b"report all",
                b"add users 3\nadd server late.example.org\n",
                "add server ünï.example.org\nadd map Kärtchen\n".encode("utf-8")]
        for j in junk:
            g = self.server(host="junk.invalid")
            g.send(j)
        time.sleep(0.5)
        self.assertIsNotNone(keeper.record(), "existing server lost")
        recs = program_records()
        for r in recs:
            self.assertEqual(len(r), NUM_FIELDS, r)
        self.assertNotIn("late.example.org", [r[F_HOST] for r in recs])
        i = Interactive()
        self.assertIn("Welcome", i.banner)
        i.close()

    def test_add_without_server_line_ignored(self):
        s = self.server()
        s.send("add users 3\nadd map Orphan\n\0")
        time.sleep(0.5)
        self.assertNotIn("Orphan", [r[F_MAP] for r in program_records()])

    def test_oversize_datagram(self):
        s = self.server()
        pkt = s.packet(players="q" * 900, status="S" * 20000)
        s.send(pkt)
        r = s.wait_listed()
        self.assertIsNotNone(r)
        self.assertEqual(r[F_PLAYERS], "q" * 900)


class T07ProgramPort(MetaTestCase):
    def test_closes_after_dump_and_parses_like_client(self):
        ss = [self.server() for _ in range(3)]
        for s in ss:
            s.register(users=1, players="a=b@c", teams=2, timing=1)
        for s in ss:
            self.assertIsNotNone(s.wait_listed())
        t = time.time()
        data = tcp_dump(PROG_PORT).decode("latin-1")
        self.assertLess(time.time() - t, 3, "program port did not close")
        self.assertTrue(data.endswith("\n"))
        self.assertNotIn("\r", data)
        for line in data.split("\n")[:-1]:
            self.assertEqual(line.count(":"), NUM_FIELDS - 1, line)
            self.assertIsNotNone(client_parse(line), "client would reject: " + line)
        parsed = [client_parse(l) for l in data.split("\n")[:-1]]
        for s in ss:
            self.assertIn((s.ip, s.port), [(p["ip"], p["port"]) for p in parsed])

    def test_program_port_ignores_input(self):
        s = self.server()
        s.register()
        self.assertIsNotNone(s.wait_listed())
        # The program port writes the list and closes without ever reading.
        # Writing to it may therefore race with the close and raise RST; the
        # listing we already received must still be complete.
        with socket.create_connection(meta_addr(PROG_PORT), timeout=5) as c:
            data = b""
            try:
                c.sendall(b"list\r\nhelp\r\n")
                while True:
                    b = c.recv(65536)
                    if not b:
                        break
                    data += b
            except ConnectionResetError:
                pass
        self.assertIn(s.host.encode(), data)

    def test_concurrent_program_clients(self):
        s = self.server()
        s.register()
        self.assertIsNotNone(s.wait_listed())
        socks = [socket.create_connection(meta_addr(PROG_PORT), timeout=5) for _ in range(20)]
        for c in socks:
            data = b""
            while True:
                b = c.recv(65536)
                if not b:
                    break
                data += b
            c.close()
            self.assertIn(s.host.encode(), data)


class T08ReportPort(MetaTestCase):
    def test_report_all(self):
        s = self.server()
        s.register(map="Reported")
        self.assertIsNotNone(s.wait_listed())
        rep = report(b"report all")
        self.assertIsNotNone(rep, "no reply to 'report all'")
        lines = rep.decode("latin-1").split("\n")
        self.assertIn(s.host, [l.split(":")[F_HOST] for l in lines if l])
        prog = program_lines()
        for l in lines:
            if l:
                self.assertIn(l, prog)

    def test_report_time(self):
        s = self.server()
        s.register()
        self.assertIsNotNone(s.wait_listed())
        past = report(b"report time=%d" % (time.time() - 100))
        self.assertIsNotNone(past)
        self.assertIn(s.host.encode(), past)
        future = report(b"report time=%d" % (time.time() + 1000))
        self.assertEqual(future, b"", "expected an empty datagram")

    def test_report_bad_requests(self):
        for req in (b"report", b"report bogus", b"hello", b"x" * 500):
            self.assertIsNone(report(req, timeout=0.7), req)
        self.assertIsNotNone(report(b"report all"), "report port dead after junk")


class T09UserPort(MetaTestCase):
    def setUp(self):
        super().setUp()
        self.i = Interactive()

    def tearDown(self):
        self.i.close()
        super().tearDown()

    def test_banner(self):
        b = self.i.banner
        self.assertIn("Welcome to the XPilot Meta server.", b)
        for p in ("4400:", "4401:", "4402:", "4403:"):
            self.assertIn(p, b)
        self.assertIn('Type "help" to list possible commands.', b)
        self.assertTrue(b.endswith("\r\n>"))
        self.assertIn("\r\n", b)

    def test_help(self):
        out = self.i.cmd("help")
        self.assertIn("Possible commands:", out)
        for c in ("HELP", "LIST", "QUIT", "SERVER", "STATUS", "FAQ"):
            self.assertIn(c, out)
        self.assertIn("HELP LIST", self.i.cmd("help list"))
        self.assertIn("HELP SERVER", self.i.cmd("HELP Server"))
        self.assertIn("Possible commands:", self.i.cmd("help nonsense"))

    def test_list_format(self):
        s = self.server()
        s.register(users=2, stime=90000, map="Long Day")
        t = self.server()
        t.register(users=0, stime=3720, map="Short")
        u = self.server()
        u.register(users=0, stime=0, map="Fresh")
        for x in (s, t, u):
            self.assertIsNotNone(x.wait_listed())
        out = self.i.cmd("list")
        self.assertIn("%-15s:%-30s:%-6d:%-3d:%-10s:%s\r\n" % ("4.5.5", s.host, s.port, 2, "1d 1.00", "Long Day"), out)
        self.assertIn("%-15s:%-30s:%-6d:%-3d:%-10s:%s\r\n" % ("4.5.5", t.host, t.port, 0, "1.02", "Short"), out)
        self.assertIn("%-15s:%-30s:%-6d:%-3d:%-10s:%s\r\n" % ("4.5.5", u.host, u.port, 0, "NA", "Fresh"), out)
        out2 = self.i.cmd("2list")
        self.assertIn(s.host, out2)
        self.assertNotIn(t.host, out2)
        self.assertNotIn(u.host, out2)
        self.assertIn(s.host, self.i.cmd("LIST"))

    def test_list_empty(self):
        if program_lines():
            self.skipTest("other servers are registered on this meta")
        self.assertIn("There are no servers reported to the Meta server.", self.i.cmd("list"))

    def test_server_and_status(self):
        self.assertIn("No server set yet", self.i.cmd("server"))
        self.assertIn("No server set yet", self.i.cmd("status"))
        s = self.server()
        s.register(status="Status of the test server\nwith two lines")
        self.assertIsNotNone(s.wait_listed())
        self.i.cmd("server " + s.host[:9])
        self.assertIn(s.host, self.i.cmd("server"))
        out = self.i.cmd("status")
        self.assertIn("Status of the test server", out)
        self.assertIn("with two lines", out)

    def test_unknown_command_and_blank(self):
        self.assertEqual(self.i.cmd("frobnicate").strip(), "")
        self.assertEqual(self.i.cmd("").strip(), "")

    def test_telnet_negotiation_stripped(self):
        s = self.server()
        s.register()
        self.assertIsNotNone(s.wait_listed())
        out = self.i.cmd(b"\xff\xfb\x01\xff\xfd\x03  list\r\n")
        self.assertIn(s.host, out)

    def test_faq_news_nicks(self):
        faq = self.i.cmd("faq")
        self.assertIn("XPilot", faq)
        self.assertGreater(len(faq), 1000)
        self.i.cmd("news")
        self.i.cmd("nicks")
        self.assertIn("Possible commands:", self.i.cmd("help"))

    def test_quit_variants(self):
        for q in ("quit", "QUIT", "exit", "done", "\x04"):
            i = Interactive()
            i.sock.sendall(q.encode() + b"\r\n")
            self.assertTrue(i.is_closed(), "%r did not close" % q)
            i.close()

    def test_many_sessions(self):
        sessions = [Interactive() for _ in range(10)]
        for s in sessions:
            self.assertIn("Welcome", s.banner)
            s.cmd("help")
            s.close()


class T10TextPorts(unittest.TestCase):
    def test_faq_port(self):
        data = tcp_dump(FAQ_PORT).decode("latin-1")
        self.assertIn("XPilot", data)
        self.assertGreater(len(data), 1000)
        body = data.rstrip("\r\n")
        self.assertNotIn("\n", body.replace("\r\n", ""), "lines must end in CRLF")

    def test_nick_port(self):
        data = tcp_dump(NICK_PORT)
        self.assertEqual(data.strip(), b"", "nick list should be empty (no nick database)")


@unittest.skipUnless(GAMESERVER_HOST, "GAMESERVER_HOST not set")
class T11GameServer(unittest.TestCase):
    """A real classic game server (xpilot-classic-server:4.5.5) is pointed
    at this meta by the runner script."""

    def test_game_server_registers(self):
        def find():
            for line in program_lines():
                f = line.split(":")
                if f[F_HOST] == GAMESERVER_HOST and f[F_PORT] == str(GAMESERVER_PORT):
                    return line
        line = wait_for(find, timeout=60, step=1)
        self.assertIsNotNone(line, "game server never registered")
        f = line.split(":")
        self.assertEqual(len(f), NUM_FIELDS)
        self.assertTrue(f[F_VERSION].startswith("4.5."), f[F_VERSION])
        self.assertRegex(f[F_SIZE], r"^\s*\d+x\s*\d+$")
        self.assertIn(f[F_MODE], ("ok", "locked"))
        self.assertGreater(int(f[F_BASES]), 0)
        p = client_parse(line)
        self.assertIsNotNone(p, "client would reject " + line)
        self.assertEqual(p["port"], GAMESERVER_PORT)
        i = Interactive()
        self.assertIn(GAMESERVER_HOST, i.cmd("list"))
        i.cmd("server " + GAMESERVER_HOST)
        st = i.cmd("status")
        self.assertTrue(st.strip(), "empty status from real game server")
        i.close()


class T12Differences(MetaTestCase):
    """Documented differences (docs/PROTOCOL.md, last section)."""

    @unittest.skipUnless(IMPL == "new", "new implementation only")
    def test_nick_registration_unsupported(self):
        i = Interactive()
        out = i.cmd("nick")
        self.assertIn("not supported", out.lower())
        self.assertIn("Possible commands:", i.cmd("help"))
        i.close()

    @unittest.skipUnless(IMPL == "new", "new implementation only")
    def test_meta_operator_commands_disabled(self):
        i = Interactive()
        i.cmd("meta quitm")
        i.close()
        time.sleep(0.3)
        j = Interactive()
        self.assertIn("Welcome", j.banner)
        j.close()

    @unittest.skipUnless(IMPL == "classic", "classic only")
    def test_classic_nick_dialog(self):
        i = Interactive()
        i.sock.sendall(b"nick\r\n")
        time.sleep(0.3)
        self.assertIn(b"Enter your favourite nickname", i.sock.recv(4096))
        i.close()


if __name__ == "__main__":
    unittest.main(verbosity=2)
