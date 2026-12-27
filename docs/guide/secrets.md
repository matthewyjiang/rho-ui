---
title: Secrets the agent asks for
---

The agent can ask you for a secret, such as an API key or a token, that the session's commands need. You type it into a masked box. The agent never sees it.

- **Commands get it until the turn ends.** Every command, background process and subagent the session starts after you give it, until the turn ends, gets the secret as the environment variable the request names, such as `$EXA_KEY`. Commands started later don't, and neither do workflow runs, child sessions or other sessions. To keep a secret, the agent stores it during the turn, for example with `rho mcp secret set` for an [MCP server](./mcp-keys).
- **Output masks it.** Wherever a command prints the value, the agent and the conversation see `[secret EXA_KEY]` instead, while the daemon has the session loaded. By default it unloads a session a minute or two after no window has it open, and a file that holds the value isn't masked after that.
- **A command can still send it anywhere.** Masking stops accidents, not an agent set on leaking it. Give a secret only to a session whose commands you'd trust with it, as you would a key pasted into your own shell.
- **Nothing stores it.** The value lives only in the daemon's memory. Rho UI keeps no copy once it sends one, so a value the daemon refuses is gone: type it again.
- **At least 8 characters.** Rho masks every place the value shows, so a shorter one would mask ordinary words.
- **Only you can answer, and it never times out.** <kbd>Escape</kbd> in the request declines it. It doesn't stop the turn.
- **If the request closes while you type**, as when another window answers it, your keys go nowhere rather than into the message box.

Sessions on Claude Code or Antigravity can't ask for a secret. An [older Rho](./versions-older) asks only for an [MCP server key](./mcp-keys).
