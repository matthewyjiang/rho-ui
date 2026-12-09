---
title: MCP servers
---

Each machine's Rho sets up MCP servers for its sessions, from its `config.toml` and from plugins. Servers are per machine: every session there can use them. **Settings → MCP & hooks** edits them on the machine it shows.

- **Rho UI never writes `config.toml` itself.** Adding, editing, turning off or removing a server changes the file on that machine, through its Rho. A plugin's server goes with its plugin, so turn the plugin off under Plugins instead.
- **A server keeps its name, and so does each value it holds.** Stored values belong to their names. To rename a server, add it again under the new name and remove the old one. To rename a value, remove it and add it again.
- **Paste config** reads the JSON a server's README gives for Claude, Cursor or VS Code, or a TOML `[mcp.servers]` table, and fills in the form. Nothing is saved until you save. A paste that names several servers fills in the first, so paste again for the others. A value written as `${VAR}` or `${env:VAR}` reads that variable. One that only stands for a value, such as `Bearer ${TOKEN}`, `$TOKEN`, `<YOUR_TOKEN>` or `your-api-key`, is left for you to type.
- **Test connection** starts the server as a session on that machine would, lists its tools and stops it. It saves nothing: values you typed are used for the test and stored only when you save. A server sign-in (OAuth) can't happen in a test. The first session that starts the server asks for it.
- **Open sessions keep the servers they started with** until they reload. A reload waits while a turn runs.
- **Tokens belong in headers and the environment.** An HTTP server's URL shows without its user, password, query values or fragment, as `https://api.example.com/mcp?key=…`. A stdio server's command line shows as written, so keep tokens out of its arguments.

## Status

- **In a session**, a plug mark shows by the context ring when one of its servers needs a key, fails to start, times out, has an invalid config, or is still connecting. Its list gives each server's error. Rho UI checks again while servers start and after each turn.
- **In Settings**, a server reads as the session on screen sees it, when that session runs on the machine shown. Otherwise it reads as the last session on that machine found it when it started, which may be out of date. The daemon forgets that when it restarts or a key stored for the server changes, and an edit to the server hides it until a session starts the server again.

For keys, see [MCP server keys](./mcp-keys). For a project's servers, see [Trusting a project](./project-trust).
