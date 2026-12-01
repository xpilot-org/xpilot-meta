/*
 * meta_https.c -- minimal HTTPS meta client for XPilot servers and clients.
 * See meta_https.h for the contract and the xpilot-meta HTTPS API v1 spec.
 *
 * Copyright (C) 2026 XPilot contributors.
 * SPDX-License-Identifier: GPL-2.0-or-later
 *
 * Needs libcurl (>= 7.34) and, for the non-blocking heartbeat thread,
 * POSIX threads (link with -lcurl -lpthread).
 */
/*
 * This file needs only POSIX.1-2008. Do not inherit -D_GNU_SOURCE from the
 * host project: several XPilot trees have their own sched.h in the server
 * directory that shadows <sched.h> when that directory is on the -I path,
 * and with _GNU_SOURCE <pthread.h> then fails on the missing cpu_set_t.
 */
#ifdef _GNU_SOURCE
# undef _GNU_SOURCE
#endif
#if !defined(_WIN32) && !defined(__APPLE__)
# undef _POSIX_C_SOURCE
# define _POSIX_C_SOURCE 200809L
#endif

/* Build without libcurl (e.g. Windows / WASM builds): -DXPILOT_NO_META_HTTPS
 * turns this file into an empty translation unit. */
#ifndef XPILOT_NO_META_HTTPS

#include "meta_https.h"

#include <ctype.h>
#include <curl/curl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <time.h>

#if defined(_WIN32)
# define META_HTTPS_NO_THREADS 1
#else
# include <pthread.h>
# include <signal.h>
#endif

#define HB_CONNECT_TIMEOUT_S   5L
#define HB_TOTAL_TIMEOUT_S     10L
#define FETCH_CONNECT_TIMEOUT_S 4L
#define FETCH_TOTAL_TIMEOUT_S   10L
#define MAX_RESPONSE_BYTES     (2 * 1024 * 1024)
#define MAX_BODY_BYTES         (60 * 1024)   /* API limit is 64 KiB */
#define FIELD_CLIP             2048
#define FAIL_LOG_INTERVAL_S    (6 * 60 * 60)
#define NOTICE_SEEN_MAX        32

/* ------------------------------------------------------------------ */
/* logging                                                            */
/* ------------------------------------------------------------------ */

static meta_https_log_fn log_fn;

void meta_https_set_log(meta_https_log_fn fn) { log_fn = fn; }

static void logf_(const char *fmt, ...)
{
    char line[1200];
    va_list ap;
    size_t i;

    va_start(ap, fmt);
    vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    for (i = 0; line[i]; i++) {
        if ((unsigned char)line[i] < 0x20) {
            line[i] = ' ';
        }
    }
    if (log_fn) {
        log_fn(line);
    } else {
        fprintf(stderr, "meta-https: %s\n", line);
    }
}

/* ------------------------------------------------------------------ */
/* configuration                                                      */
/* ------------------------------------------------------------------ */

struct meta_host {
    char   base[300];            /* "https://meta.xpilot.org" */
    char   name[256];
    time_t last_fail_log[2];     /* [0] heartbeat, [1] servers.json */
};

static struct meta_host hosts[META_HTTPS_MAX_HOSTS];
static int              num_hosts;
static int              enabled = -1;

#ifndef META_HTTPS_NO_THREADS
static pthread_once_t   init_once = PTHREAD_ONCE_INIT;
#endif
static int              init_done;

static int is_false(const char *v)
{
    return !strcasecmp(v, "0") || !strcasecmp(v, "off")
        || !strcasecmp(v, "no") || !strcasecmp(v, "false");
}

