//! Static text served on the interactive, FAQ and nick ports. This is our own
//! wording, not copied from the classic server.

pub const BANNER: &str = "\r\n\
Welcome to the XPilot Meta server.\r\n\
\r\n\
This is an open-source meta server (xpilot-org/xpilot-meta).\r\n\
Available ports:\r\n\
4400:   This port. The interactive user port.\r\n\
4401:   The program port. Lists every server in one go, then closes.\r\n\
4402:   The FAQ port. Sends the FAQ in one go, then closes.\r\n\
4403:   The nickname port. (Empty: this meta keeps no nick database.)\r\n\
\r\n\
Type \"help\" to list possible commands.\r\n\
\r\n\
>";

pub const HELP: &str = "\r\n\
Possible commands:\r\n\
HELP        LIST        2LIST       QUIT        SERVER      STATUS\r\n\
FAQ         NEWS        NICKS\r\n\
Also try \"help help\".\r\n\
\r\n\
Port 4401 lists all servers in one go and closes; use it from programs.\r\n\
The list format is:\r\n\
version:hostname:port:users:map:mapsize:author:status:bases:fps:players:\r\n\
sound:uptime:teambases:timing:ip:freebases:queue\r\n";

pub const H_LIST: &str = "\r\n\
HELP LIST\r\n\
Lists every server reporting to the meta server:\r\n\
version  hostname  port  users  uptime  map\r\n\
\"2list\" lists only servers that have at least one player.\r\n";

pub const H_SERVER: &str = "\r\n\
HELP SERVER\r\n\
\"server\" prints the selected server. \"server <name>\" selects the first\r\n\
server whose hostname starts with <name>; \"status\" then reports on it.\r\n";

pub const H_STATUS: &str = "\r\n\
HELP STATUS\r\n\
Reports the status of the server selected with the \"server\" command.\r\n";

pub const H_QUIT: &str = "\r\n\
HELP QUIT\r\n\
Closes your connection to the meta server.\r\n";

pub const H_HELP: &str = "\r\n\
HELP HELP\r\n\
\"help\" lists the commands. \"help <command>\" explains one command.\r\n";

pub const H_NEWS: &str = "\r\n\
HELP NEWS\r\n\
Shows news about this meta server.\r\n";

pub const H_FAQ: &str = "\r\n\
HELP FAQ\r\n\
Sends the XPilot FAQ. You can also read it from port 4402:\r\n\
      telnet meta.xpilot.org 4402 > faq\r\n";

pub const H_NICKS: &str = "\r\n\
HELP NICKS\r\n\
Lists stored nicknames. This meta keeps no nick database, so the list is\r\n\
always empty.\r\n";

pub const NO_SERVERS: &str = "\r\n\
There are no servers reported to the Meta server.\r\n";

pub const NICK_UNSUPPORTED: &str = "\r\n\
Nickname registration is not supported on this meta server.\r\n";

pub const NEWS: &str = "\r\n\
XPilot meta server news\r\n\
-----------------------\r\n\
This is an open-source reimplementation of the classic XPilot meta server.\r\n\
It speaks the classic meta protocol and keeps no nickname database.\r\n\
See https://github.com/xpilot-org/xpilot-meta\r\n";

/// A self-contained FAQ (CRLF), long enough for clients that expect a few KiB.
pub const FAQ: &str = "\r\n\
XPilot meta server - Frequently Asked Questions\r\n\
================================================\r\n\
\r\n\
Q: What is XPilot?\r\n\
A: XPilot is a multiplayer 2D space combat game, first released in 1991.\r\n\
   Players fly small ships in a gravity world, shooting each other and\r\n\
   capturing bases. It is free software under the GNU GPL version 2.\r\n\
\r\n\
Q: What is a meta server?\r\n\
A: Public XPilot game servers register themselves with a meta server so\r\n\
   that clients can discover them. The meta server does not run any games\r\n\
   itself; it only keeps a live directory of the game servers that are\r\n\
   currently up, and hands that list to clients and other programs.\r\n\
\r\n\
Q: How do I see the list of servers?\r\n\
A: Connect to TCP port 4401 of a meta server (for example\r\n\
   \"telnet meta.xpilot.org 4401\"). The meta sends one line per server and\r\n\
   closes the connection. Each line has 18 colon-separated fields:\r\n\
   version, hostname, port, users, map, map size, author, status, bases,\r\n\
   frames-per-second, player list, sound, uptime, team bases, timing,\r\n\
   IP address, free bases and queue length.\r\n\
\r\n\
Q: How does a game server get listed?\r\n\
A: The game server sends UDP datagrams to port 5500 of the meta server,\r\n\
   describing itself (\"add server ...\"). It refreshes this at least every\r\n\
   few minutes. A server that stops reporting is dropped automatically.\r\n\
\r\n\
Q: Does this meta store my nickname?\r\n\
A: No. This open-source meta server is stateless: it keeps no nickname or\r\n\
   player-name database. The old nick-registration commands are accepted\r\n\
   but do nothing, and the nickname port (4403) is always empty.\r\n\
\r\n\
Q: Where is the source?\r\n\
A: https://github.com/xpilot-org/xpilot-meta\r\n\
\r\n\
Q: How do I run my own game server?\r\n\
A: Build XPilot from source and run \"xpilots\" with -reportMeta so that it\r\n\
   registers with the meta servers named in its configuration. See the\r\n\
   XPilot documentation for the full list of options.\r\n\
\r\n\
That's all for now. Happy hunting!\r\n";
