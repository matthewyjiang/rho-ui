---
title: Done, Failed, Waiting and Watching
---

**Done** means a session's turn ended. Rho keeps it, so every app connected to the daemon agrees. A session stays Done until you open it in any of them, and a turn that ends while Rho UI is closed leaves its session Done too. The session on screen turns Done as well if its turn ends while Rho UI's window doesn't have the focus, until you come back to the window.

Neither an **Agents** list nor the sidebar says Done of a session an agent started, as its starter reads the result. At rest such a session shows how its pull request stands, or **Idle** if it has none, whether or not you opened it. While sessions under it work, wait or watch, it shows how many are in progress instead, or how many need you, if any do. A lead keeps Done in the sidebar, as you talk to it yourself.

**Failed** takes Done's place when the last turn failed or ran out of time, and clears the same way. A session an agent started, unless it is a lead, keeps it in its starter's **Agents** list even after you open it, until its next turn or until it is marked Done. The starter's row in the sidebar says Failed for it only when you prompted the turn that failed, until you see it. The starter handles the turns it prompted itself. A turn you stopped isn't a failure. Neither is one a restart of Rho cut short, except in a session an agent started, as Rho doesn't continue those.

In the transcript, **Failed** means an error only: a turn that ran out of time reads **Stopped** there, as does one that a content filter or a token limit ended. When a content filter stops a turn before it used any tool, Rho drops the turn and its prompt, so both are gone once you reopen the session.

Two states look like Done but aren't:

- **Waiting.** The turn ended, but work it waits on runs on: a background task, a subagent or a workflow run. The session turns Done only once that work ends and any turn Rho starts to read its result is over. Whether that [notifies](./notifications) you depends on who prompted it. A process the agent started as a service, such as a dev server, doesn't count, so the session can be Done while it runs.
- **Watching.** The agent watches a pull request, and Rho wakes the session when the pull request changes. The session reads Watching until the watch ends, except after a turn you prompted, which reads Done until you see it. Watching doesn't keep a session active, so you can still snooze or settle it.

See [Background work](./background-work) and [Pull requests](./pull-requests).
