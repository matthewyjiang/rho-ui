---
title: Commands and skills
---

Type `/` at the start of a message, or `$` anywhere, to complete the session's commands and [skills](./skills): Rho's own commands, [prompt templates](./prompts), MCP prompts, workflows and agents.

- **Commands Rho's terminal UI runs itself**, such as `/model`, aren't offered. Use the composer's footer instead. `/side` and `/btw` still work and start a [side chat](./side-chats).
- **To run a new session as one of the workspace's agents**, start its first message with `/agent:<name>` and the task.
- **An MCP prompt** runs as `/mcp:<server>:<name>`, followed by its arguments: everything after the command for a prompt of one argument, else `name=value` words. When its server suggests values for an argument, the menu lists them. <kbd>Tab</kbd> takes one, and <kbd>Enter</kbd> takes one only once you've moved the highlight, so a value you typed yourself sends as it is.
- **While the agent works, a command stays in the composer** with a warning. Send it once the agent has finished. `/side` and `/btw` go at any time.
- **A file you add while the session is open**, such as a new prompt template, shows in the menu and runs without reopening the session.
- **A `/<namespace>:<name>` command a session on Rho's own loop doesn't have**, such as a misspelt `/prompt:reveiw`, is refused rather than sent, and stays in the composer for you to fix. A plain `/word` the session doesn't list goes to the agent as you typed it.
