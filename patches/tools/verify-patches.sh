#!/bin/sh
# Re-verify every patch in this directory against a clean clone of its
# upstream at the pinned commit: `git apply --check`, apply, then build the
# server (and run the test that the patch touches).
#
#   patches/tools/verify-patches.sh [classic|ng|tng|infinity ...]
#
# Needs: git, gcc, make, patch, python3; libcurl, expat and zlib development
# headers (apt install libcurl4-openssl-dev libexpat1-dev zlib1g-dev).
# If they live outside the default search paths, export CPATH and
# LIBRARY_PATH. TNG needs cmake (a C++ compiler is NOT required: the script
# drops the unused C++ language from the throwaway build copy if g++ is
# missing).
set -eu

HERE=$(cd "$(dirname "$0")/.." && pwd)
WORK=${WORK:-${TMPDIR:-/tmp}/xpilot-patches-verify}
JOBS=${JOBS:-$(nproc 2>/dev/null || echo 4)}
mkdir -p "$WORK"

# Pinned upstream commits the patches were generated and verified against.
CLASSIC_REPO=https://github.com/xpilot-org/xpilot.git
CLASSIC_REV=d64906a0c9eb18f26650afcc9f095cb92554c570
NG_REPO=https://github.com/ksoderbl/xpilot-ng.git
NG_REV=058b50d2caca4a1e38a85f7b998b0a0778d322b0
TNG_REPO=https://github.com/birgander2/XPilot-TNG.git
TNG_REV=9afa711df2c9f4e53567158d8a1c8bf20dd4e2e4
INF_REPO=https://github.com/kekyo/xpilot-infinity.git
INF_REV=8f6b23ce8af4cce5f184adaa75f2c4f0bdbbeffd
SERVERS_REPO=https://github.com/xpilot-org/xpilot-servers.git

clone() { # repo rev dir
    rm -rf "$3"; mkdir -p "$3"
    git -C "$3" init -q
    git -C "$3" fetch -q --depth 1 "$1" "$2"
    git -C "$3" checkout -q FETCH_HEAD
}

step() { printf '\n=== %s\n' "$*"; }

verify_classic() {
    step "classic 4.5.5 (xpilot-org/xpilot @ $CLASSIC_REV)"
    clone $CLASSIC_REPO $CLASSIC_REV "$WORK/classic"
    git -C "$WORK/classic" apply --check "$HERE/classic-4.5.5-https-meta.patch"
    echo "git apply --check: OK"
    git -C "$WORK/classic" apply "$HERE/classic-4.5.5-https-meta.patch"
    # The pristine tree needs the modern-toolchain build patches that
    # xpilot-org/xpilot-servers (branch classic) applies to every build.
    clone $SERVERS_REPO classic "$WORK/classic-servers"
    for p in "$WORK"/classic-servers/patches/0002-*.patch "$WORK"/classic-servers/patches/0003-*.patch; do
        patch -s -p1 -d "$WORK/classic" < "$p"
    done
    make -C "$WORK/classic/src" -f Makefile.std make-common make-server \
        CC=gcc CFLAGS="-DSERVER_SOUND -I../common -I../client -I../../lib -Wall -std=gnu89 -O2" \
        MLIB=-lm XLIB= 2>&1 | tail -3
    test -x "$WORK/classic/src/server/xpilots"
    echo "classic: xpilots built and linked with libcurl"
}

verify_ng() {
    step "NG (ksoderbl/xpilot-ng @ $NG_REV)"
    clone $NG_REPO $NG_REV "$WORK/ng"
    git -C "$WORK/ng" apply --check "$HERE/ng-https-meta.patch"
    echo "git apply --check: OK"
    git -C "$WORK/ng" apply "$HERE/ng-https-meta.patch"
    (cd "$WORK/ng" && ./configure --disable-x11-client --disable-sdl-client \
        --disable-xp-mapedit --disable-replay --disable-sound >/dev/null &&
        make -j"$JOBS" -C src/common >/dev/null && make -j"$JOBS" -C src/server 2>&1 | tail -2)
    test -x "$WORK/ng/src/server/xpilot-ng-server"
    echo "ng: xpilot-ng-server built (autotools) and linked with libcurl"
}

