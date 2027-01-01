---
title: Leads
---

A lead is a session that runs as Rho's `lead` agent. It takes a goal to merged pull requests by starting one session per pull request, answering their questions when its brief settles them, and watching the pull requests. It writes no code itself, and it asks you before it merges unless its brief says it may. It needs a Rho that has the `lead` agent.

- **It has a folder of its own**, `~/.rho/leads/<name>/` on its machine (under `$RHO_HOME` if you set one), named from its first message, with `-2`, `-3`… when that name is taken.
- **The brief is how you steer it.** The lead keeps what it knows between turns in `BRIEF.md` in that folder: the goal, where it may work, what it may decide without you, its pull requests and its decisions. It updates the brief whenever something in it changes. It reads the brief when it starts and again after Rho compacts its context, not every turn, so an edit you make by hand reaches it only at its next reread. To change the brief, tell the lead.
- **A lead can start another lead**, which is as separate as one you start: its workstreams, questions and pull requests count toward it alone. The first lead's **Agents** keeps a link to it.
- **Brief shows `BRIEF.md`** as it was at the end of the lead's last turn, or when you last came back to the lead. It can't be edited there. An older lead's file is `brief.md`.
- **The Leads and Sessions folds last across restarts**, on this computer only. Rho doesn't keep them, so other Rho UIs don't share them.

## On Claude Code

A lead can run on Claude Code instead of Rho's own loop, and so can the sessions it starts. Pick one of Claude Code's models before the first message.

- **Allow edits doesn't work there.** Child sessions open in the mode from Rho's config, so when that is Allow edits, choose another under [**Child sessions**](./child-session-settings) or each of them fails to start.
- **An open lead can [switch runtime](./switching-models#switching-to-claude-code-or-antigravity)** with Rho 3.43 or newer. On an older Rho it stays where it started.
- **A lost conversation needs a new lead.** If Claude Code loses its conversation, **Start fresh** opens a new lead in the same folder, which reads the same brief. Sessions the old lead started still report to the old one.
- **Your own `lead` agent may stay on Rho**, as one that names a model does. The picker then offers only Rho's models.

See [A lead's projects](./lead-projects) and [Workstreams](./workstreams).
