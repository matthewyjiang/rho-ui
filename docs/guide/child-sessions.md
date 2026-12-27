---
title: Child sessions and subagents
---

A session can start two kinds of children:

- **Child sessions**, which it starts with Rho's `sessions` tool. Each is a full session of its own that stays after its starter is gone, and then lists on its own. The inbox shows the starter rather than a row for each child, except a [lead](./leads), which has its own. Find a child by name with **Filter sessions** to open it directly.
- **Subagents**, which its `agent` tool runs. A subagent's result returns into its parent's turn, and its session belongs to the parent. Subagents aren't in the sidebar. See [Subagents](./subagents).

**Agents** lists both kinds. The top session includes its whole family; a child session lists its own children. A lead's lists its whole tree, its orchestrators' workers too. Background processes and workflow runs are listed under Background work instead, as is an ended subagent that Rho no longer lists.

If exactly one child needs you, the starter’s activity opens that child directly. Otherwise it opens **Agents**. A question directed to the starter does not count as a request for you. When the starter’s own status takes precedence, right-click the session and choose **Open Agents**.

**Back**, at the left of a child's title bar, returns to the session above it that was on screen when you opened it, which can skip a level. If none was, as when you open a notification from an unrelated session, it goes to the starter.

## In the transcript

- **Each child gets a card** after the call that started it, and only from that call, not from later calls that prompt or wait on it. A subagent's result joins its card. The card shows the result's first paragraph, and the whole of it is in the subagent's session, which is where Find searches it.
- **A message another session sent**, as a worker does to its lead, shows among the cards rather than as one of yours. So does one Rho wrote itself, as when it continues a turn a restart cut short. Neither can be edited, but you can rewind to before it.
- **A session an agent mentions is a link** with that session's project and its title as it is now, whichever of your machines it is on. One that Rho UI doesn't list, such as a deleted one, keeps the name the agent gave it. IDs in older messages stay as they are.
- **A child session runs as its runtime's own session agent**, so Rho UI names its agent only when it is a Rho agent other than the default, such as a lead.

A session whose starter isn't listed, because it was deleted or is a fork, shows on its own. A busy machine can take a while to list its sessions after Rho UI connects; until that first list comes, a child at work whose starter isn't listed yet stays out of the inbox, rather than showing on its own. A child that needs you, as for an approval or a question, shows at once.
