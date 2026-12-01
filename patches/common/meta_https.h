/*
 * meta_https.h -- minimal HTTPS meta client for XPilot servers and clients.
 *
 * Speaks the xpilot-meta HTTPS API v1:
 *   https://github.com/xpilot-org/xpilot-meta/blob/main/docs/HTTPS-API.md
 *
 *   POST /v1/heartbeat    (game servers: register / refresh / remove)
 *   GET  /v1/servers.json (clients: the live directory)
 *
 * Both https://meta.xpilot.org and https://meta2.xpilot.org are used by
 * default, exactly like classic XPilot always queried both names:
 *
 *   - servers POST every heartbeat to BOTH hosts (one may be down, or still
 *     UDP-only during the transition; success on either is success);
 *   - clients GET from the hosts IN ORDER and fail over to the next one on a
 *     connect/TLS error, a non-200 status, or a body that is not a directory.
 *
 * DNS is never cached: every request uses a fresh libcurl easy handle with
 * the DNS cache disabled, so the cutover of meta.xpilot.org onto the
 * Cloudflare Worker needs no restart of a long-running server.
 *
 * Heartbeats are sent from one background thread (POSIX threads) so a slow
 * or unreachable meta host can never stall the game loop. On platforms
 * without pthreads the heartbeat is sent synchronously with short timeouts.
 *
 * Copyright (C) 2026 XPilot contributors.
 * SPDX-License-Identifier: GPL-2.0-or-later
 *
 * Runtime configuration (all optional):
 *   XPILOT_META_HTTPS=0|off|no|false    disable HTTPS meta completely
 *   XPILOT_META_HTTPS_HOSTS=a,b,...     override the host list
 *                                       (default "meta.xpilot.org,meta2.xpilot.org")
 *   XPILOT_WEBTRANSPORT_URL             advertised transports.webtransport
 *   XPILOT_WEBTRANSPORT_CERT_HASH       advertised transports.certHashSha256
 *   XPILOT_WEBSOCKET_URL                advertised transports.websocket
 */
#ifndef META_HTTPS_H
#define META_HTTPS_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define META_HTTPS_DEFAULT_HOSTS "meta.xpilot.org,meta2.xpilot.org"
#define META_HTTPS_MAX_HOSTS 4

/*
 * One server record. Strings may be NULL or empty to omit them. Everything
 * is copied before meta_https_heartbeat() returns, so stack/static buffers
 * can be reused immediately. Text is clipped/escaped to valid UTF-8 JSON;
 * invalid UTF-8 (e.g. a Latin-1 map author) is converted from Latin-1.
 */
typedef struct meta_https_heartbeat {
    const char *host;        /* advertised DNS name (Server.host); required */
    int         port;        /* contact UDP port; required (1..65535)       */
    const char *ip;          /* dotted-quad IPv4, or NULL = connecting addr */
    const char *version;     /* e.g. "4.5.5", "4.7.3ng", "5.1.0tng"         */
    int         users;       /* active human players                        */
    const char *map;
    const char *map_size;    /* "170x170"                                   */
    const char *author;
    const char *mode;        /* "ok", "locked", "shutting down", ...        */
    int         bases;
    int         fps;
    const char *players;     /* "nick=user@host{team},..." or NULL          */
    const char *sound;       /* "yes" / "no"                                */
    long        stime;       /* seconds since server start                  */
    int         teams;       /* number of team bases                        */
    int         timing;      /* 1 on a race map                             */
    const char *free_bases;  /* "=8" or "0=3,1=2"                           */
    int         queue;       /* queued players                              */
    const char *status;      /* free text, optional                         */
    /* Optional xpilot-edge / WebSocket advertisement. NULL falls back to the
     * XPILOT_WEBTRANSPORT_URL / _CERT_HASH / XPILOT_WEBSOCKET_URL variables;
     * "" means "advertise nothing" even if the variable is set. */
    const char *webtransport_url;
    const char *cert_hash_sha256;
    const char *websocket_url;
    int         remove;      /* 1 = delete (ip,port) instead of upsert      */
} meta_https_heartbeat_t;

/* Receives one line of log text (no trailing newline). Default: stderr. */
typedef void (*meta_https_log_fn)(const char *line);
void meta_https_set_log(meta_https_log_fn fn);

/* 1 if HTTPS meta is enabled (XPILOT_META_HTTPS not set to a false value). */
int meta_https_enabled(void);

/*
 * Queue a heartbeat for the background thread (latest-wins per contact port:
 * an update that has not been sent yet is replaced by a newer one for the same
 * port, and a `remove` is never replaced by an update). Never blocks on the
 * network. Returns 0 if queued/sent, -1 if
 * disabled or on a bad argument / out of memory.
 */
int meta_https_heartbeat(const meta_https_heartbeat_t *hb);

/*
 * Send a heartbeat now, on the calling thread, to every configured host.
 * Returns the number of hosts that answered HTTP 200 (0 = none reachable).
 */
int meta_https_heartbeat_sync(const meta_https_heartbeat_t *hb);

/* Flush the queue, stop the thread. Call after the final `remove`. */
void meta_https_shutdown(void);

/*
 * GET /v1/servers.json with ordered failover. On success returns 0 and a
 * malloc()ed, NUL-terminated body in *json (caller free()s it); `client`
 * notices in it are logged once per day per id. Returns -1 if no host
 * produced a valid directory envelope.
 */
int meta_https_fetch_servers(char **json, size_t *len);

/*
 * Log the active `notices` of a response body (heartbeat response or
 * servers.json) at most once per calendar day per notice id. Exposed so
 * clients that fetch the directory by other means can reuse it.
 * Returns the number of notices seen.
 */
int meta_https_log_notices(const char *json, size_t len);

/* ---- internals exposed for the unit test (see test_meta_https.c) ------ */
/* Build the heartbeat JSON; returns malloc()ed string or NULL. */
char *meta_https_build_json(const meta_https_heartbeat_t *hb);

#ifdef __cplusplus
}
#endif

#endif /* META_HTTPS_H */
