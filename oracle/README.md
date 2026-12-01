# Classic meta reference oracle

`Dockerfile.classic` builds the classic XPilot meta server so the acceptance
suite can be checked against real classic behaviour as a compatibility
reference. No classic source lives in this repository; the build context must be
a checkout of the classic meta source (closed source, by Bert Gijsbers and Ken
Ronny Schouten; not public):

```sh
docker build -f oracle/Dockerfile.classic --build-arg MAX_SILENT=20 \
  -t xpilot-meta-classic-oracle:short /path/to/classic-meta-source
```

The only change from the stock classic build is an optional shorter
`MAX_SILENT` (server expiry) so the expiry tests finish in seconds. This image
is a test fixture only and must never be published.
