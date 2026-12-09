---
title: Workstreams
---

An active lead's card lists its workstreams: the sessions it started itself. Those are orchestrators, which each start a worker per pull request, and workers it started on its own. Its other workers show only in its **Agents** list, which holds its whole tree.

- **A workstream counts as done while it is marked Done**, by Rho or by you. Rho marks a worker once its last pull request merges, and an orchestrator once it reports done with none of its pull requests unmerged. A later report from the orchestrator clears its mark.
- **A question that waits on you shows on the card**, from anywhere under the lead. See [Questions from child sessions](./child-session-questions).
- **Its sessions' results move it only through its own turns.** The lead reads them itself, so they move it in the list only through the turns their reports start. A question that needs you moves it too. A lead doesn't sink while it works.
