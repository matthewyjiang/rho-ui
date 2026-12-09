---
title: Switching models
---

A model or permission change made while a turn runs applies when the turn ends. A session's runtime never changes. It stays on Claude Code, Antigravity or Rho's own loop for its whole life (see [Claude Code and Antigravity](./runtimes)).

## Handoffs

Switching a Rho session that has a conversation to another model hands the conversation off: Rho has a model write a summary of it, and the new model starts from that summary, not the full history. The transcript stays as it was. A change that keeps the model, such as its reasoning level or fast mode, keeps the full history.

- **The new model reads only the summary.** Earlier turns' tool output and reasoning reach it only as far as the summary carries them.
- **The session stays on its model until the summary is written.** A summary can take half a minute. If no summary can be written, the switch doesn't happen and the session keeps its model and history.
- **Claude Code and Antigravity sessions** keep their own conversation when their model changes: no summary is written.
- **A turn can hand off by itself.** When the session's model can't read reasoning another provider's model wrote, as in a session from an older Rho, Rho hands off to it before the turn's first request. If that fails, the prompt isn't sent.
