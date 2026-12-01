/*
 * meta_https_fetch.c -- tiny demo/diagnostic: print the live server
 * directory using meta_https_fetch_servers() (meta.xpilot.org first, then
 * meta2.xpilot.org). Read-only; sends no heartbeat.
 *
 *   cc -std=c99 meta_https.c meta_https_fetch.c -lcurl -lpthread -o meta-https-fetch
 *   ./meta-https-fetch
 *
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#include "meta_https.h"

#include <stdio.h>
#include <stdlib.h>

int main(void)
{
    char *json = NULL;
    size_t len = 0;

    if (meta_https_fetch_servers(&json, &len) != 0) {
        fprintf(stderr, "no meta host produced a directory\n");
        return 1;
    }
    fwrite(json, 1, len, stdout);
    putchar('\n');
    free(json);
    return 0;
}
