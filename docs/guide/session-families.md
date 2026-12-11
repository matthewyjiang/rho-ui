---
title: Families in the session list
---

A session and the sessions under it form a family, which moves as one in the sidebar. It sits on its starter's shelf, and is active while any session in it is busy.

- **Mark the starter, not the children.** Pin, snooze and settle the starter. It offers none of these, nor Delete, while any session in the family is busy.
- **A child can only be settled on its own**, while the family is active and the child isn't busy.
- **While the family is active, a child settled or snoozed on its own leaves the fold** for the **settled** line at the fold's end. That covers one you settled, one Rho settled when its last linked pull request merged, and one quiet for a week. Restore brings it back, as do new activity and the end of its snooze. Search still finds it in the fold. While it's open, as right after you settle it there, the settled line stays open over it.
- **Marking the family leaves a child's own mark alone.** A child settled on its own reads as settled while the family is, and Restore brings the family back whole. Pinning a snoozed family brings it back as Restore does.
- **Pinning a settled family brings back only the starter**, as does new activity in the starter, since Rho UI can't tell the children settled with the family from those Rho settled when their pull requests merged.
- **Filters go by session, counts by family.** The project and machine filter applies to each session on its own. A starter outside the filter, or one a search doesn't match, still shows, with its fold open, when sessions under it do. The filter's counts count a family once, on any shelf.
- **The fold remembers until you quit.** It opens by itself when you open one of its sessions, and stays as you leave it until Rho UI quits.

## Sessions started through MCP

A group such as **grok2 via MCP** has no starter session to mark. It stays active while any session is active or busy. Otherwise it’s snoozed if any session is snoozed, and settled once all are settled. New activity or a snooze ending can bring the group back.

Settle, Snooze and Restore affect only saved sessions on the group’s current shelf, each on the machine where it runs. For example, restoring a snoozed group leaves settled sessions alone. A session known only from the machine that started it can’t be marked, so it can keep the group active. While anyone in the group is busy, the group can’t move.
