---
title: Suggested next message
---

After a reply, the empty message box can show in gray what you are likely to type next. If it ends in an ellipsis, hover over the text or the key beside it to read the whole message. <kbd>Tab</kbd>, or the arrow after it on a phone, puts it in the box to edit or send. Nothing is ever sent for you.

It is off by default. Turn on **Suggest next message** under **Settings → Agents → Behavior → Workspace**.

- **It costs a little.** Rho makes one small extra request after each of your turns, on the session's model unless you choose another for the `prompt-suggestion` agent in **Settings → Agents → Your agents**. It counts in the session's cost.
- **What the model reads.** Your last few messages and the end of the last reply. The provider of the model you choose sees those of every conversation, whatever model the conversation runs on.
- **Some sessions need a model chosen first.** Claude Code, Antigravity, Devin and Kiro sessions have no Rho model of their own, so they get suggestions only once you choose one.
- **There isn't always one.** Turns that another session, a trigger or finished background work started bring none, nor does a reply with no clear next message. Side chats get none.
- **Every device shows it** until a turn starts, even after you took it on one.
