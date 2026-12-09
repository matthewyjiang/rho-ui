---
title: Background work
---

Processes, workflow runs and subagents that a turn starts can outlive the turn. When one finishes, the daemon starts a turn of its own to give the model the result. The session reads **Waiting** instead of Done until the work ends and that turn is over (see [Pinned, snoozed and settled](./sessions#pinned-snoozed-and-settled)).

- **A service doesn't count.** A process the agent started as a service, such as a dev server, never holds the session in Waiting.
- **Ended work is kept.** Rho keeps each session's newest 1,000 ended jobs, so the list includes work that ended while Rho UI was closed. Work still running when Rho stopped shows as **Ended**, since how it ended is unknown.
- **Output is capped.** Past Rho's output budget the oldest output goes first, so a long-running process's output may start partway through.

Subagents have sessions of their own. See [A session's agents](./sessions#a-session-s-agents).
