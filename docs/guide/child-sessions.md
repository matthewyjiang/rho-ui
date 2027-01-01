---
title: Child sessions and subagents
---

**Agents** lists both kinds of children:

- **Child sessions** started with Rho's `sessions` tool outlive their starter. The inbox groups them under the starter, except for [leads](./leads). Use **Filter sessions** to find a child directly.
- **[Subagents](./subagents)** run by the `agent` tool return their results into the parent's turn. Their sessions belong to the parent and aren't in the sidebar.

A top session lists its whole family, a child its own children. **Background work** lists processes, workflow runs and ended subagents Rho no longer lists.

Leads and bots have an **Agents** tab from the start. If you close it, use **+** in the panel to reopen it. On a phone, use **Show panel** first. A bot's panel opens on **Memory**.

Both can [filter agents or group them by stage](./workstreams). A lead includes its orchestrators' workers. A bot includes the trees of leads it started. Channels appear in the list, not on the board. Search matches titles and row details, even under **Finished**. Clearing it restores your place.

If exactly one child needs you, the starter’s activity opens that child directly. Otherwise it opens **Agents**. A question directed to the starter does not count as a request for you. When the starter’s own status takes precedence, right-click the session and choose **Open Agents**.

**Back**, at the left of a child's title bar, returns to the session above it that was on screen when you opened it, which can skip a level. If none was, as when you open a notification from an unrelated session, it goes to the starter.

## In the transcript

- **Each child gets a card** after the call that started it, and only from that call, not from later calls that prompt or wait on it. A subagent's result joins its card. The card shows the result's first paragraph, and the whole of it is in the subagent's session, which is where Find searches it.
- **A message another session sent**, as a worker does to its lead, isn't shown as one of yours. See [Messages between sessions](./session-messages). It can't be edited, but **History** can rewind to before it.
- **A session an agent mentions is a link** with that session's project and its title as it is now, whichever of your machines it is on. One that Rho UI doesn't list, such as a deleted one, keeps the name the agent gave it. IDs in older messages stay as they are.
- **A child session runs as its runtime's own session agent**, so Rho UI names its agent only when it is a Rho agent other than the default, such as a lead.

If a starter was deleted or is a fork, its children appear separately. Until a busy machine sends its first full list, working children whose starter hasn't appeared yet stay out of the inbox. Children who need you appear immediately.
