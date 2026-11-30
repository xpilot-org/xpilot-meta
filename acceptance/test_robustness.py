"""Robustness checks for an XPilot meta server.

These feed the server port (UDP 5500) packets that the *classic* C++ meta
server crashes on (a NULL dereference in Check_version() when a datagram sets
no server, e.g. an empty, NUL-only or all-control-character datagram). They
document the main reliability motivation for the clean-room rewrite.

  META_IMPL=new      the meta must survive every packet (tests run)
  META_IMPL=classic  the crash is expected; each test is reported as an
                     expected failure so a classic run still reports success
  META_IMPL unset    tests run (treated like "new")

Shares its helpers with test_meta.py. Run both modules together:
  python3 -m unittest -v acceptance.test_meta acceptance.test_robustness
"""
import os
import socket
import time
import unittest

from test_meta import (FakeServer, Interactive, program_lines, report,
                        meta_addr, SERVER_PORT, REPORT_PORT, IMPL)

HOSTILE = {
    "empty_datagram": b"",
    "single_nul": b"\0",
    "newlines_only": b"\n\n\n",
    "spaces_only": b"    \n   \n",
    "leading_control_bytes": bytes(range(256)) * 4,
    "add_server_no_name_then_junk": b"add server\n\xff\xfe\n",
    "many_empty_lines_then_add_key": b"\n\n\nadd users 3\n",
}

classic_xfail = unittest.expectedFailure if IMPL == "classic" else (lambda f: f)


def meta_alive():
    """True if the meta still answers on the program port."""
    try:
        with socket.create_connection(meta_addr(4401), timeout=3):
            pass
        program_lines()
        return True
    except OSError:
        return False


class Robustness(unittest.TestCase):
    def _hostile(self, payload):
        # a healthy server we expect to still be listed afterwards
        keeper = FakeServer()
        keeper.register(map="Keeper")
        self.assertTrue(keeper.wait_listed(), "setup: keeper not listed")
        try:
            s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            s.sendto(payload, meta_addr(SERVER_PORT))
            s.close()
            time.sleep(0.5)
            self.assertTrue(meta_alive(), "meta stopped answering after hostile packet")
            self.assertIsNotNone(keeper.record(), "keeper lost after hostile packet")
            i = Interactive()
            self.assertIn("Welcome", i.banner)
            i.close()
        finally:
            try:
                keeper.remove()
            except OSError:
                pass
            keeper.close()


def _make(name, payload):
    @classic_xfail
    def test(self):
        self._hostile(payload)
    test.__name__ = "test_survives_" + name
    test.__doc__ = "meta survives a %s packet" % name.replace("_", " ")
    return test


for _n, _p in HOSTILE.items():
    setattr(Robustness, "test_survives_" + _n, _make(_n, _p))


REPORT_HOSTILE = {
    "report_empty": b"",
    "report_nul": b"\0",
}


class ReportPortRobustness(unittest.TestCase):
    def _hostile(self, payload):
        keeper = FakeServer()
        keeper.register(map="Keeper")
        self.assertTrue(keeper.wait_listed(), "setup: keeper not listed")
        try:
            s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            s.sendto(payload, meta_addr(REPORT_PORT))
            s.close()
            time.sleep(0.5)
            self.assertTrue(meta_alive(), "meta stopped after hostile report packet")
            self.assertIsNotNone(report(b"report all"), "report port dead")
        finally:
            try:
                keeper.remove()
            except OSError:
                pass
            keeper.close()


def _make_report(name, payload):
    @classic_xfail
    def test(self):
        self._hostile(payload)
    test.__name__ = "test_survives_" + name
    test.__doc__ = "report port survives a %s packet" % name.replace("_", " ")
    return test


for _n, _p in REPORT_HOSTILE.items():
    setattr(ReportPortRobustness, "test_survives_" + _n, _make_report(_n, _p))


if __name__ == "__main__":
    unittest.main(verbosity=2)
