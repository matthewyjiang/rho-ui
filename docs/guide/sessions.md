---
title: How sessions run
---

Sessions belong to the Rho daemon on their machine, not to Rho UI.

<!-- Old section anchors of this page, here and in the list below, kept so old links land near what they meant: keep them. -->
<a id="things-to-know"></a>

- **Sessions outlive the window.** Close Rho UI mid-turn and the turn carries on. The daemon keeps running too: stop it with `rho daemon stop`, or from [Settings → General → About](./daemon).
- **Every client sees the same sessions.** The sidebar lists every saved session on every machine you've added, whichever client started it, and shows when one is working or waiting on you, even if Rho's terminal UI started the turn. A session you start in Rho UI shows up in Rho's terminal UI too.
- **Sessions you leave are let go.** Once a session you left has nothing under way, Rho UI stops following it, so the daemon can unload it and Rho's terminal UI can open it. Switching back shows it as you left it, scroll position and typed text included, while Rho UI catches up with the daemon. You can send once it has. A `ui` panel above where you were is rebuilt, which can move the scroll.
- **What you haven't sent is kept.** Drafts, and what you typed in a session or entered in its [forms](./replies), come back after the desktop app quits, updates or crashes, though a crash can lose the last second. They stay on this computer, unencrypted, until you send or clear them, or delete their session. If their machine is [removed elsewhere](./machines#removed-elsewhere), they last only until Rho UI closes. Discarding a draft can be undone for a few seconds, and calls off a message in it still waiting to send. Passwords and side chats aren't kept.
- **In a browser, each tab keeps its own.** Text and form input you haven't sent there, except passwords and side chats, comes back after a reload or an update of Rho UI. Closing the tab loses it, and the browser doesn't ask first for unsent text alone. Other tabs and the desktop app don't show it. It stays on the device the browser runs on.
- **The right panel’s tab returns** with the last session after a restart or reload, except terminals and side chats. Nothing returns there after a crash, hang or discarded page.

## Conversation exports

**⋯ → Export conversation** saves the active branch on your computer, even when the session runs on another machine. It includes only what Rho has saved so far. On desktop, choose a new filename: Rho UI won't replace an existing file. In a browser, the file goes where its downloads go, up to 240 MiB. If the session disconnects, reopen the export after it reconnects.

The default HTML file includes messages and embedded images. Markdown and JSON are also available. A full transcript adds timestamps, tool calls and diffs. Check those for private information before sharing.

## More about sessions

- <a id="pinned-snoozed-and-settled" href="./session-list">Active, snoozed and settled</a>
- <a href="./session-status">Done, Failed, Waiting and Watching</a>
- <a id="notifications" href="./notifications">Notifications</a>
- <a id="projects" href="./projects">Projects</a><a id="sessions-in-several-projects"></a>
- <a id="no-project" href="./no-project">No project</a>
- <a id="worktrees" href="./worktrees">Worktrees</a>
- <a id="attachments" href="./attachments">Attachments</a>
- <a id="commands-skills-and-agents" href="./commands">Commands and skills</a>
- <a id="claude-code-and-antigravity" href="./runtimes">Claude Code, Antigravity and previews</a>
- <a href="./switching-models">Switching models</a>
- <a id="a-session-s-agents" href="./child-sessions">Child sessions and subagents</a><a id="sessions-a-session-starts"></a>
- <a id="leads" href="./leads">Leads</a>
- <a id="private-bots" href="./bots">Bots</a>
