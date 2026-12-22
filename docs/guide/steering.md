---
title: Steering a turn
---

Send a message while a turn runs, with <kbd>Enter</kbd> or [the key you set](./appearance#sending), and it steers the turn. It joins the turn's next model request, attachments included. Until the model reads it, the message waits above the composer, and you can take it back.

Some messages can't steer. These go as the next prompt once the turn ends:

- A message sent while the turn waits on you, as for a question or an approval.
- A message to a [Claude Code or Antigravity](./runtimes) session.

If you stop the turn, a message still waiting goes back in the composer and starts no turn.
