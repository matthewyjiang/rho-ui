---
title: MCP server keys
---

An MCP server whose config reads a key from Rho's credential store, through `env_from_secret` or `headers_from_secret`, doesn't start until the key is stored. A session with such a server shows a plug mark by its context ring, and the mark's list asks for the key.

Keys live on the session's machine, in Rho's credential store there: the OS keyring, or `~/.rho/credentials/secrets.json` when that machine's `behavior.credential_store` says so. Rho UI never keeps them. One stored key serves every session on that machine once that session's servers reload. On the machine itself, `rho mcp secret set` and `rho mcp secret delete` change or remove one.

## Keys typed in Settings

Each environment variable or header value you type for a server in Settings goes to that machine's credential store, and the server's entry names it in `env_from_secret` or `headers_from_secret`. Values never land in `config.toml`. A value written into `config.toml` by hand stays as it is until you type over it, which moves it to the store. **From env** reads a variable of the environment Rho runs in there instead. Removing a server deletes the values stored for it.

## When the agent asks for a key

The agent can ask you for a key one of Rho's MCP servers reads.

- **Check where it goes.** The request names the command Rho starts with the key, or the URL Rho sends it to as a header. The agent may have written that server's config itself.
- **The agent never sees it.** The value doesn't reach the agent, the conversation, or other windows.
- **Only you can answer, and it never times out.** <kbd>Escape</kbd> in the request declines it. It doesn't stop the turn.
- **A refused value is gone.** If the daemon refuses it, type it again. Rho UI doesn't keep a copy.
- **If the request closes while you type**, as when another window answers it, your keys go nowhere rather than into the message box, so the rest of the key can't reach the agent. Click the message box to type again.

## When a key applies

Saving a key reloads the session's servers so the server starts with it. Rho reloads only between turns, so a save made during a turn waits for it to end. **Reload servers** in the mark's list also picks up edits to `config.toml` and keys stored elsewhere, from another session or with `rho mcp secret set`. Servers that would start the same way keep running, and the rest restart.
