---
title: Workstreams
---

A lead’s workstreams are the sessions it started itself: orchestrators and solo workers. **Agents** includes the whole tree, even when you filter the inbox. You can also search for an individual worker by name.

Merge progress counts distinct pull requests linked to a workstream or its workers. A worker can have several links or none. Settled workers still count, even after Rho removes a worktree, as long as Rho still knows who started them. The lead counts each pull request once across active workstreams, not its history.

- **A workstream counts as done while it is marked Done**, by Rho or by you. Rho marks a worker once its last pull request merges, and an orchestrator once it reports done with none of its pull requests unmerged. A later report from the orchestrator clears its mark.
- **A request anywhere under the lead can need you.** If only one session needs you, the lead’s activity opens it directly, even if it has several questions. Otherwise it opens **Agents**. See [Questions from child sessions](./child-session-questions).
- **Its sessions' results move it only through its own turns.** The lead reads them itself, in turns their reports start. A question that waits on you moves it too. A lead doesn't sink while it works.
