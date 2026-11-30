"""Black-box reachability tests for an XPilot meta server.

These cover the reachability-probing behaviour: the meta pings each registered
game server's advertised address and lists only the servers that reply, so a
server behind NAT or a firewall (that registers but can't be reached) stays off
the list clients see. This diverges from the classic meta, which lists every
registered server, so the tests run only against an implementation started with
probing enabled.

The probe logic is Piotr Kamisiński's (see README Credits); these tests verify
an independent, black-box reimplementation of that behaviour.

Extra configuration (environment), in addition to those in test_meta:
  META_PROBE            "1" if the meta under test was started with probing on;
                        the tests here are skipped otherwise
  META_PROBE_INTERVAL   the meta's per-server probe interval in seconds, so the
                        waits can be sized to it (default 2)

Run:  META_PROBE=1 python3 -m unittest -v acceptance/test_reachability.py
"""
import os
import socket
import threading
import time
import unittest
import uuid

from test_meta import (
    meta_addr, program_records, wait_for,
    NUM_FIELDS, F_HOST, F_PORT, SERVER_PORT, EXPIRE,
)

PROBE = os.environ.get("META_PROBE", "") == "1"
PROBE_INTERVAL = int(os.environ.get("META_PROBE_INTERVAL", 2))
# generous allowance: a couple of probe intervals plus timeout + scheduling
SETTLE = max(8.0, PROBE_INTERVAL * 3 + 4.0)


class ProbeServer:
    """A fake game server with a real (unconnected) contact socket.

    Unlike test_meta.FakeServer (a connected socket, used only to send), this
    one actually listens on its contact port and can answer the meta's contact
    probe, so the meta can classify it reachable or not. Toggle `answering` to
    make it reachable or unreachable; a keepalive thread re-registers so it does
    not expire during a test.
    """

    def __init__(self, answering=True):
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("", 0))
        self.sock.settimeout(0.2)
        self.ip, self.port = self.sock.getsockname()
        self.host = "r%s.example.org" % uuid.uuid4().hex[:8]
        self.answering = answering
        self._running = True
        self._lock = threading.Lock()
        self.register()
        self._responder = threading.Thread(target=self._serve, daemon=True)
        self._responder.start()
        self._keepalive = threading.Thread(target=self._keep, daemon=True)
        self._keepalive.start()

    def _packet(self):
        f = dict(users=0, version="4.5.5", map="Reach Map", sizeMap="100x100",
                 author="Tester", bases=4, fps=14, port=self.port, mode="ok",
                 teams=0, free="=4", timing=0, stime=600, queue=0, sound="no")
        lines = ["add server %s" % self.host]
        lines += ["add %s %s" % (k, v) for k, v in f.items()]
        lines.append("add status reachability test")
        return ("\n".join(lines) + "\n\0").encode("latin-1")

    def register(self):
        self.sock.sendto(self._packet(), meta_addr(SERVER_PORT))

    def _keep(self):
        step = max(1.0, min(EXPIRE / 3.0, 5.0))
        while self._running:
            time.sleep(step)
            try:
                self.register()
            except OSError:
                break

    def _serve(self):
        while self._running:
            try:
                _data, addr = self.sock.recvfrom(512)
            except socket.timeout:
                continue
            except OSError:
                break
            # A datagram from the meta's probe socket (any address that is not
            # the registration port) is a contact probe. Reply if answering.
            if addr[1] == SERVER_PORT:
                continue
            with self._lock:
                answer = self.answering
            if answer:
                try:
                    # Any datagram back proves reachability (the classic server
                    # replies with a contact or version-mismatch packet).
                    self.sock.sendto(b"\x00\x00\xf4\xed", addr)
                except OSError:
                    pass

    def set_answering(self, value):
        with self._lock:
            self.answering = value

    def record(self):
        for r in program_records():
            if len(r) >= NUM_FIELDS and r[F_HOST] == self.host.lower() \
                    and r[F_PORT] == str(self.port):
                return r
        return None

    def wait_listed(self, timeout=None):
        return wait_for(lambda: self.record() is not None,
                        timeout or SETTLE, step=0.25)

    def wait_unlisted(self, timeout=None):
        return wait_for(lambda: self.record() is None,
                        timeout or SETTLE, step=0.25)

    def close(self):
        self._running = False
        try:
            self.sock.close()
        except OSError:
            pass


@unittest.skipUnless(PROBE, "requires a meta started with reachability probing")
class T20Reachability(unittest.TestCase):
    def setUp(self):
        self.servers = []

    def tearDown(self):
        for s in self.servers:
            s.close()

    def mk(self, answering):
        s = ProbeServer(answering=answering)
        self.servers.append(s)
        return s

    def test_reachable_server_is_listed(self):
        s = self.mk(answering=True)
        self.assertTrue(s.wait_listed(),
                        "a server that answers the probe should be listed")

    def test_unreachable_server_is_not_listed(self):
        # A control server that answers proves the meta is listing at all.
        good = self.mk(answering=True)
        bad = self.mk(answering=False)
        self.assertTrue(good.wait_listed(),
                        "reachable control server should be listed")
        # Give the meta ample time to probe the unreachable one, then confirm
        # it is still absent.
        time.sleep(SETTLE)
        self.assertIsNone(bad.record(),
                          "a registered but unreachable server must not be listed")
        self.assertIsNotNone(good.record(),
                             "reachable control server should stay listed")

    def test_flapping(self):
        s = self.mk(answering=True)
        self.assertTrue(s.wait_listed(), "should list while reachable")
        # Goes unreachable -> should drop off after the next probe fails.
        s.set_answering(False)
        self.assertTrue(s.wait_unlisted(),
                        "should drop off the list once it stops answering")
        # Comes back -> should reappear.
        s.set_answering(True)
        self.assertTrue(s.wait_listed(),
                        "should reappear once it answers again")


if __name__ == "__main__":
    unittest.main(verbosity=2)