static void add_host(const char *spec, size_t n)
{
    struct meta_host *h;
    size_t i = 0;

    while (n > 0 && isspace((unsigned char)*spec)) { spec++; n--; }
    while (n > 0 && isspace((unsigned char)spec[n - 1])) { n--; }
    if (n == 0 || n >= sizeof hosts[0].name || num_hosts >= META_HTTPS_MAX_HOSTS) {
        return;
    }
    for (i = 0; i < n; i++) {
        unsigned char c = (unsigned char)spec[i];
        if (!isalnum(c) && !strchr(".-:[]", c)
#ifdef META_HTTPS_TESTING
            && !strchr("/", c)
#endif
            ) {
            return;                     /* reject anything odd */
        }
    }
    h = &hosts[num_hosts];
    memset(h, 0, sizeof *h);
    memcpy(h->name, spec, n);
    h->name[n] = '\0';
#ifdef META_HTTPS_TESTING
    if (!strncmp(h->name, "http://", 7)) {
        memcpy(h->base, h->name, strlen(h->name) + 1);
        num_hosts++;
        return;
    }
#endif
    snprintf(h->base, sizeof h->base, "https://%.*s", (int)n, spec);
    num_hosts++;
}

static void do_init(void)
{
    const char *v = getenv("XPILOT_META_HTTPS");
    const char *list = getenv("XPILOT_META_HTTPS_HOSTS");
    const char *p;

    enabled = !(v && *v && is_false(v));
    if (!list || !*list) {
        list = META_HTTPS_DEFAULT_HOSTS;
    }
    for (p = list; *p; ) {
        const char *comma = strchr(p, ',');
        size_t n = comma ? (size_t)(comma - p) : strlen(p);
        add_host(p, n);
        p += n + (comma ? 1 : 0);
    }
    if (num_hosts == 0) {
        add_host("meta.xpilot.org", strlen("meta.xpilot.org"));
        add_host("meta2.xpilot.org", strlen("meta2.xpilot.org"));
    }
    curl_global_init(CURL_GLOBAL_DEFAULT);
    init_done = 1;
}

static void ensure_init(void)
{
#ifndef META_HTTPS_NO_THREADS
    pthread_once(&init_once, do_init);
#else
    if (!init_done) do_init();
#endif
}

int meta_https_enabled(void)
{
    ensure_init();
    return enabled;
}

/* ------------------------------------------------------------------ */
/* growable string                                                    */
/* ------------------------------------------------------------------ */

struct sb {
    char  *p;
    size_t len, cap;
    int    oom;
};

static void sb_put(struct sb *b, const char *s, size_t n)
{
    if (b->oom) return;
    if (b->len + n + 1 > b->cap) {
        size_t cap = b->cap ? b->cap : 256;
        char *np;
        while (cap < b->len + n + 1) cap *= 2;
        np = realloc(b->p, cap);
        if (!np) { b->oom = 1; return; }
        b->p = np;
        b->cap = cap;
    }
    memcpy(b->p + b->len, s, n);
    b->len += n;
    b->p[b->len] = '\0';
}

static void sb_puts(struct sb *b, const char *s) { sb_put(b, s, strlen(s)); }

static void sb_printf(struct sb *b, const char *fmt, ...)
{
    char tmp[128];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(tmp, sizeof tmp, fmt, ap);
    va_end(ap);
    sb_puts(b, tmp);
}

static void sb_latin1(struct sb *b, unsigned c)
{
    char u[2];
    u[0] = (char)(0xC0 | (c >> 6));
    u[1] = (char)(0x80 | (c & 0x3F));
    sb_put(b, u, 2);
}

/*
 * Append `s` as a JSON string (with quotes). The API wants UTF-8: a byte
 * sequence that is not valid UTF-8 (classic XPilot is Latin-1, e.g. the
 * "Bj\xF8rn" in map files) is converted from Latin-1 instead of rejected.
 * At most `max` input bytes are used.
 */
