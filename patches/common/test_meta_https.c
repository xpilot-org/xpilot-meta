/*
 * test_meta_https.c -- unit + local-mock tests for meta_https.c.
 * Run through run-tests.sh (builds with -DMETA_HTTPS_TESTING so that plain
 * http://127.0.0.1:PORT hosts are accepted; production builds never do).
 *
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#include "meta_https.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failures;
#define CHECK(c) do { if (!(c)) { fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #c); failures++; } } while (0)

static char logbuf[8192];
static void capture(const char *line)
{
    strncat(logbuf, line, sizeof logbuf - strlen(logbuf) - 2);
    strcat(logbuf, "\n");
}
static void test_json(void)
{
    meta_https_heartbeat_t hb;
    char *j;

    memset(&hb, 0, sizeof hb);
    hb.host = "game1.xpilot.org"; hb.port = 15345; hb.version = "4.5.5";
    hb.users = 2; hb.map = "Tour\"nament\\"; hb.map_size = "170x170";
    hb.author = "Bj\xF8rn Stabell";               /* Latin-1 input */
    hb.mode = "ok"; hb.bases = 9; hb.fps = 50; hb.sound = "no";
    hb.stime = 123; hb.free_bases = "=7"; hb.players = "a=b@c\n{1},d=e@f";
    hb.websocket_url = "wss://game1.xpilot.org/xpilot";
    j = meta_https_build_json(&hb);
    CHECK(j != NULL);
    CHECK(strstr(j, "\"host\":\"game1.xpilot.org\""));
    CHECK(strstr(j, "\"port\":15345"));
    CHECK(strstr(j, "\"map\":\"Tour\\\"nament\\\\\""));
    CHECK(strstr(j, "\"author\":\"Bj\xC3\xB8rn Stabell\""));   /* -> UTF-8 */
    CHECK(strstr(j, "\"players\":\"a=b@c\\n{1},d=e@f\""));
    CHECK(strstr(j, "\"free\":\"=7\""));
    CHECK(strstr(j, "\"transports\":{\"websocket\":\"wss://game1.xpilot.org/xpilot\"}"));
    CHECK(!strstr(j, "\"ip\""));
    CHECK(!strstr(j, "remove"));
    free(j);

    /* NULL falls back to the environment, "" suppresses it */
    setenv("XPILOT_WEBSOCKET_URL", "wss://env.example/xpilot", 1);
    hb.websocket_url = NULL;
    j = meta_https_build_json(&hb);
    CHECK(strstr(j, "\"transports\":{\"websocket\":\"wss://env.example/xpilot\"}"));
    free(j);
    hb.websocket_url = "";
    j = meta_https_build_json(&hb);
    CHECK(!strstr(j, "transports"));
    free(j);
    unsetenv("XPILOT_WEBSOCKET_URL");
    hb.websocket_url = "wss://game1.xpilot.org/xpilot";

    hb.author = "Bj\xC3\xB8rn";                     /* already UTF-8 */
    j = meta_https_build_json(&hb);
    CHECK(strstr(j, "\"author\":\"Bj\xC3\xB8rn\""));
    free(j);

    memset(&hb, 0, sizeof hb);
    hb.host = "h"; hb.port = 1; hb.remove = 1;
    j = meta_https_build_json(&hb);
    CHECK(j && !strcmp(j, "{\"host\":\"h\",\"port\":1,\"remove\":true}"));
    free(j);

    hb.port = 0;
    CHECK(meta_https_build_json(&hb) == NULL);
    hb.port = 70000;
    CHECK(meta_https_build_json(&hb) == NULL);
}

static void test_notices(void)
{
    const char *body =
        "{\"meta\":\"x\",\"servers\":[{\"map\":\"has \\\"notices\\\": [ in it\"}],"
        "\"notices\":[{\"id\":\"udp-sunset-2027\",\"level\":\"info\","
        "\"audience\":[\"client\",\"server\"],\"text\":\"Raw UDP \\u00e4 sunsets\","
        "\"url\":\"https://www.xpilot.org/modern/#upgrade\"},"
        "{\"id\":\"second\",\"level\":\"warning\",\"text\":\"two\"}]}";

    logbuf[0] = 0;
    meta_https_set_log(capture);
    CHECK(meta_https_log_notices(body, strlen(body)) == 2);
    CHECK(strstr(logbuf, "[info] udp-sunset-2027: Raw UDP \xC3\xA4 sunsets https://www.xpilot.org/modern/#upgrade"));
    CHECK(strstr(logbuf, "[warning] second: two"));
    /* second call the same day: counted but not logged again */
    logbuf[0] = 0;
    CHECK(meta_https_log_notices(body, strlen(body)) == 2);
    CHECK(logbuf[0] == 0);
    CHECK(meta_https_log_notices("{\"notices\":[]}", 14) == 0);
    CHECK(meta_https_log_notices("garbage", 7) == 0);
    CHECK(meta_https_log_notices("{\"notices\":[{\"id\":\"x\"", 20) == 0);
}

/* Needs the mock server: argv[1] = good port, argv[2] = dead port,
 * argv[3] = bad-envelope port. */
static void test_network(const char *good, const char *dead, const char *bad)
{
    char hosts[300], *json = NULL;
    size_t len = 0;
    meta_https_heartbeat_t hb;

    snprintf(hosts, sizeof hosts, "http://127.0.0.1:%s,http://127.0.0.1:%s,http://127.0.0.1:%s",
             dead, bad, good);
    setenv("XPILOT_META_HTTPS_HOSTS", hosts, 1);

    memset(&hb, 0, sizeof hb);
    hb.host = "test.local"; hb.port = 15399; hb.version = "test"; hb.mode = "ok";

    logbuf[0] = 0;
    /* dead host fails, "bad" answers 404 for POST, good answers 200 */
    CHECK(meta_https_heartbeat_sync(&hb) == 1);
    CHECK(strstr(logbuf, "heartbeat failed"));
    CHECK(strstr(logbuf, "[critical] mock-server-notice"));

    /* directory: dead host -> connect error, bad -> not an envelope, good OK */
    CHECK(meta_https_fetch_servers(&json, &len) == 0);
    CHECK(json && len > 0 && strstr(json, "\"servers\""));
    CHECK(strstr(logbuf, "servers.json failed"));
    CHECK(strstr(logbuf, "not a directory envelope"));
    free(json);

    /* async path: 3 rapid updates (latest wins) then remove, flushed by shutdown */
    hb.users = 1; CHECK(meta_https_heartbeat(&hb) == 0);
    hb.users = 2; CHECK(meta_https_heartbeat(&hb) == 0);
    hb.users = 3; CHECK(meta_https_heartbeat(&hb) == 0);
    /* a second listener (port) is queued independently of the first */
    hb.port = 15398; hb.users = 7; CHECK(meta_https_heartbeat(&hb) == 0);
    hb.port = 15399;
    hb.remove = 1; CHECK(meta_https_heartbeat(&hb) == 0);
    hb.remove = 0; hb.users = 9;                 /* ignored: remove pending */
    CHECK(meta_https_heartbeat(&hb) == 0);
    meta_https_shutdown();
    CHECK(meta_https_heartbeat(&hb) == -1);   /* after shutdown: refused */
}

int main(int argc, char **argv)
{
    test_json();
    test_notices();
    if (argc == 4) test_network(argv[1], argv[2], argv[3]);
    if (failures) { fprintf(stderr, "%d failure(s)\n", failures); return 1; }
    printf("test_meta_https: all checks passed%s\n", argc == 4 ? " (incl. network)" : "");
    return 0;
}
