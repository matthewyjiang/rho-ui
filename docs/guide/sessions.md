---
title: Sessions
---

Sessions belong to the Rho daemon, not to Rho UI. The sidebar lists every saved session on every machine you've added, whichever client started it, and shows when one is working or waiting on you, even if Rho's terminal UI started the turn.

## Pinned, snoozed and settled

Each machine's Rho daemon keeps whether a session is pinned, snoozed or settled, so every Rho UI connected to it, on any computer, shows the same, and a change made in one shows in the others. Another Rho UI shows the change at once when the session is on its screen or working there; otherwise when it next reads the machine's sessions, as it does when it connects and when a session's work starts or ends. Rho settles a session itself when the last of the pull requests linked to it merges, whether its agent watched it or not, unless you pinned it, it is still snoozed, or you restored it since the merge. A session with another linked pull request that hasn't merged stays where it is. A Rho too old to keep marks shows its sessions by age alone, and can't pin, snooze or settle them.

A session you haven't marked is active for a week after its last activity, whichever client started it, and settled from then on, so the sidebar doesn't fill with old history. That goes by the daemon's record of the session, so every Rho UI shows the same. A session with work under way always shows as active, and one you settled comes back when it has new activity. Restoring or unpinning a session, or a snooze that ends, keeps it active for a week from then.

The active list reads as an inbox. Under the pinned sessions, which stay on top whatever they are doing, come the sessions that need you, then the Done ones, then the idle ones, and last those working, waiting on their own background work, or watching a pull request. A session moves as its state changes: it sinks when you send it a prompt and rises when its turn ends.

A session whose agent watches a pull request isn't Done: Rho wakes it when the pull request changes, so on the active list it reads **Watching** until the watch ends. Watching doesn't keep a session active, though; you can still snooze or settle one.

Nor is a session whose turn ended while work it waits on runs on: a background task, a subagent, or a workflow run. It reads **Waiting** until that work ends, and any turn Rho starts to read its result is over; only then does it turn Done and notify. A process the agent started as a service, such as a dev server, doesn't count: the session can be Done while it runs. With a Rho older than 3.9, a session that isn't open here reads Done while its background processes run.

Rho keeps which sessions are Done, so every app connected to it shows the same: a session stays Done until you open it there or in any other of them, and a turn that ends while Rho UI is closed leaves its session Done too. With a Rho older than 3.14, no session turns Done. The session on screen turns Done too if its turn ends while Rho UI's window doesn't have the focus, until you come back to the window.

## Notifications

While Rho UI's window doesn't have the focus, a session that starts to need you (a question or an approval) or whose turn ends sends a desktop notification naming it. Sessions that do so within two seconds of each other share one notification. Clicking it opens the session; the ones that need you come first. Sessions on remote machines notify the same way. Nothing is sent while the window has the focus. **Settings → Notifications** turns them off, or keeps them to sessions that need you.

The window's title counts the sessions that need you or are Done, as `(2) Rho`, so a taskbar or window switcher shows it. On macOS the count also shows on the Dock icon, and the icon bounces once with each notification; on X11 the window is marked urgent until you focus it.

What the platform allows:

- **macOS** shows notifications only for the installed `Rho.app`, not a binary run from a terminal, and asks you to allow them the first time.
- **Linux** sends them to your desktop's notification server over D-Bus, on Wayland and X11 alike. Whether clicking one also raises the window is up to the compositor: on Wayland, GNOME and KDE may only mark Rho UI as wanting attention, but the session is open when you switch to it.

## A session's agents

The sessions a session starts with the `sessions` tool fold under it in the sidebar. One level deep: what an agent starts folds under the same top session. The fold opens by itself when you open one of them, and stays as you leave it until Rho UI quits. The subagents its `agent` tool runs aren't in the sidebar: the session's **Agents** tab lists them with the sessions it started.

In the parent's transcript, each has a card after the call that started it, the same for both kinds, and a subagent's result joins its card rather than arriving apart. The card shows the result's first paragraph; the whole of it is in the subagent's session, which is where find searches it. A session gets a card only from the call that started it, not from later calls that prompt or wait on it.

A subagent's result returns into its parent's turn, and its session belongs to the parent: it shows only in the parent's Agents tab, and goes when Rho no longer lists its run. A subagent that works keeps its parent's family active, and one that asks you something ranks the family as if the parent asked; the question counts in the window title and notifies as any session's does, and the parent's Agents tab has it under **Needs you**. A started session is kept, and lists on its own once its parent is gone. A started session runs as its runtime's own session agent, so Rho UI names its agent only when it is a Rho agent other than the default, such as a lead.