static void sb_json_string(struct sb *b, const char *s, size_t max)
{
    const unsigned char *p = (const unsigned char *)s;
    const unsigned char *end = p;

    if (s) {
        const char *nul = memchr(s, '\0', max);
        end = p + (nul ? (size_t)(nul - s) : max);
    }

    sb_puts(b, "\"");
    while (p < end) {
        unsigned c = *p;
        size_t n = 0;                  /* length of a valid multibyte seq */

        if (c >= 0xC2 && c <= 0xDF) n = 2;
        else if (c >= 0xE0 && c <= 0xEF) n = 3;
        else if (c >= 0xF0 && c <= 0xF4) n = 4;

        if (c < 0x80) {
            switch (c) {
            case '"':  sb_puts(b, "\\\""); break;
            case '\\': sb_puts(b, "\\\\"); break;
            case '\n': sb_puts(b, "\\n"); break;
            case '\r': sb_puts(b, "\\r"); break;
            case '\t': sb_puts(b, "\\t"); break;
            default:
                if (c < 0x20 || c == 0x7F) sb_printf(b, "\\u%04x", c);
                else { char ch = (char)c; sb_put(b, &ch, 1); }
            }
            p++;
        } else if (n && (size_t)(end - p) >= n) {
            size_t k;
            int ok = 1;
            for (k = 1; k < n; k++) if ((p[k] & 0xC0) != 0x80) ok = 0;
            if (ok && c == 0xE0 && p[1] < 0xA0) ok = 0;   /* overlong  */
            if (ok && c == 0xED && p[1] > 0x9F) ok = 0;   /* surrogate */
            if (ok && c == 0xF0 && p[1] < 0x90) ok = 0;   /* overlong  */
            if (ok && c == 0xF4 && p[1] > 0x8F) ok = 0;   /* > U+10FFFF */
            if (ok) { sb_put(b, (const char *)p, n); p += n; continue; }
            sb_latin1(b, c);
            p++;
        } else {
            sb_latin1(b, c);
            p++;
        }
    }
    sb_puts(b, "\"");
}

static void sb_kv_str(struct sb *b, const char *key, const char *val)
{
    if (!val || !*val) return;
    sb_printf(b, ",\"%s\":", key);
    sb_json_string(b, val, FIELD_CLIP);
}

static void sb_kv_long(struct sb *b, const char *key, long val)
{
    sb_printf(b, ",\"%s\":%ld", key, val);
}

/* ------------------------------------------------------------------ */
/* heartbeat JSON                                                     */
/* ------------------------------------------------------------------ */

/* NULL = use the environment variable; "" = explicitly none. */
static const char *env_or(const char *v, const char *name)
{
    if (v) return *v ? v : NULL;
    v = getenv(name);
    return (v && *v) ? v : NULL;
}

char *meta_https_build_json(const meta_https_heartbeat_t *hb)
{
    struct sb b = { 0 };
    const char *wt, *hash, *ws;

    if (!hb || !hb->host || !*hb->host || hb->port < 1 || hb->port > 65535) {
        return NULL;
    }
    sb_puts(&b, "{\"host\":");
    sb_json_string(&b, hb->host, 255);
    sb_kv_long(&b, "port", hb->port);
    sb_kv_str(&b, "ip", hb->ip);
    if (hb->remove) {
        sb_puts(&b, ",\"remove\":true}");
        return b.oom ? (free(b.p), NULL) : b.p;
    }
    sb_kv_str(&b, "version", hb->version);
    sb_kv_long(&b, "users", hb->users);
    sb_kv_str(&b, "map", hb->map);
    sb_kv_str(&b, "mapSize", hb->map_size);
    sb_kv_str(&b, "author", hb->author);
    sb_kv_str(&b, "mode", hb->mode);
    sb_kv_long(&b, "bases", hb->bases);
    sb_kv_long(&b, "fps", hb->fps);
    sb_kv_str(&b, "players", hb->players);
    sb_kv_str(&b, "sound", hb->sound);
    sb_kv_long(&b, "stime", hb->stime);
    sb_kv_long(&b, "teams", hb->teams);
    sb_kv_long(&b, "timing", hb->timing);
    sb_kv_str(&b, "free", hb->free_bases);
    sb_kv_long(&b, "queue", hb->queue);
    sb_kv_str(&b, "status", hb->status);

    wt   = env_or(hb->webtransport_url, "XPILOT_WEBTRANSPORT_URL");
    hash = env_or(hb->cert_hash_sha256, "XPILOT_WEBTRANSPORT_CERT_HASH");
    ws   = env_or(hb->websocket_url,    "XPILOT_WEBSOCKET_URL");
    if (wt || hash || ws) {
        int first = 1;
        sb_puts(&b, ",\"transports\":{");
        if (wt)   { sb_puts(&b, "\"webtransport\":");   sb_json_string(&b, wt, 512);   first = 0; }
        if (hash) { sb_puts(&b, first ? "" : ","); sb_puts(&b, "\"certHashSha256\":"); sb_json_string(&b, hash, 64); first = 0; }
        if (ws)   { sb_puts(&b, first ? "" : ","); sb_puts(&b, "\"websocket\":");      sb_json_string(&b, ws, 512); }
        sb_puts(&b, "}");
    }
    sb_puts(&b, "}");
    if (b.oom || b.len > MAX_BODY_BYTES) {
        free(b.p);
        return NULL;
    }
    return b.p;
}

