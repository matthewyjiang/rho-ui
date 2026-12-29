---
title: Links to sessions
---

[In a browser](./browser), the page's address names the session on screen after its `#`. Copy the address to link to that session, and open such a link to go to it:

| Session | After the `#` |
| --- | --- |
| On the server's machine | `session=ID` |
| On another machine | `session=ID&machine=MACHINE`, with the ID its Rho gave itself |

A link to another machine's session works on any Rho UI that has that machine, whatever it is called there. If the machine can't be reached, Rho UI says so and opens nothing. While Rho UI waits for a machine's sessions, clicking or typing in what is on screen cancels the link.

A link holds no token, so it opens in a tab that already shows Rho UI. For a new tab, add `&session=ID` to the URL the server printed. That URL lets whoever has it run commands as you, so don't share it.

The browser's back button returns to the session on screen before you followed a link. It skips those you opened in the sidebar.
