---
title: Background work
---

Processes, workflow runs and subagents that a turn starts can outlive the turn. When one finishes, Rho starts a turn of its own to give the model the result. The session reads **Waiting** instead of Done until the work ends and that turn is over (see [Done, Waiting and Watching](./session-status)).

Running work appears above the composer. **Background work** isn't in the right panel's list: running work opens it, and so does the command palette while there is any, running or ended. A bot's chat doesn't show running work, so a bot's panel lists **Background work** while there is some.

- **A service doesn't count.** A process the agent started as a service, such as a dev server, never holds the session in Waiting.
- **Ended work is kept.** Rho keeps each session's newest 1,000 ended jobs, so the list includes work that ended while Rho UI was closed. **Ended** means Rho lost track of the job and doesn’t know its outcome.
- **Needs a look** keeps the most recent failure today and any failures the agent hasn't received yet. Other failures stay in **Finished** with successful and stopped jobs. A nonzero exit can be normal, such as a search with no matches.
- **Output is capped.** New output follows the last line only while you’re at the bottom. **Copy output** takes everything still available, even lines outside the window. Past Rho's output budget the oldest output goes first, so a long-running process's output may start partway through.
- **An open request comes first on a phone.** On a short page the list gives way, down to one row, and scrolls. With the keyboard up on a phone held sideways it isn't shown: close the keyboard to stop something.

Subagents have sessions of their own. See [Subagents](./subagents).
