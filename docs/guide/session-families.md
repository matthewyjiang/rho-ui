---
title: Families in the session list
---

A session and the sessions under it form a family, which moves as one in the sidebar. It sits on its starter's shelf, and is active while any session in it is busy.

A [lead](./leads) heads a family of its own, even when another session started it. It has its own row under **Leads**, and settles, snoozes, pins and is deleted apart from the session that started it.

A session that leads a routine has its row under **Routines**, above the leads. That is one with a [trigger](https://matthewyjiang.github.io/rho/tools-workspace/triggers), paused or not, that it added or that runs in it, and with an agent of a plugin or your own. With Rho's own `lead` or default agent, or under another session, a session with a trigger stays where it is.

- **Mark the starter, not the children.** Pin, snooze and settle the starter. It offers none of these, nor Delete, while any session in the family is busy.
- **A child can only be settled on its own**, while the family is active and the child isn't busy.
- **A child settled separately stays in Agents.** **Filter sessions** still finds it, including when Rho settled it after its last pull request merged or a week of inactivity. Restore, new activity or the end of a snooze brings it back.
- **Marking the family leaves a child's own mark alone.** A child settled on its own reads as settled while the family is, and Restore brings the family back whole. Pinning a snoozed family brings it back as Restore does.
- **Pinning a settled family brings back only the starter**, as does new activity in the starter, since Rho UI can't tell the children settled with the family from those Rho settled when their pull requests merged.
- **Filters show matching sessions individually.** A child can match even if its starter does not.

## Sessions started through MCP

A session started by an MCP client has its own place in the inbox. The client name identifies the token that started it. Sessions started with the same token on the same machine can still move together.

**All via** in a session's context menu acts on the group. It applies only to saved sessions on the group’s current shelf: active first, then snoozed, then settled. For example, restoring a snoozed group leaves settled sessions alone. A session known only from the machine that started it can't be marked. While anyone in the group is busy, the group can't move.
