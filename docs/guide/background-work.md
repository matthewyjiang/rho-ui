---
title: Background work
---

Processes, workflow runs and subagents that a turn starts can outlive the turn. When one finishes, the daemon starts a turn of its own to give the model the result. The session reads **Waiting** instead of Done until the work ends and that turn is over (see [Done, Waiting and Watching](./session-status)).

- **A service doesn't count.** A process the agent started as a service, such as a dev server, never holds the session in Waiting.
- **Ended work is kept.** Rho keeps each session's newest 1,000 ended jobs, so the list includes work that ended while Rho UI was closed. Work still running when Rho stopped shows as **Ended**, since how it ended is unknown.
- **Output is capped.** Past Rho's output budget the oldest output goes first, so a long-running process's output may start partway through.
- **An open request comes first on a phone.** On a short page the list keeps to one row and scrolls, with the rest counted beside it. With the keyboard up on a phone held sideways it isn't shown: close the keyboard to stop something.

Subagents have sessions of their own. See [Subagents](./subagents).
