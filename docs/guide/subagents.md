---
title: Subagents
---

A subagent's session belongs to the session that ran it. It normally shows only in the parent's **Agents** list. When Rho no longer lists its ended run, it moves to the parent's **Background work**. While a turn you started in it runs, **Filter sessions** finds it too, and it shows on its own if its parent isn't listed.

- **It counts as part of the parent.** A working subagent keeps its parent's family active. One that asks you something ranks the family as if the parent asked: the parent's main session, the one listed directly in the sidebar, counts in the window title and notifies, and the question shows under **Needs you** in the parent's **Agents**.
- **It's read-only while its run is under way.** Only the subagent writes to it, and you answer its questions in the parent's session.
- **You can follow one up once its run ends**, if it ran on Rho's own loop. A subagent on Claude Code or Antigravity can't be continued.
- **Sending a message takes it over.** Until you send one, the parent can still follow the subagent up itself. Once you do, or open it while a turn you started in it runs, you hold it while it's on your screen: its questions come to you, and the parent can't follow it up. Leave it and the parent can follow it up again, and your next message takes it back. A message you send while the parent is following it up goes back in the box once the parent's run ends, to send then.