A question a started session asks in a turn its starter prompted goes to the starter: Rho gives it the question, and the starter answers it or asks you itself. So it doesn't count or notify as needing you, though you can still answer it in the session. Once the starter's turn ends without answering it, Rho passes it on: up to the session the starter reports to, as an orchestrator's lead, and otherwise to you, as when the starter is deleted. Once it is yours it needs you. Approvals, plan approvals and secrets always need you, and so does every question from a Rho that doesn't say which went to the starter.

Agents share one budget across every session on the daemon, whatever their project: `behavior.agent_concurrency` in Rho's config, and within it `RHO_CLAUDE_AGENT_CONCURRENCY` in the daemon's environment for Claude Code's runs. Past it, a started session's turn waits for a slot, as a subagent's run does. A Rho older than 3.10 refuses to start a session past its budget instead.

A family moves as one. It sits on its starter's shelf, and is active while any session in it is busy. Pin, snooze and settle the starter; it offers none of these, nor Delete, while any session in the family is busy. A session under it can only be settled on its own, while the family is active and the session isn't busy. While the family is active, a session in it that is settled or snoozed on its own leaves the fold for the **settled** line at the fold's end, where Restore brings it back, until it has new activity or its snooze ends. That covers one you settled, one Rho settled when its last linked pull request merged, and one quiet for a week. Search still finds it, and while it is open, from search or its starter's **Agents**, it shows in the fold. Moving the family leaves such a session's mark alone, though one settled on its own reads as settled with a settled family, which Restore brings back whole. Pinning a snoozed family brings it back as Restore does. Pinning a settled family, or new activity in its starter, brings back only the starter, since Rho UI can't tell the sessions settled with the family from those Rho settled when their pull requests merged.

The project and machine filter applies to each session on its own. A starter outside the filter, or one a search doesn't match, still shows, with its fold held open, when sessions under it do. The counts in the filter go by family: a session and the sessions under it count once, on any shelf.

A session whose starter isn't listed, because it was deleted or is a fork, shows on its own. A machine whose Rho is older than Rho UI lists the sessions it started unfolded, since its daemon doesn't say which session started which, and before Rho 3.10 lists no subagents.

## Claude Code and Antigravity

A session can run on Claude Code or Antigravity instead of Rho's own loop. The model picker lists each runtime's models under its name: pick one of Claude Code's in a new session and the session opens on Claude Code. It runs Rho's prompt and tools there, and Claude Code signs itself in. A runtime this machine can't run is greyed out, with why. Antigravity's models are the ones it offered the last time Rho opened a session on it, so they can be out of date, and before its first session it offers only its default. Refreshing the model lists asks it again.

- **The runtime is fixed once the session opens.** An open session's picker lists only its own runtime's models. To use another, start a new session.
- **Claude Code keeps the conversation.** Rho can't rewind, fork, side-chat or compact it. It takes text only, with no attachments, and reaches only the directories it opened with. Those controls stay greyed out, each saying why, as do Rho's hooks and its Context and History surfaces. Reasoning and fast mode aren't offered: the runtime sets them itself. A message sent while a turn runs waits for the turn to end.
- **Its copy of the conversation can go.** Claude Code keeps it on the machine the session ran on. Once it is gone, cleaned up or on another machine, the session takes no more turns: its transcript stays to read, and **Start fresh** opens a new session on the same runtime, where **New session** would start one. Its sidebar row reads Can't restore while Rho UI has it open.
- **It needs a newer Rho.** A machine whose Rho doesn't list runtimes shows Rho's models alone, as before.
- **Local daemons find programs on your login shell's `PATH`**, even when Rho UI opens from the Dock or an app menu.

## Leads

A lead is a session that runs as Rho's `lead` agent: it takes a goal to merged pull requests by starting one session per pull request, answering their questions when its brief settles them, and watching the pull requests. It writes no code itself, and it asks you before it merges unless its brief says it may. It needs a Rho that has the `lead` agent.

