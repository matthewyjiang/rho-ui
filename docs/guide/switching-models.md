---
title: Switching models
---

A model or permission change made while a turn runs applies when the turn ends. Until then, a model switch can still be cancelled: nothing is handed off. A reasoning level picked while a switch waits is the new model's, and applies only once the switch does. A message already waiting for [after the turn](./steering#after-the-turn) may still run on the old model.

## Handoffs

When you switch models in Rho, the new model starts from a summary, not the full history. Changing only reasoning or fast mode keeps the full history.

- **Rho UI asks first**, even mid-turn. Cancel leaves the session unchanged. With nothing to summarize, Rho switches without asking.
- **The transcript stays visible.** The new model sees earlier tool output and reasoning only if the summary includes them.
- **The session stays on its model until the summary is written.** A summary can take half a minute. Stop cancels the switch meanwhile. If no summary can be written, the switch doesn't happen and the session keeps its model and history.
- **Sessions on another runtime** keep their own conversation when their model changes: no summary is written.
- **A turn can hand off by itself.** When the session's model can't read reasoning another provider's model wrote, as in a session from an older Rho, Rho hands off to it before the turn's first request. If that fails, the prompt isn't sent.

## Switching to Claude Code or Antigravity

The model picker lists Claude Code, Antigravity and any [preview you switched on](./settings#experimental). Switching keeps the session and title. The old model writes the summary. If it runs out of usage, the new model can write it instead.

- **Claude Code can switch back to Rho** on [supported versions of Rho](./versions). The chat keeps your messages and Claude's replies but drops Claude's tool calls. Other runtimes can't switch back.
- **[Leads](./leads#on-claude-code) can switch between Rho and Claude Code**. Their workers keep running and reporting to them.
- **The agent can't run every permission mode.** If it can't run the session's, the session moves to the closest stricter mode it can, and the handoff says so. If it has none as strict, the switch is refused, as [Devin](#devin-in-bypass) refuses any but Bypass.
- **Some sessions can't switch.** Wait for the first reply and for subagents and workflows to finish. Rho explains if something else blocks the switch, such as added directories.

## Devin in Bypass

**Use Devin in Bypass…** on Devin's refusal changes that session's mode alone. An open session gets its own mode back if the switch fails. A new session keeps Bypass if you then pick a Rho model.
