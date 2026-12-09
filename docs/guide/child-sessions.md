---
title: Child sessions and subagents
---

A session can start two kinds of children:

- **Child sessions**, which it starts with Rho's `sessions` tool. Each is a full session of its own that stays after its starter is gone, and then lists on its own. They fold under their starter in the sidebar, one level deep: what a child starts folds under the same top session.
- **Subagents**, which its `agent` tool runs. A subagent's result returns into its parent's turn, and its session belongs to the parent. Subagents aren't in the sidebar. See [Subagents](./subagents).

**Agents** lists a session's children of both kinds, but not the ones those started. A lead's lists its whole tree, its orchestrators' workers too. Background processes and workflow runs are listed under Background work instead.

## In the transcript

- **Each child gets a card** after the call that started it, and only from that call, not from later calls that prompt or wait on it. A subagent's result joins its card. The card shows the result's first paragraph, and the whole of it is in the subagent's session, which is where Find searches it.
- **A message another session sent**, as a worker does to its lead, shows among the cards rather than as one of yours. So does one Rho wrote itself, as when it continues a turn a restart cut short. Neither can be edited, but you can rewind to before it.
- **A child session runs as its runtime's own session agent**, so Rho UI names its agent only when it is a Rho agent other than the default, such as a lead.

A session whose starter isn't listed, because it was deleted or is a fork, shows on its own.