- **A folder of its own.** A lead works in `~/.rho/leads/<name>/` on its machine (under `$RHO_HOME` if you set one), named from its first message, with `-2`, `-3`… when that name is taken.
- **The brief is yours too.** The lead keeps what it knows between turns in `brief.md` in that folder: the goal, where it may work, what it may decide without you, its pull requests and its decisions. The lead updates it whenever something in it changes, and reads it when it starts and again after Rho compacts its context, not every turn. So to change the brief, tell the lead: an edit you make by hand reaches it only at its next reread.
- **Named by its projects.** A lead's folder is in no project: the title bar and its sidebar row name the projects you picked for it instead, and the project filter shows it when any of them is chosen. A lead with no projects names none, and the project filter never hides it.
- **Its projects are where it may work.** The projects you check for a lead are the directories its tools reach, and Rho lists them to it. Check them in its draft's project list: the lead gets them as its first message starts it, so its first turn knows them. After that, add more from the lead's title bar, as any session's directories.
- **One machine for the lead and its projects.** A lead runs on the machine its draft's list chooses, and reaches only projects on that machine. Choosing another machine moves each project you checked to its checkout there. A project that machine lacks stays checked in amber, but the lead doesn't get it unless you clone it there first; switching back brings it back.
- **Its workstreams, not its workers.** An active lead's card lists the sessions it started itself: orchestrators, which each start a worker per pull request, and workers it started on its own. Its workers show only in the panel. A workstream counts as done while Rho or you mark it Done: Rho marks a worker once its last pull request merges, and, from the Rho release after 3.12, an orchestrator once it reports done with none of its pull requests unmerged; a later report clears the mark. With an older Rho, an orchestrator stays until you mark it. A question anywhere under the lead that waits on you shows on its card; one Rho gives a session to answer (see above) doesn't. The lead reads its sessions' results itself, so nothing they do moves the lead in the list but a question that waits on you, and a lead doesn't sink while it works: only its own turns move it up.
- **Agents and Brief in its panel.** A lead's **Agents** lists its whole tree, its workers too. Brief shows `brief.md` as it was at the end of the lead's last turn, or when you last came back to the lead, and can't be edited there.
- **Folded leads stay folded.** Unlike a session's fold, the Leads header's fold lasts across restarts, on this computer only: Rho doesn't keep it, so other Rho UIs don't share it. Folded, the sidebar still shows the card of the lead you have open.

## Projects

Every folder in a machine's clone folder (`$RHO_HOME/projects` unless you set one in **Settings → Machines**) is a project, found again each time you start a new session. Since the folder puts it on the list, removing it from the list does nothing: move or delete the folder instead. Hidden folders are skipped.

Add the folders you work in elsewhere yourself, with **Add project…**, which browses the machine the session runs on in Rho UI's own folder chooser, the same on every machine and in a browser. Hidden folders show only once you type a name starting with `.`. Or type a path in the project search to browse there, or paste a git URL to clone it into the machine's clone folder.

The title bar's link to a project's repository page leaves out any credentials in its remote's URL.

A project is a repository rather than one checkout of it. Adding a linked worktree or a subfolder adds the repository it belongs to. With several machines, checkouts of the same repository count as one project, matched by repository name, so a project missing from one machine offers to clone it there.

A project's badge shows its own icon instead of its initials when its main checkout has one where [T3 Code](https://github.com/pingdotgg/t3code) looks: the first of `favicon.{svg,ico,png}`, `public/favicon.{svg,ico,png}`, `app/favicon.{ico,png}`, `app/icon.{svg,png,ico}`, `src/favicon.{ico,svg}`, `src/app/favicon.ico`, `src/app/icon.{svg,png}`, `assets/icon.{svg,png}`, `assets/logo.{svg,png}`, `.idea/icon.svg` and `web/favicon.png`. Files over 4 MiB, PNGs or ICOs over 4096 px a side, and SVGs whose embedded images add up to more than 4096×4096 px keep the initials and say why on hover. An SVG draws only images embedded in it as PNG, JPEG, GIF or WebP, never a file or URL it names. A changed or deleted icon shows within 30 seconds.

### No project

For a quick question or throwaway work, pick **No project** instead. The session gets a folder of its own, `~/.rho/scratch/<name>/` on its machine (under `$RHO_HOME` if you set one), named from its first message like a lead's, and works there in place, never in a worktree. Like a lead's folder, it is in no project: nothing names it as one, the project filter never hides the session, and a new session started from it opens in a project. No project is never the default, and Rho UI doesn't remove these folders.

### Sessions in several projects

