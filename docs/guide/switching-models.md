---
title: Switching models
---

A model or permission change made while a turn runs applies when the turn ends. Until then, a model switch can still be cancelled: nothing is handed off. A reasoning level picked while a switch waits is the new model's, and applies only once the switch does. A message already waiting for [after the turn](./steering#after-the-turn) may still run on the old model.

## Handoffs

Switching a Rho session that has a conversation to another model hands the conversation off: Rho has a model write a summary of it, and the new model starts from that summary, not the full history. The transcript stays as it was. A change that keeps the model, such as its reasoning level or fast mode, keeps the full history.

- **Rho UI asks first.** Picking a model that would hand off asks before anything is summarized, even mid-turn; Cancel leaves the session as it was. A session with nothing to summarize switches without asking.
- **The new model reads only the summary.** Earlier turns' tool output and reasoning reach it only as far as the summary carries them.
- **The session stays on its model until the summary is written.** A summary can take half a minute. If no summary can be written, the switch doesn't happen and the session keeps its model and history.
- **Sessions on another runtime** keep their own conversation when their model changes: no summary is written.
- **A turn can hand off by itself.** When the session's model can't read reasoning another provider's model wrote, as in a session from an older Rho, Rho hands off to it before the turn's first request. If that fails, the prompt isn't sent.

## Switching to Claude Code or Antigravity

A Rho session's picker also lists Claude Code's and Antigravity's models, and those of a [preview you switched on](./settings#experimental). Picking one hands the session off to that agent in place: same session, title and transcript, and the agent starts from the summary.

- **It's one way for now.** A session on another runtime can't switch back to Rho or to another agent. Start a new session instead.
- **The agent can't run every permission mode.** If it can't run the session's, the session moves to the closest stricter mode it can, and the handoff says so. If it has none as strict, the switch is refused, as [Devin](#devin-in-bypass) refuses any but Bypass.
- **Some sessions can't switch.** Rho refuses while the session has no reply yet, has sessions, subagents or background work it started still running, or uses what only Rho's loop has, such as added directories. The refusal says why, and the session stays on Rho.

## Devin in Bypass

**Use Devin in Bypass…** on Devin's refusal changes that session's mode alone. An open session gets its own mode back if the switch fails. A new session keeps Bypass if you then pick a Rho model.
