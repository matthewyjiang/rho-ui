---
title: MCP server keys
---

An MCP server whose config reads a key from Rho's credential store, through `env_from_secret` or `headers_from_secret`, doesn't start until the key is stored. A session with such a server shows a plug mark by its context ring, and the mark's list asks for the key.

Keys live on the session's machine, in Rho's credential store there: the OS keyring, or `~/.rho/credentials/secrets.json` when that machine's `behavior.credential_store` says so. Rho UI never keeps them. One stored key serves every session on that machine once that session's servers reload. On the machine itself, `rho mcp secret set` and `rho mcp secret delete` change or remove one.

## Keys typed in Settings

Each environment variable or header value you type for a server in Settings goes to that machine's credential store, and the server's entry names it in `env_from_secret` or `headers_from_secret`. Values never land in `config.toml`. A value written into `config.toml` by hand stays as it is until you type over it, which moves it to the store. **From env** reads a variable of the environment Rho runs in there instead. Removing a server deletes the values stored for it.

Config files share keys by server and variable or header name, not address. Use a different server name to keep keys separate. Rho UI asks before replacing an unexpected key and won't use it for a blank field. Older Rho versions skip this check.

When one save changes both a server and its key, the old key is deleted first, so it never goes to the new address. If the save is cut off, the server has no key until you type it again.

## When the agent asks for a key

The agent asks you for the key as a [secret for the session's commands](./secrets), then stores it with `rho mcp secret set`. The request names the variable, not the server, and the server gets the key wherever its config points. The agent may have written that config, so check the server's command or URL in Settings before its servers reload. In Auto mode nobody approves the store in between.

An [older Rho](./versions-older) asks instead for a key one of its servers reads, and stores it itself. That request names the command Rho starts with the key, or the URL Rho sends it to as a header. Check it before you type: the agent may have written that server's config itself.

## When a key applies

Saving a key reloads the session's servers so the server starts with it. Rho reloads only between turns, so a save made during a turn waits for it to end. **Reload servers** in the mark's list also picks up edits to `config.toml` and keys stored elsewhere, from another session or with `rho mcp secret set`. Servers that would start the same way keep running, and the rest restart.
