# xpilot-meta

An open-source reimplementation of the XPilot meta server.

XPilot clients discover public game servers by talking to a meta server. The classic meta server is not open source (copyright Bert Gijsbers and Ken Ronny Schouten) and still speaks this protocol on `meta.xpilot.org`. This project is a new implementation, written from scratch, that aims to be compatible with the classic meta protocol on TCP ports 4400–4402:

- **4400** — server list / protocol
- **4401** — program / extra protocol
- **4402** — FAQ

Implementation work has not started yet. The historic closed-source server is kept separately and is not a source for this rewrite.

## License

[GNU General Public License version 2.0](LICENSE) (GPL-2.0), matching classic XPilot unless this repository later records a different choice.
