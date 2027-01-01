---
title: Steering a turn
---

Send a message while a turn runs, with <kbd>Enter</kbd> or [the key you set](./appearance#sending), and it steers the turn. It joins the turn's next model request, attachments included.

Until the agent reads it, you can take it back, and Rho keeps it with the session: closing Rho UI, reloading its page or restarting Rho doesn't lose it. You can edit or remove your steer in any Rho UI window showing the session. If another session sent it, you can remove it but not edit it. With a Rho [too old](./versions) for this, only the Rho UI you sent it from has it, as with a steer sent while a model switch waits for the turn's end.

If you stop the turn, the steers the agent hasn't read go back in the composer. If the turn completes first, they run as the next messages. If it fails, they wait for your next message, or with an older Rho go back in the composer.

## Send now

If a shell command is holding up your message, **Send now** moves the running command to [Background work](./background-work). It keeps its output and its original time limit. The agent gets the result when it finishes. Stopping the turn no longer stops that command.

Other tools in the same step still have to finish. A script that started the command can keep running, and a question or approval still needs an answer. In a [bot’s private chat](./bots), Rho moves the command automatically when you send a message.

## After the turn

To have a message run once the turn ends, send it with <kbd>Alt</kbd>+<kbd>Enter</kbd>. You can also hold <kbd>Alt</kbd> while clicking Send, or tap **Send when done** on a phone. Where the [agent](./runtimes) can't take a message mid-turn, as Antigravity before Rho 3.42, every message waits for that.

Rho keeps these messages with the session, so they run in order with Rho UI closed, and survive a restart of Rho. Every app that shows the session can edit or remove them, but one another session sent can only be removed. Editing one takes it out of the queue: send it again and it goes last. Slash commands can't wait.

If you stop the turn or it fails, waiting messages don't run by themselves. After you stop it, the first goes in the composer if that is empty and no steer went back there. The rest run after the next message you send.

A Rho [too old](./versions) for this doesn't offer this choice. One message waits in Rho UI, which must stay open to send it.
