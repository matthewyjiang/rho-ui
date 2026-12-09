---
title: How sessions run
---

Sessions belong to the Rho daemon on their machine, not to Rho UI. Rho UI lists them, shows them, and sends what you type.

<!-- Old section anchors of this page, here and in the list below, kept so old links land near what they meant: keep them. -->
<a id="things-to-know"></a>

- **Sessions outlive the window.** Close Rho UI mid-turn and the turn carries on. The daemon keeps running too: stop it with `rho daemon stop`, or from [Settings → About](./settings#the-daemon).
- **Every client sees the same sessions.** The sidebar lists every saved session on every machine you've added, whichever client started it, and shows when one is working or waiting on you, even if Rho's terminal UI started the turn. A session you start in Rho UI shows up in Rho's terminal UI too.
- **Sessions you leave are let go.** Once a session you left has nothing under way, Rho UI stops following it, so the daemon can unload it and Rho's terminal UI can open it. Switching back shows it as you left it, scroll position and typed text included, while Rho UI catches up with the daemon. You can send once it has. A `ui` panel above where you were is rebuilt, which can move the scroll.
- **Drafts last for this run.** A draft you leave with something typed waits in the sidebar until Rho UI quits.

## More about sessions

- <a id="pinned-snoozed-and-settled" href="./session-list">Active, snoozed and settled</a>
- <a href="./session-status">Done, Waiting and Watching</a>
- <a id="notifications" href="./notifications">Notifications</a>
- <a id="projects" href="./projects">Projects</a><a id="sessions-in-several-projects"></a>
- <a id="no-project" href="./no-project">No project</a>
- <a id="worktrees" href="./worktrees">Worktrees</a>
- <a id="attachments" href="./attachments">Attachments</a>
- <a id="commands-skills-and-agents" href="./commands">Commands and skills</a>
- <a id="claude-code-and-antigravity" href="./runtimes">Claude Code and Antigravity</a>
- <a href="./switching-models">Switching models</a>

## A session's agents

The sessions a session starts with the `sessions` tool fold under it in the sidebar. One level deep: what an agent starts folds under the same top session. The fold opens by itself when you open one of them, and stays as you leave it until Rho UI quits. The subagents its `agent` tool runs aren't in the sidebar: the session's **Agents** tab lists them with the sessions it started.

In the parent's transcript, each has a card after the call that started it, the same for both kinds, and a subagent's result joins its card rather than arriving apart. The card shows the result's first paragraph; the whole of it is in the subagent's session, which is where find searches it. A session gets a card only from the call that started it, not from later calls that prompt or wait on it.

A message another session sent, as a worker does to its lead, shows as a card between replies rather than as a message of yours. So does one Rho wrote itself, as when it continues a turn a restart cut short. Neither can be edited, but you can rewind to before it.

A subagent's session is read-only while its run is under way. Once a run on Rho's own loop ends, you can follow it up there. Until you send a message, the parent can still follow it up itself. Once you send one, the session is yours: its questions come to you, and the parent can't follow it up while it's on your screen. A message you send while the parent is following it up goes back in the box once the parent's run ends. A subagent on Claude Code or Antigravity can't be continued.

A subagent's result returns into its parent's turn, and its session belongs to the parent: it shows only in the parent's Agents tab, and goes when Rho no longer lists its run. A subagent that works keeps its parent's family active, and one that asks you something ranks the family as if the parent asked; the question counts in the window title and notifies as any session's does, and the parent's Agents tab has it under **Needs you**. A started session is kept, and lists on its own once its parent is gone. A started session runs as its runtime's own session agent, so Rho UI names its agent only when it is a Rho agent other than the default, such as a lead.

A question a started session asks in a turn its starter prompted goes to the starter: Rho gives it the question, and the starter answers it or asks you itself. So it doesn't count or notify as needing you, though you can still answer it in the session. Once the starter's turn ends without answering it, Rho passes it on: up to the session the starter reports to, as an orchestrator's lead, and otherwise to you, as when the starter is deleted. Once it is yours it needs you. Approvals, plan approvals and secrets always need you, and so does every question from a Rho that doesn't say which went to the starter.

Agents share one budget across every session on the daemon, whatever their project: `behavior.agent_concurrency` in Rho's config, and within it `RHO_CLAUDE_AGENT_CONCURRENCY` in the daemon's environment for Claude Code's runs. Past it, a started session's turn waits for a slot, as a subagent's run does. A Rho older than 3.10 refuses to start a session past its budget instead.

A family moves as one. It sits on its starter's shelf, and is active while any session in it is busy. Pin, snooze and settle the starter; it offers none of these, nor Delete, while any session in the family is busy. A session under it can only be settled on its own, while the family is active and the session isn't busy. While the family is active, a session in it that is settled or snoozed on its own leaves the fold for the **settled** line at the fold's end, where Restore brings it back, until it has new activity or its snooze ends. That covers one you settled, one Rho settled when its last linked pull request merged, and one quiet for a week. Search still finds it, and while it is open, from search or its starter's **Agents**, it shows in the fold. Moving the family leaves such a session's mark alone, though one settled on its own reads as settled with a settled family, which Restore brings back whole. Pinning a snoozed family brings it back as Restore does. Pinning a settled family, or new activity in its starter, brings back only the starter, since Rho UI can't tell the sessions settled with the family from those Rho settled when their pull requests merged.

The project and machine filter applies to each session on its own. A starter outside the filter, or one a search doesn't match, still shows, with its fold held open, when sessions under it do. The counts in the filter go by family: a session and the sessions under it count once, on any shelf.

A session whose starter isn't listed, because it was deleted or is a fork, shows on its own. A machine whose Rho is older than Rho UI lists the sessions it started unfolded, since its daemon doesn't say which session started which, and before Rho 3.10 lists no subagents.

- **Child sessions have their own mode, runtime and model.** The sessions a session starts through Rho's `sessions` tool, its child sessions, open in the permission mode, and on the runtime and model, you choose for them under **Child Sessions** in its settings panel, apart from its own; with none chosen, in Rho's config's mode, on Rho's own loop and its config's model. A start that names its own runtime, agent or model keeps it. A Rho too old to start them on Claude Code or Antigravity offers Rho's models alone, and one of those runtimes this machine can't run isn't offered: a saved choice of it says why, as each start fails. A choice made while a turn runs applies to the child sessions started after that turn ends: the ones the turn starts meanwhile open with the choice as it was. Each child session passes the choice on to its own child sessions, and an agent that names its own model keeps that model. The choice is saved with the session.

## Leads

A lead is a session that runs as Rho's `lead` agent: it takes a goal to merged pull requests by starting one session per pull request, answering their questions when its brief settles them, and watching the pull requests. It writes no code itself, and it asks you before it merges unless its brief says it may. It needs a Rho that has the `lead` agent.

- **A folder of its own.** A lead works in `~/.rho/leads/<name>/` on its machine (under `$RHO_HOME` if you set one), named from its first message, with `-2`, `-3`… when that name is taken.
- **The brief is yours too.** The lead keeps what it knows between turns in `brief.md` in that folder: the goal, where it may work, what it may decide without you, its pull requests and its decisions. The lead updates it whenever something in it changes, and reads it when it starts and again after Rho compacts its context, not every turn. So to change the brief, tell the lead: an edit you make by hand reaches it only at its next reread.
- **Named by its projects.** A lead's folder is in no project: the title bar and its sidebar row name the projects you picked for it instead, and the project filter shows it when any of them is chosen. A lead with no projects names none, and the project filter never hides it.
- **Its projects are where it may work.** The projects you check for a lead are the directories its tools reach, and Rho lists them to it. Check them in its draft's project list: the lead gets them as its first message starts it, so its first turn knows them. After that, add more from the lead's title bar, as any session's directories.
- **One machine for the lead and its projects.** A lead runs on the machine its draft's list chooses, and reaches only projects on that machine. Choosing another machine moves each project you checked to its checkout there. A project that machine lacks stays checked in amber, but the lead doesn't get it unless you clone it there first; switching back brings it back.
- **Its workstreams, not its workers.** An active lead's card lists the sessions it started itself: orchestrators, which each start a worker per pull request, and workers it started on its own. Its workers show only in the panel. A workstream counts as done while Rho or you mark it Done: Rho marks a worker once its last pull request merges, and, from the Rho release after 3.12, an orchestrator once it reports done with none of its pull requests unmerged; a later report clears the mark. With an older Rho, an orchestrator stays until you mark it. A question anywhere under the lead that waits on you shows on its card; one Rho gives a session to answer (see above) doesn't. The lead reads its sessions' results itself, so they move it in the list only through its own turns, which their reports start, or by needing you; and a lead doesn't sink while it works.
- **Agents and Brief in its panel.** A lead's **Agents** lists its whole tree, its workers too. Brief shows `brief.md` as it was at the end of the lead's last turn, or when you last came back to the lead, and can't be edited there.
- **Folded leads stay folded.** Unlike a session's fold, the Leads header's fold lasts across restarts, on this computer only: Rho doesn't keep it, so other Rho UIs don't share it. Folded, the sidebar still shows the card of the lead you have open.
