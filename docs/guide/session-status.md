---
title: Done, Waiting and Watching
---

**Done** means a session's turn ended. Rho keeps it, so every app connected to the daemon agrees. A session stays Done until you open it in any of them, and a turn that ends while Rho UI is closed leaves its session Done too. The session on screen turns Done as well if its turn ends while Rho UI's window doesn't have the focus, until you come back to the window.

Two states look like Done but aren't:

- **Waiting.** The turn ended, but work it waits on runs on: a background task, a subagent or a workflow run. The session turns Done only once that work ends and any turn Rho starts to read its result is over. Only a main session, one listed directly in the sidebar, [notifies](./notifications) then. A process the agent started as a service, such as a dev server, doesn't count, so the session can be Done while it runs.
- **Watching.** The agent watches a pull request, and Rho wakes the session when the pull request changes. The session reads Watching until the watch ends. Watching doesn't keep a session active, so you can still snooze or settle it.

See [Background work](./background-work) and [Pull requests](./pull-requests).