A session names every project it works in, in its title bar and on its sidebar row, with their badges stacked: a lead the projects you picked for it, and a plain session its own project, then those of its added directories that are among your projects (other directories don't count). The project filter shows such a session when any of its projects is chosen, and the search finds it by any of their names. A subagent's session shows the projects of the session it runs under.

## Worktrees

In a git project you can start a session in a **New worktree** instead of the project's checkout, so parallel sessions in one repository never write the same files.

- Nothing is created until the first message goes, so trying the option leaves nothing behind.
- The daemon adds the worktree on a new `rho/…` branch from `HEAD`.
- The daemon removes it once it is clean and merged, keeping the branch. **Settings → Worktrees** and `rho worktrees prune` remove the ones that can go now.

## Commands, skills and agents

Type `/` at the start of a message or `$` anywhere to complete the session's commands and skills: Rho's own commands, prompt templates, MCP prompts, workflows and agents. Commands that Rho's terminal UI runs itself, such as `/model`, aren't offered: use the composer's footer instead. `/side` and `/btw` still work: they start a [side chat](./panel#side-chat).

To run a new session as one of the workspace's agents, start its first message with `/agent:<name>` and the task.

An MCP prompt runs as `/mcp:<server>:<name>`, followed by its arguments: everything after the command for a prompt of one argument, else `name=value` words. When its server suggests values for an argument, the menu offers them as you type it. <kbd>Tab</kbd> takes a suggestion, and <kbd>Enter</kbd> takes one only once you've moved the highlight, so a value you typed yourself sends as it is.

## Attachments

What the model gets depends on the file:

| File | Sent as |
| --- | --- |
| PNG, JPEG, GIF or WebP image | An image the model sees |
| Text file up to 200,000 characters | Its whole text |
| Anything else: a PDF, a binary, a longer text file | Its path, for the agent to read with its own tools |

Type `@` to attach a resource one of the session's MCP servers offers, such as a document or a database row. The menu matches what you type against each resource's URI and name. Rho UI reads the resource when you pick it, and the message can't be sent until the read is done. The model gets the resource's text under its URI, or a lone image as an image. Text beyond 200 KiB is cut off and says so, and binary parts are described rather than sent. A resource template, such as `docs://users/{id}`, is written into the message as text for you to fill in. Resources are offered only in an open session, not in a draft.

One message carries at most 16 MiB of attachments, as the daemon reads a message as one line of up to 16 MiB. With Rho 3.10 or older, a message with attachments can't steer a running turn, so it waits and goes as the next prompt. A session on a remote machine can't take files that would go by path, since the path is on this machine.

## Things to know

- **Settings changes wait for the turn.** A model or permission change made while a turn runs applies when it ends.
- **The model picker's groups keep your order everywhere.** The folded groups, and the order you drag Rho's providers into, are the same in every session and on every machine. Once you have moved a provider, the groups stop following Rho's favorites, which otherwise put a favorite's provider first; a provider Rho UI hasn't seen yet goes after the ones you placed.
- **Child sessions have their own mode, runtime and model.** The sessions a session starts through Rho's `sessions` tool, its child sessions, open in the permission mode, and on the runtime and model, you choose for them under **Child Sessions** in its settings panel, apart from its own; with none chosen, in Rho's config's mode, on Rho's own loop and its config's model. A start that names its own runtime, agent or model keeps it. A Rho too old to start them on Claude Code or Antigravity offers Rho's models alone, and one of those runtimes this machine can't run isn't offered: a saved choice of it says why, as each start fails. A choice made while a turn runs applies to the child sessions started after that turn ends: the ones the turn starts meanwhile open with the choice as it was. Each child session passes the choice on to its own child sessions, and an agent that names its own model keeps that model. The choice is saved with the session.
- **Drafts last for this run.** A draft you leave with something typed waits in the sidebar until Rho UI quits.
- **Sessions you leave are let go.** Once a session you left has nothing under way, Rho UI stops following it, so the daemon can unload it and Rho's terminal UI can open it. Switching back shows it as you left it, scroll position and typed text included, while Rho UI catches up with the daemon; you can send once it has. A `ui` panel above where you were is rebuilt, which can move the scroll.
- **A failing MCP server shows by the context ring.** When one of the session's MCP servers needs a key, fails to start, times out, has an invalid config, or is still connecting, a plug mark shows next to the context ring, and its list gives each server's error. Rho UI checks again while servers start and after each turn.
- **A server's key is stored on its machine.** A server that reads a key from Rho's credential store (`env_from_secret`, `headers_from_secret`) waits until one is stored, and the mark's list asks for it, saying whether it goes to the server as an environment variable or an HTTP header. Saving stores it in the credential store of the machine the session runs on, never in Rho UI, and reloads the session's servers so the server starts with it. Rho reloads only between turns, so saving waits while one runs. A key stored there serves every session on that machine once its servers reload.
- **Reload servers applies config and keys without a restart.** It picks up changes to `config.toml`, and keys stored elsewhere, such as with `rho mcp secret set`. Servers that would start the same way keep running; changed ones restart.
- **Extra directories are saved with the session.** Directories added from the title bar's folder button, a lead's projects among them, reach the model from its next turn on.
