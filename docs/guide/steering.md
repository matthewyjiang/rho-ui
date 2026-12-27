---
title: Steering a turn
---

Send a message while a turn runs, with <kbd>Enter</kbd> or [the key you set](./appearance#sending), and it steers the turn. It joins the turn's next model request, attachments included. The message shows at the end of the conversation at once, outlined until the agent reads it. Until then you can edit or remove it.

If you stop the turn, a steer the model hasn't read goes back in the composer. If the turn ends by itself first, the steer runs as the next message.

## After the turn

To have a message run once the turn ends, send it with <kbd>Alt</kbd>+<kbd>Enter</kbd> or the clock button. Messages that can't steer wait too:

- A message sent while the turn waits on you, as for a question or an approval.
- A message to a [Claude Code or Antigravity](./runtimes) session.

Rho keeps these messages with the session, so they run in order with Rho UI closed, and survive a restart of Rho. Every app that shows the session has them at the end of the conversation, and can edit or remove them. Editing one takes it out of the queue: send it again and it goes last. Slash commands can't wait.

If you stop the turn or it fails, waiting messages don't run by themselves. After you stop it, the first goes in the composer if that is empty. The rest run after the next message you send.

A Rho [too old](./versions) for this has no clock button. One message waits in Rho UI, which must stay open to send it.
