---
title: Online, asleep and unreachable
---

Two [linked machines](./linked-machines) keep a connection up between them, and each says how the other is:

- **Online**, with the last round trip. On Tailscale or NetBird, **Relayed** means through one of its servers, which is slower than **Direct**.
- **Connecting**, until they first connect after a start or a link.
- **Asleep since …**, from when it said it was going to sleep, as Rho does on Linux and macOS.
- **Unreachable since …**, when its Rho stopped, or it went quiet: its bridge stopped, it lost power, or the network is down. That shows within about 90 seconds.
- **Update …**, when their Rhos are too far apart to keep a link. It names the machine with the older one.
- **Unlinked by …**, when it unlinked this machine while they were apart.

![A link to an asleep mac](/shots/machines-asleep.webp)

For a machine Rho UI can't reach itself, it uses what a link says: an asleep machine reads "asleep since …", not as an error.

## What happens to work

Work runs on its machine, whatever happens to the link. Agents can't start or drive sessions on a machine that is asleep or unreachable. What a starter hears of a session on the other machine:

| What happens | What the starter hears |
| --- | --- |
| The link drops, or the machine sleeps | How each turn ended, once they reconnect |
| The starter's daemon restarts | How each turn ended, once they reconnect and the starter loads |
| The other daemon stops or restarts mid-turn | That the turn was interrupted |
| Either machine unlinks the other | That the session is detached |

A detached session stays on its machine: open it there to carry on.

Not yet kept across a restart: pull requests a session watched on a machine whose daemon restarted, and a starter staying at work after its own daemon restarted.
