---
title: Side chats
---

A side chat asks something aside without changing the session. Start one with `/side` or `/btw` and a question in the session's composer, or open an empty one. You can have several.

- **It's a fork.** It starts from the session's conversation as Rho last saved it, so a turn still under way isn't in it, and works in the same folder as the same agent on the same model. Nothing in it goes back to the session.
- **It asks before it acts.** It opens in Supervised mode, or Plan if the session is in Plan, and Rho tells its model it's a side chat that should leave the workspace alone. Change its mode if you want it to edit.
- **Closing it deletes it**, stopping its turn and background work first. Rho UI asks first when it is working, waits on your answer or holds a message you haven't sent, but not for background work alone. Side chats don't come back after Rho UI quits. Rho keeps them, unlisted, until you delete their session, which deletes them too.
- **Its turns don't refresh Files and Changes.** Those reload when the session's turn ends.
- **A session forks once its first message is sent.** A side chat can't start another, and neither can a subagent's session.
