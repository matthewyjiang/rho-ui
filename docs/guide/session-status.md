---
title: Done, Failed, Waiting and Watching
---

**Done** means a session's turn ended. Rho keeps it, so every app connected to the daemon agrees. A session stays Done until you open it in any of them, and a turn that ends while Rho UI is closed leaves its session Done too. The session on screen turns Done as well if its turn ends while Rho UI's window doesn't have the focus, until you come back to the window.

**Failed** takes Done's place when the last turn failed or ran out of time, and clears the same way. A session an agent started, unless it is a lead, keeps it in its starter's **Agents** list even after you open it, until its next turn or until it is marked Done. A turn you stopped isn't a failure. Neither is one a restart of Rho cut short, except in a session an agent started, as Rho doesn't continue those.

Two states look like Done but aren't:

- **Waiting.** The turn ended, but work it waits on runs on: a background task, a subagent or a workflow run. The session turns Done only once that work ends and any turn Rho starts to read its result is over. Whether that [notifies](./notifications) you depends on who prompted it. A process the agent started as a service, such as a dev server, doesn't count, so the session can be Done while it runs.
- **Watching.** The agent watches a pull request, and Rho wakes the session when the pull request changes. The session reads Watching until the watch ends, except after a turn you prompted, which reads Done until you see it. Watching doesn't keep a session active, so you can still snooze or settle it.

**Agents** says the same of each session as the inbox. A session at rest says how its pull request stands there instead, such as CI passed. While one says anything else, a dot beside the number shows its checks, as in the inbox.

See [Background work](./background-work) and [Pull requests](./pull-requests).
