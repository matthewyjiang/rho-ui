---
title: Messages between sessions
---

An agent can write to your other sessions, on any linked machine, with Rho's `sessions` tool. All it sent in one turn shares one line in the transcript, where the first message went. A message that didn't arrive has a line of its own that says why.

The line opens the whole exchange with that session, both sides. So does the button on the card of a session the agent started. In a [bot's](./bots) Rho chat, which has no cards, a started session counts in the line too.

What it shows comes from the conversation you opened it in:

- **It outlasts the other session.** A deleted session, or one on a machine that is off, keeps its part.
- **It has only what the two said to each other.** What you asked for in the other session, and the answer, are there. Open the session to read them.
- **Older messages come with older history.** In a long conversation, scroll up to load them.
- **Messages a script sent are missing.** Rho doesn't report those an agent sends from inside its `codemode` tool.
