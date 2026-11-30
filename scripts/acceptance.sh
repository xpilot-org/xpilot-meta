#!/bin/sh
# Run the black-box acceptance suite against a meta server image.
#
#   scripts/acceptance.sh <meta-image> [impl] [expire-seconds] [-- meta args]
#
#   impl     "new" or "classic" (enables implementation-specific tests)
#   expire   expiry the suite meta is started with (default 20); the expiry
#            tests need a short value, so keep it small
#   meta args  passed to the suite meta container (e.g. "--expire 20" for the
#              new impl; the classic oracle takes none)
#
# Environment:
#   GAMESERVER_IMAGE       also run a real classic game server
#                          (xpilot-classic-server:4.5.5) and check that it
#                          registers. This uses a SECOND meta with a normal
#                          370 s expiry, because a real game server only
#                          re-reports every ~180 s.
#   GAMESERVER_META_IMAGE  meta image for the game-server phase
#                          (default: <meta-image>)
#   GAMESERVER_META_ARGS   meta args for that phase (e.g. "--expire 370")
#   DOCKER                 docker command (default "docker")
#
# Everything runs on a private docker network; nothing is published.
set -eu
IMAGE=$1; shift
IMPL=${1:-}; [ $# -gt 0 ] && shift
EXPIRE=${1:-20}; [ $# -gt 0 ] && shift
[ "${1:-}" = "--" ] && shift
DOCKER=${DOCKER:-docker}
HERE=$(cd "$(dirname "$0")/.." && pwd)
RUN=xpmeta-acc-$$
TORN=""

cleanup() { eval "$TORN" >/dev/null 2>&1 || true; }
trap cleanup EXIT INT TERM

py() { echo python:3.13-slim; }

run_suite() {   # <net> <meta-ip> <modules> <extra env...>
    net=$1; mip=$2; mods=$3; shift 3
    # shellcheck disable=SC2086
    $DOCKER run --rm --network "$net" -v "$HERE/acceptance:/acceptance:ro" -w /acceptance \
        -e META_HOST="$mip" -e META_IMPL="$IMPL" -e META_EXPIRE="$EXPIRE" "$@" \
        "$(py)" python3 -m unittest -v $mods
}

# ---- phase 1: conformance + robustness, short-expiry meta -----------------
NET1="$RUN-1"
$DOCKER network create "$NET1" >/dev/null
# The conformance/robustness suite uses fake servers that cannot answer a
# reachability probe, so run the new meta with probing off (classic never
# probes). Probing is covered on its own in phase 3.
if [ "$IMPL" = "new" ]; then P1EXTRA="--no-probe"; else P1EXTRA=""; fi
# shellcheck disable=SC2086
$DOCKER run -d --name "$NET1-meta" --network "$NET1" "$IMAGE" "$@" $P1EXTRA >/dev/null
TORN="$DOCKER rm -f $NET1-meta; $DOCKER network rm $NET1"
sleep 1
MIP1=$($DOCKER inspect -f "{{(index .NetworkSettings.Networks \"$NET1\").IPAddress}}" "$NET1-meta")

status=0
run_suite "$NET1" "$MIP1" "test_meta test_robustness" || status=$?
[ "$status" -ne 0 ] && { echo "---- phase 1 meta logs ----"; $DOCKER logs "$NET1-meta" 2>&1 | tail -40; }

# ---- phase 2: real classic game server against a normal-expiry meta --------
if [ -n "${GAMESERVER_IMAGE:-}" ]; then
    GMETA=${GAMESERVER_META_IMAGE:-$IMAGE}
    NET2="$RUN-2"
    $DOCKER network create "$NET2" >/dev/null
    # shellcheck disable=SC2086
    $DOCKER run -d --name "$NET2-meta" --network "$NET2" "$GMETA" ${GAMESERVER_META_ARGS:-} >/dev/null
    TORN="$TORN; $DOCKER rm -f $NET2-meta $NET2-gs; $DOCKER network rm $NET2"
    sleep 1
    MIP2=$($DOCKER inspect -f "{{(index .NetworkSettings.Networks \"$NET2\").IPAddress}}" "$NET2-meta")
    $DOCKER run -d --name "$NET2-gs" --network "$NET2" --hostname gs.xpmeta.test \
        --add-host meta.xpilot.org:"$MIP2" --add-host meta2.xpilot.org:"$MIP2" \
        -e REPORT_META=1 -e SERVER_HOST=gs.xpmeta.test "$GAMESERVER_IMAGE" >/dev/null
    gstatus=0
    run_suite "$NET2" "$MIP2" "test_meta.T11GameServer" \
        -e GAMESERVER_HOST=gs.xpmeta.test -e GAMESERVER_PORT=15345 || gstatus=$?
    if [ "$gstatus" -ne 0 ]; then
        echo "---- phase 2 meta logs ----"; $DOCKER logs "$NET2-meta" 2>&1 | tail -20
        echo "---- game server logs ----"; $DOCKER logs "$NET2-gs" 2>&1 | tail -20
        status=$gstatus
    fi
fi

# ---- phase 3: reachability probing, new implementation only ----------------
# Start the new meta with probing enabled and a short interval, and check that a
# server that answers a contact probe is listed while one that does not is not.
if [ "$IMPL" = "new" ]; then
    NET3="$RUN-3"
    $DOCKER network create "$NET3" >/dev/null
    $DOCKER run -d --name "$NET3-meta" --network "$NET3" "$IMAGE" \
        --probe --probe-interval 2 --probe-timeout 1 --expire 60 >/dev/null
    TORN="$TORN; $DOCKER rm -f $NET3-meta; $DOCKER network rm $NET3"
    sleep 1
    MIP3=$($DOCKER inspect -f "{{(index .NetworkSettings.Networks \"$NET3\").IPAddress}}" "$NET3-meta")
    rstatus=0
    run_suite "$NET3" "$MIP3" "test_reachability" \
        -e META_PROBE=1 -e META_PROBE_INTERVAL=2 || rstatus=$?
    if [ "$rstatus" -ne 0 ]; then
        echo "---- phase 3 meta logs ----"; $DOCKER logs "$NET3-meta" 2>&1 | tail -30
        status=$rstatus
    fi
fi

exit $status
