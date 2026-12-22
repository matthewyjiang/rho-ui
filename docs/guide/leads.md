---
title: Leads
---

A lead is a session that runs as Rho's `lead` agent. It takes a goal to merged pull requests by starting one session per pull request, answering their questions when its brief settles them, and watching the pull requests. It writes no code itself, and it asks you before it merges unless its brief says it may. It needs a Rho that has the `lead` agent.

- **It has a folder of its own**, `~/.rho/leads/<name>/` on its machine (under `$RHO_HOME` if you set one), named from its first message, with `-2`, `-3`… when that name is taken.
- **The brief is how you steer it.** The lead keeps what it knows between turns in `brief.md` in that folder: the goal, where it may work, what it may decide without you, its pull requests and its decisions. It updates the brief whenever something in it changes. It reads the brief when it starts and again after Rho compacts its context, not every turn, so an edit you make by hand reaches it only at its next reread. To change the brief, tell the lead.
- **A lead can start another lead**, which is as separate as one you start: its workstreams, questions and pull requests count toward it alone. The first lead's **Agents** keeps a link to it.
- **Brief shows `brief.md`** as it was at the end of the lead's last turn, or when you last came back to the lead. It can't be edited there.
- **The Leads and Sessions folds last across restarts**, on this computer only. Rho doesn't keep them, so other Rho UIs don't share them.

See [A lead's projects](./lead-projects) and [Workstreams](./workstreams).
