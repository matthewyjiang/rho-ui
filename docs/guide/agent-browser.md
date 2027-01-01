---
title: The agent's browser
---

Rho's daemon runs a headless Chrome for the agent's browser tools, one per session, on the session's machine. Rho UI shows it as the agent drives it, streamed from the daemon, so it works the same for a remote machine. To drive it yourself, see [Taking over the browser](./browser-takeover).

- **The first start downloads Chrome.** The first browser call on a machine downloads chrome-headless-shell, about 133 MB, so it can take a while once.
- **It unloads when idle.** The daemon closes the browser after 5 minutes without use, tabs and all, unless Rho's `[browser] unload_idle_after` says otherwise. Watching it counts as use, so a shown tab keeps it open, but a hidden panel or a closed tab doesn't. The agent's next browser call starts it again. You can also **Reopen** it, or **Restart** after a crash, without changing who drives.
- **It follows the agent** from tab to tab. You can look at any other tab while it drives, which leaves the agent on its own; the panel goes with the agent again once it changes tabs.
- **An element's outline can be stale.** A ring marks the point of the agent's newest click or hover by coordinate. An outline marks the element of one by ref, measured just before acting, so a page that moved since may have moved it.
- **A side chat's browser is its own**, and isn't shown. Only the session's is.
- **Close browser** closes the session's tabs, whoever drives. The agent's next browser call opens a new one.
- **It streams only what shows.** Rho UI asks for frames at the size it draws them, and only while they show. Scrolling a dense page can stream up to about 4 MB/s, which matters over a slow ssh link.
