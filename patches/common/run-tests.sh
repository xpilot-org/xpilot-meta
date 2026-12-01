#!/bin/sh
# Builds and runs test_meta_https against a local mock meta server.
# usage: run-tests.sh [extra cc flags, e.g. -I/path/to/curl/include]
set -eu
cd "$(dirname "$0")"
CC=${CC:-cc}
T=$(mktemp -d); trap 'kill $MOCK 2>/dev/null || true; rm -rf "$T"' EXIT
LIBS=${META_HTTPS_LIBS:-"-lcurl -lpthread"}
$CC -std=c99 -D_POSIX_C_SOURCE=200809L -DMETA_HTTPS_TESTING -Wall -Wextra -O1 -g \
    -fsanitize=address,undefined "$@" meta_https.c test_meta_https.c $LIBS -o "$T/t"
python3 mock_meta.py "$T/mock.log" > "$T/ports" &
MOCK=$!
while [ ! -s "$T/ports" ]; do sleep 0.1; done
read GOOD BAD < "$T/ports"
# a port with nothing listening
DEAD=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
"$T/t"
"$T/t" "$GOOD" "$DEAD" "$BAD"
echo "--- mock server saw:"; cat "$T/mock.log"
grep -q 'POST /v1/heartbeat {"host": "test.local", "port": 15399' "$T/mock.log"
grep -q '"port": 15399, "remove": true' "$T/mock.log"
grep -q '"port": 15398, "version": "test"' "$T/mock.log"
# nothing for 15399 may follow its remove
! sed -n '/"port": 15399, "remove": true/,$p' "$T/mock.log" | tail -n +2 | grep -q '"port": 15399' 
echo "run-tests: OK"
