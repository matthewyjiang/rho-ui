---
title: Workstreams
---

A lead’s workstreams are the sessions it started itself: orchestrators and solo workers. Another lead it started isn't one. **Agents** includes the whole tree, even when you filter the inbox. **Filter sessions** also finds a worker by name.

In **Agents**, both filters must match the same session. The board groups sessions by their own stage, not their workstream’s progress. A session that still works, waits, watches, asks its starter or is queued is in progress, even once its pull request merged. So is one at rest with an open pull request, and one whose last turn failed with none merged or closed. The pull request filter uses the session’s branch pull request or, failing that, its last linked pull request with a known status. A subagent doesn’t inherit its parent’s pull request.

Merge progress counts distinct pull requests linked to a workstream or its workers. A worker can have several links or none. Settled workers still count, even after Rho removes a worktree, as long as Rho still knows who started them. The lead counts each pull request once across active workstreams, not its history.

- **A workstream counts as done while it is marked Done**, by Rho or by you. Rho marks a worker once its last pull request merges, and an orchestrator once it reports done with none of its pull requests unmerged. A later report from the orchestrator clears its mark. While a session under it needs you, **Agents** doesn’t fold it away.
- **A request anywhere under the lead can need you.** If only one session needs you, **1 needs you** on the lead’s row opens it directly, even if it has several questions. A higher count opens **Agents**, or on a phone and in a window narrower than 720 px, the lead’s conversation. See [Questions from child sessions](./child-session-questions).
- **Its sessions' results move it only through its own turns.** The lead reads them itself, in turns their reports start. A question that waits on you moves it too. A lead doesn't sink while it works.
