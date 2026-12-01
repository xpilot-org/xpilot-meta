# XPilot HTTPS meta API v1 (moved)

The HTTPS meta API spec now lives in the
[`xpilot-web`](https://github.com/xpilot-org/xpilot-web) umbrella repo, next to the WebTransport / WebSocket
transport spec, the `xpilot-edge` sidecar, and the reference server patches:

**[xpilot-web/protocols/HTTPS-API.md](https://github.com/xpilot-org/xpilot-web/blob/main/protocols/HTTPS-API.md)**

This repo implements it: the Cloudflare Worker + Durable Object in
[`worker/`](../worker), shared types in [`crates/api`](../crates/api), and
the compat bridge in [`bridge/`](../bridge). The classic UDP/TCP meta
protocol stays here in [`PROTOCOL.md`](PROTOCOL.md).
