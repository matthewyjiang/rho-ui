---
title: MCP server sign-in
---

Some HTTP MCP servers sign you in with OAuth instead of a key: the server sends you to its own page to approve Rho, and Rho keeps the tokens it gets back. Until a server has them, it doesn't start, and it reads **Needs sign-in** in Settings and in a session's plug mark.

- **A sign-in only starts when you ask.** **Sign in…** on the server's row or in a session's plug mark, or saving a server whose **Test connection** found it needs one. A session never opens a browser itself.
- **The page opens on this machine**, in its default browser, even for a server on another machine. After you approve, the browser comes back to Rho UI on a local port, and Rho UI hands what it brought to that machine's Rho, which finishes the sign-in. If no browser opens, open the page from the dialog, or copy its address into a browser on this machine. If Rho UI can't get a local port, the sign-in doesn't start and says why.
- **Tokens live on the server's machine**, in Rho's credential store there, like [keys](./mcp-keys). Every session on that machine uses them. Rho starts the server again in the sessions waiting for it, except one mid-turn, which gets it once it [reloads](./mcp-keys#when-a-key-applies).
- **A sign-in waits five minutes** for you to finish in the browser, then fails. Closing the dialog cancels it.
- **One sign-in at a time per machine**, counting provider sign-ins.
- **[In a browser](./browser)**, the sign-in finishes by itself when Rho UI's address starts with `http://127.0.0.1`, as on the server's own machine or through `ssh -L`. Anywhere else, the tab you land on after approving may not load: copy its whole address and paste it into the dialog. That address holds a code that works once, so don't share it.
- **On a phone**, the sign-in fails if the phone closes the page's connection while you approve in another tab. Finish it on a computer.
- **A provider that only returns to a registered address** needs `http://127.0.0.1:8765/oauth/callback`, which a browser uses unless Rho UI's own address there has another port. The desktop app's port differs each time.

Signing in needs a newer Rho; see [Rho versions](./versions).