/* ------------------------------------------------------------------ */
/* tiny JSON reader (just enough for notices and the envelope check)  */
/* ------------------------------------------------------------------ */

static const char *j_ws(const char *p, const char *end)
{
    while (p < end && (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r')) p++;
    return p;
}

static const char *j_skip_string(const char *p, const char *end)
{
    if (p >= end || *p != '"') return NULL;
    for (p++; p < end; p++) {
        if (*p == '\\') { p++; continue; }
        if (*p == '"') return p + 1;
    }
    return NULL;
}

static const char *j_skip_value(const char *p, const char *end, int depth)
{
    p = j_ws(p, end);
    if (p >= end || depth > 32) return NULL;
    if (*p == '"') return j_skip_string(p, end);
    if (*p == '{' || *p == '[') {
        char close = (*p == '{') ? '}' : ']';
        p = j_ws(p + 1, end);
        if (p < end && *p == close) return p + 1;
        for (;;) {
            if (close == '}') {
                p = j_skip_string(j_ws(p, end), end);
                if (!p) return NULL;
                p = j_ws(p, end);
                if (p >= end || *p != ':') return NULL;
                p++;
            }
            p = j_skip_value(p, end, depth + 1);
            if (!p) return NULL;
            p = j_ws(p, end);
            if (p >= end) return NULL;
            if (*p == ',') { p = j_ws(p + 1, end); continue; }
            return (*p == close) ? p + 1 : NULL;
        }
    }
    while (p < end && *p != ',' && *p != '}' && *p != ']'
           && !isspace((unsigned char)*p)) p++;
    return p;
}

static int j_hex4(const char *p, unsigned *out)
{
    unsigned v = 0;
    int i;
    for (i = 0; i < 4; i++) {
        int c = (unsigned char)p[i];
        v <<= 4;
        if (c >= '0' && c <= '9') v |= (unsigned)(c - '0');
        else if (c >= 'a' && c <= 'f') v |= (unsigned)(c - 'a' + 10);
        else if (c >= 'A' && c <= 'F') v |= (unsigned)(c - 'A' + 10);
        else return 0;
    }
    *out = v;
    return 1;
}

static size_t put_utf8(char *o, unsigned cp)
{
    if (cp < 0x80) { o[0] = (char)cp; return 1; }
    if (cp < 0x800) { o[0] = (char)(0xC0 | (cp >> 6)); o[1] = (char)(0x80 | (cp & 0x3F)); return 2; }
    if (cp < 0x10000) { o[0] = (char)(0xE0 | (cp >> 12)); o[1] = (char)(0x80 | ((cp >> 6) & 0x3F)); o[2] = (char)(0x80 | (cp & 0x3F)); return 3; }
    o[0] = (char)(0xF0 | (cp >> 18)); o[1] = (char)(0x80 | ((cp >> 12) & 0x3F));
    o[2] = (char)(0x80 | ((cp >> 6) & 0x3F)); o[3] = (char)(0x80 | (cp & 0x3F));
    return 4;
}

/* Decode the JSON string at p into out (NUL-terminated, truncated to cap-1). */
static int j_read_string(const char *p, const char *end, char *out, size_t cap)
{
    size_t n = 0;
    out[0] = '\0';
    p = j_ws(p, end);
    if (p >= end || *p != '"') return 0;
    for (p++; p < end && *p != '"'; p++) {
        char tmp[4];
        size_t k = 1;
        tmp[0] = *p;
        if (*p == '\\') {
            if (++p >= end) return 0;
            switch (*p) {
            case 'n': tmp[0] = '\n'; break;
            case 't': tmp[0] = '\t'; break;
            case 'r': tmp[0] = '\r'; break;
            case 'b': tmp[0] = '\b'; break;
            case 'f': tmp[0] = '\f'; break;
            case 'u': {
                unsigned cp, lo;
                if (end - p < 5 || !j_hex4(p + 1, &cp)) return 0;
                p += 4;
                if (cp >= 0xD800 && cp < 0xDC00 && end - p >= 7
                    && p[1] == '\\' && p[2] == 'u' && j_hex4(p + 3, &lo)
                    && lo >= 0xDC00 && lo < 0xE000) {
                    cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                    p += 6;
                } else if (cp >= 0xD800 && cp < 0xE000) {
                    cp = 0xFFFD;
                }
                k = put_utf8(tmp, cp);
                break;
            }
            default: tmp[0] = *p;
            }
        }
        if (n + k + 1 > cap) break;
        memcpy(out + n, tmp, k);
        n += k;
    }
    out[n] = '\0';
    return 1;
}

/* obj points at '{'. Returns the start of the value for `key`, or NULL. */
static const char *j_find(const char *obj, const char *end, const char *key)
{
    const char *p = j_ws(obj, end);
    size_t klen = strlen(key);

    if (p >= end || *p != '{') return NULL;
    p = j_ws(p + 1, end);
    while (p < end && *p == '"') {
        const char *ks = p + 1;
        const char *ke = j_skip_string(p, end);
        int match;
        if (!ke) return NULL;
        match = ((size_t)(ke - 1 - ks) == klen && !memcmp(ks, key, klen));
        p = j_ws(ke, end);
        if (p >= end || *p != ':') return NULL;
        p = j_ws(p + 1, end);
        if (match) return p;
        p = j_skip_value(p, end, 0);
        if (!p) return NULL;
        p = j_ws(p, end);
        if (p < end && *p == ',') p = j_ws(p + 1, end); else break;
    }
    return NULL;
}

/* ------------------------------------------------------------------ */
/* notices: log each active id at most once per (UTC) day             */
/* ------------------------------------------------------------------ */

#ifndef META_HTTPS_NO_THREADS
static pthread_mutex_t notice_lock = PTHREAD_MUTEX_INITIALIZER;
# define NOTICE_LOCK()   pthread_mutex_lock(&notice_lock)
# define NOTICE_UNLOCK() pthread_mutex_unlock(&notice_lock)
#else
# define NOTICE_LOCK()
# define NOTICE_UNLOCK()
#endif

static struct { char id[130]; long day; } seen[NOTICE_SEEN_MAX];
static int seen_next;

static int notice_due(const char *id)
{
    long today = (long)(time(NULL) / 86400);
    int i, due = 1;

    NOTICE_LOCK();
    for (i = 0; i < NOTICE_SEEN_MAX; i++) {
        if (seen[i].id[0] && !strcmp(seen[i].id, id)) {
            due = (seen[i].day != today);
            seen[i].day = today;
            NOTICE_UNLOCK();
            return due;
        }
    }
    snprintf(seen[seen_next].id, sizeof seen[0].id, "%s", id);
    seen[seen_next].day = today;
    seen_next = (seen_next + 1) % NOTICE_SEEN_MAX;
    NOTICE_UNLOCK();
    return due;
}

int meta_https_log_notices(const char *json, size_t len)
{
    const char *end = json + len;
    const char *p = json ? j_find(json, end, "notices") : NULL;
    int count = 0;

    if (!p || *p != '[') return 0;
    p = j_ws(p + 1, end);
    while (p < end && *p == '{') {
        const char *next = j_skip_value(p, end, 0);
        const char *v;
        char id[130] = "", level[16] = "", text[1024] = "", url[256] = "";

        if (!next) break;
        if ((v = j_find(p, end, "id")))    j_read_string(v, end, id, sizeof id);
        if ((v = j_find(p, end, "level"))) j_read_string(v, end, level, sizeof level);
        if ((v = j_find(p, end, "text")))  j_read_string(v, end, text, sizeof text);
        if ((v = j_find(p, end, "url")))   j_read_string(v, end, url, sizeof url);
        if (id[0] && text[0]) {
            count++;
            if (notice_due(id)) {
                logf_("notice [%s] %s: %s%s%s", level[0] ? level : "info", id,
                      text, url[0] ? " " : "", url);
            }
        }
        p = j_ws(next, end);
        if (p < end && *p == ',') p = j_ws(p + 1, end); else break;
    }
    return count;
}

/* ------------------------------------------------------------------ */
/* HTTP                                                               */
/* ------------------------------------------------------------------ */

struct body {
    char  *p;
    size_t len;
    size_t cap;
};

static size_t on_body(char *data, size_t sz, size_t nm, void *user)
{
    struct body *b = user;
    size_t n = sz * nm;

    if (b->len + n > b->cap) {
        return 0;                       /* too large: abort the transfer */
    }
    memcpy(b->p + b->len, data, n);
    b->len += n;
    return n;
}

/*
 * One request to one host. Fresh easy handle + disabled DNS cache => the
 * name is re-resolved for every request (see "DNS re-resolution" in the
 * API spec). Returns the HTTP status (>0) or -1 on a transport error, and
 * a malloc()ed NUL-terminated body in *out (may be NULL).
 */
static long http_request(const struct meta_host *h, const char *path,
                         const char *post_json, long connect_to, long total_to,
                         char **out, size_t *out_len, char *err, size_t errsz)
{
    CURL *c = curl_easy_init();
    struct curl_slist *hdrs = NULL;
    struct body body = { 0 };
    char url[400], errbuf[CURL_ERROR_SIZE] = "";
    long status = -1;
    CURLcode rc;

    if (!c) { snprintf(err, errsz, "curl_easy_init failed"); return -1; }
    body.cap = MAX_RESPONSE_BYTES;
    body.p = malloc(body.cap + 1);
    if (!body.p) { curl_easy_cleanup(c); snprintf(err, errsz, "out of memory"); return -1; }

    snprintf(url, sizeof url, "%s%s", h->base, path);
    curl_easy_setopt(c, CURLOPT_URL, url);
    curl_easy_setopt(c, CURLOPT_NOSIGNAL, 1L);          /* thread safe */
    curl_easy_setopt(c, CURLOPT_USERAGENT, "xpilot-meta-https/1");
    curl_easy_setopt(c, CURLOPT_CONNECTTIMEOUT, connect_to);
    curl_easy_setopt(c, CURLOPT_TIMEOUT, total_to);
    curl_easy_setopt(c, CURLOPT_DNS_CACHE_TIMEOUT, 0L);  /* never cache DNS */
    curl_easy_setopt(c, CURLOPT_FORBID_REUSE, 1L);
    curl_easy_setopt(c, CURLOPT_FRESH_CONNECT, 1L);
    curl_easy_setopt(c, CURLOPT_FOLLOWLOCATION, 0L);
    curl_easy_setopt(c, CURLOPT_IPRESOLVE, (long)CURL_IPRESOLVE_V4); /* API is IPv4 only */
    curl_easy_setopt(c, CURLOPT_ERRORBUFFER, errbuf);
    curl_easy_setopt(c, CURLOPT_WRITEFUNCTION, on_body);
    curl_easy_setopt(c, CURLOPT_WRITEDATA, &body);
#ifndef META_HTTPS_TESTING
# if LIBCURL_VERSION_NUM >= 0x075500
    curl_easy_setopt(c, CURLOPT_PROTOCOLS_STR, "https");
    curl_easy_setopt(c, CURLOPT_REDIR_PROTOCOLS_STR, "https");
# else
    curl_easy_setopt(c, CURLOPT_PROTOCOLS, (long)CURLPROTO_HTTPS);
    curl_easy_setopt(c, CURLOPT_REDIR_PROTOCOLS, (long)CURLPROTO_HTTPS);
# endif
#endif
    hdrs = curl_slist_append(hdrs, "Accept: application/json");
    if (post_json) {
        hdrs = curl_slist_append(hdrs, "Content-Type: application/json");
        curl_easy_setopt(c, CURLOPT_POST, 1L);
        curl_easy_setopt(c, CURLOPT_POSTFIELDS, post_json);
        curl_easy_setopt(c, CURLOPT_POSTFIELDSIZE, (long)strlen(post_json));
    }
    curl_easy_setopt(c, CURLOPT_HTTPHEADER, hdrs);

    rc = curl_easy_perform(c);
    if (rc == CURLE_OK) {
        curl_easy_getinfo(c, CURLINFO_RESPONSE_CODE, &status);
        snprintf(err, errsz, "HTTP %ld", status);
    } else {
        snprintf(err, errsz, "%s", errbuf[0] ? errbuf : curl_easy_strerror(rc));
    }
    curl_slist_free_all(hdrs);
    curl_easy_cleanup(c);
    body.p[body.len] = '\0';
    if (out) { *out = body.p; if (out_len) *out_len = body.len; }
    else free(body.p);
    return status;
}

static void note_failure(struct meta_host *h, int kind, const char *what, const char *err)
{
    time_t now = time(NULL);
    if (h->last_fail_log[kind] == 0
        || now - h->last_fail_log[kind] >= FAIL_LOG_INTERVAL_S) {
        h->last_fail_log[kind] = now;
        logf_("%s: %s failed (%s)%s", h->name, what, err,
              num_hosts > 1 ? "; other meta hosts are still tried" : "");
    }
}

/* ------------------------------------------------------------------ */
/* heartbeat (POST to every host)                                     */
/* ------------------------------------------------------------------ */

static int post_all(const char *json)
{
    int i, ok = 0;

    for (i = 0; i < num_hosts; i++) {
        char *resp = NULL, err[CURL_ERROR_SIZE + 64];
        size_t rlen = 0;
        long st = http_request(&hosts[i], "/v1/heartbeat", json,
                               HB_CONNECT_TIMEOUT_S, HB_TOTAL_TIMEOUT_S,
                               &resp, &rlen, err, sizeof err);
        if (st == 200) {
            ok++;
            hosts[i].last_fail_log[0] = 0;
            if (resp) meta_https_log_notices(resp, rlen);   /* "server" notices */
        } else {
            note_failure(&hosts[i], 0, "heartbeat", err);
        }
        free(resp);
    }
    return ok;
}

int meta_https_heartbeat_sync(const meta_https_heartbeat_t *hb)
{
    char *json;
    int ok;

    if (!meta_https_enabled()) return 0;
    json = meta_https_build_json(hb);
    if (!json) return 0;
    ok = post_all(json);
    free(json);
    return ok;
}

#ifndef META_HTTPS_NO_THREADS

/*
 * Pending heartbeats, oldest first. At most one entry per contact port
 * (a server with several listeners, like Infinity, sends one record per
 * port): a newer update replaces an unsent older one, and a `remove` is never
 * replaced by an update.
 */
#define Q_MAX 16

struct job {
    int   port;
    int   remove;
    char *json;
};

static pthread_mutex_t q_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t  q_cond = PTHREAD_COND_INITIALIZER;
static struct job      q[Q_MAX];
static int             q_len;
static int             q_stop;
static int             q_started;
static pthread_t       q_thread;

static void *worker(void *arg)
{
    (void)arg;
    for (;;) {
        char *json;

        pthread_mutex_lock(&q_lock);
        while (q_len == 0 && !q_stop) {
            pthread_cond_wait(&q_cond, &q_lock);
        }
        if (q_len == 0) {
            pthread_mutex_unlock(&q_lock);
            return NULL;
        }
        json = q[0].json;
        memmove(&q[0], &q[1], (size_t)(q_len - 1) * sizeof q[0]);
        q_len--;
        pthread_mutex_unlock(&q_lock);

        post_all(json);
        free(json);
    }
}

static int start_thread(void)
{
    sigset_t all, old;
    int rc;

    if (q_started) return 0;
    /* The game server uses SIGALRM & friends; keep them off this thread. */
    sigfillset(&all);
    pthread_sigmask(SIG_BLOCK, &all, &old);
    rc = pthread_create(&q_thread, NULL, worker, NULL);
    pthread_sigmask(SIG_SETMASK, &old, NULL);
    if (rc != 0) return -1;
    q_started = 1;
    return 0;
}

int meta_https_heartbeat(const meta_https_heartbeat_t *hb)
{
    char *json;
    int i;

    if (!meta_https_enabled()) return -1;
    json = meta_https_build_json(hb);
    if (!json) return -1;

    pthread_mutex_lock(&q_lock);
    if (q_stop) {                       /* shutting down: drop everything */
        pthread_mutex_unlock(&q_lock);
        free(json);
        return -1;
    }
    if (start_thread() != 0) {
        pthread_mutex_unlock(&q_lock);
        post_all(json);                 /* no thread: degrade to blocking */
        free(json);
        return 0;
    }
    for (i = 0; i < q_len; i++) {
        if (q[i].port == hb->port) break;
    }
    if (i < q_len) {
        if (q[i].remove && !hb->remove) {
            free(json);                 /* remove pending: ignore updates */
            pthread_mutex_unlock(&q_lock);
            return 0;
        }
        free(q[i].json);                /* replace in place (keeps order) */
    } else if (q_len == Q_MAX) {
        pthread_mutex_unlock(&q_lock);
        free(json);
        return -1;
    } else {
        i = q_len++;
    }
    q[i].port = hb->port;
    q[i].remove = hb->remove ? 1 : 0;
    q[i].json = json;
    pthread_cond_signal(&q_cond);
    pthread_mutex_unlock(&q_lock);
    return 0;
}

void meta_https_shutdown(void)
{
    if (!q_started) return;
    pthread_mutex_lock(&q_lock);
    q_stop = 1;
    pthread_cond_signal(&q_cond);
    pthread_mutex_unlock(&q_lock);
    pthread_join(q_thread, NULL);       /* worst case ~ hosts * 10 s per job */
    q_started = 0;
}

#else /* META_HTTPS_NO_THREADS */

int meta_https_heartbeat(const meta_https_heartbeat_t *hb)
{
    return meta_https_heartbeat_sync(hb) > 0 ? 0 : -1;
}

void meta_https_shutdown(void) { }

#endif

/* ------------------------------------------------------------------ */
/* directory fetch with ordered failover                              */
/* ------------------------------------------------------------------ */

int meta_https_fetch_servers(char **json, size_t *len)
{
    int i;

    if (json) *json = NULL;
    if (!meta_https_enabled() || !json) return -1;

    for (i = 0; i < num_hosts; i++) {
        char *resp = NULL, err[CURL_ERROR_SIZE + 64];
        size_t rlen = 0;
        long st = http_request(&hosts[i], "/v1/servers.json", NULL,
                               FETCH_CONNECT_TIMEOUT_S, FETCH_TOTAL_TIMEOUT_S,
                               &resp, &rlen, err, sizeof err);
        if (st == 200 && resp) {
            /* Must be a directory envelope, not e.g. a captive portal. */
            const char *v = j_find(resp, resp + rlen, "servers");
            if (v && *v == '[') {
                hosts[i].last_fail_log[1] = 0;
                meta_https_log_notices(resp, rlen);   /* "client" notices */
                *json = resp;
                if (len) *len = rlen;
                return 0;
            }
            snprintf(err, sizeof err, "not a directory envelope");
        }
        note_failure(&hosts[i], 1, "servers.json", err);
        free(resp);
    }
    return -1;
}

#else
typedef int meta_https_disabled_translation_unit;
#endif /* XPILOT_NO_META_HTTPS */