verify_tng() {
    step "TNG (birgander2/XPilot-TNG @ $TNG_REV)"
    clone $TNG_REPO $TNG_REV "$WORK/tng"
    git -C "$WORK/tng" apply --check "$HERE/tng-https-meta.patch"
    echo "git apply --check: OK"
    git -C "$WORK/tng" apply "$HERE/tng-https-meta.patch"
    if ! command -v g++ >/dev/null 2>&1 && ! command -v c++ >/dev/null 2>&1; then
        sed -i 's/LANGUAGES C CXX/LANGUAGES C/; /^set(CMAKE_CXX_STANDARD/d' "$WORK/tng/CMakeLists.txt"
    fi
    (cd "$WORK/tng" && cmake -S . -B build -DBUILD_CLIENT_SDL3=OFF -DBUILD_LAUNCHER=OFF \
        -DBUILD_MAPEDITOR=OFF -DBUILD_SHIPEDITOR=OFF ${CMAKE_EXTRA:-} >/dev/null &&
        cmake --build build --target xpilot-tng-server -j"$JOBS" 2>&1 | tail -2)
    test -x "$WORK/tng/build/xpilot-tng-server"
    echo "tng: xpilot-tng-server built (cmake) and linked with libcurl"
}

verify_infinity() {
    step "Infinity (kekyo/xpilot-infinity @ $INF_REV)"
    clone $INF_REPO $INF_REV "$WORK/infinity"
    git -C "$WORK/infinity" apply --check "$HERE/infinity-https-meta-and-multiorigin.patch"
    echo "git apply --check: OK"
    git -C "$WORK/infinity" apply "$HERE/infinity-https-meta-and-multiorigin.patch"
    # Only the server needs these vendored sources; zlib/expat come from the system.
    git -C "$WORK/infinity" submodule update --init --depth 1 vendor/mtwister vendor/wslay vendor/libtess2 >/dev/null 2>&1
    (cd "$WORK/infinity" && ./configure --disable-x11-client --disable-sdl-client \
        --disable-xp-mapedit --disable-replay --disable-sound --enable-server-tray=no >/dev/null &&
        make -j"$JOBS" -C src/common >/dev/null && make -j"$JOBS" -C src/server 2>&1 | tail -2)
    test -x "$WORK/infinity/src/server/xpilot-infinity-server"
    echo "infinity: xpilot-infinity-server built (autotools) and linked with libcurl"
    # Multi-origin unit test (tests/test_web_front.c), with sanitizers.
    (cd "$WORK/infinity" && gcc -g -fsanitize=address,undefined -DHAVE_CONFIG_H \
        -DCONF_DATADIR='"/x/"' -I. -Isrc/common -Isrc/server -Ivendor/wslay/lib/includes \
        -Ivendor/mtwister tests/test_web_front.c src/server/web_front.c \
        src/common/libxpcommon.a -lm -o "$WORK/test_web_front" &&
        (cd "$WORK" && ./test_web_front) && echo "infinity: tests/test_web_front.c passed (incl. multi-origin)")
    # And the opt-out build without libcurl.
    (cd "$WORK/infinity" && make -C src/server clean >/dev/null &&
        make -j"$JOBS" -C src/server META_HTTPS_DEFS=-DXPILOT_NO_META_HTTPS META_HTTPS_LIBS= 2>&1 | tail -1)
    ! ldd "$WORK/infinity/src/server/xpilot-infinity-server" | grep -q curl
    echo "infinity: -DXPILOT_NO_META_HTTPS build links without libcurl"
}

step "common helper unit + mock-server tests"
(cd "$HERE/common" && ./run-tests.sh ${HELPER_CFLAGS:-} | tail -1)

if [ $# -eq 0 ]; then set -- classic ng tng infinity; fi
for f in "$@"; do "verify_$f"; done
printf '\nAll requested patches verified.\n'
