# Reference patches (moved)

The HTTPS meta patches for Classic 4.5.5, NG, TNG, and Infinity, the shared
C helper (`common/meta_https.{h,c}`), `classic-4.5.5-modern-toolchain.patch`,
and `tools/verify-patches.sh` now live in the
[`xpilot-web`](https://github.com/xpilot-org/xpilot-web) umbrella repo:

**[xpilot-web/patches](https://github.com/xpilot-org/xpilot-web/tree/main/patches)**

Apply straight from GitHub, for example:

```sh
curl -L https://raw.githubusercontent.com/xpilot-org/xpilot-web/main/patches/tng-https-meta.patch | git apply
```
