---
title: Projects
---

Every folder in a machine's clone folder is a project. The clone folder is `$RHO_HOME/projects` unless you set another in **Settings → Machines**. Rho UI looks again each time you start a new session, and skips hidden folders. Since the folder puts a project on the list, removing it from the list does nothing: move or delete the folder instead.

Choose **Add a project…** in the project list or the command palette, then pick a machine. The command palette works even when a filter skips the list. **Choose folder…** opens a folder on that machine. Hidden folders show only once you type a name starting with `.`. A Git link clones on that machine, using its credentials. `owner/repo` and `github.com/owner/repo` mean GitHub over HTTPS.

Switching a draft to a machine without the project clones it there first. You can also choose **Clone here** next to a project on another machine. If you send a message during the switch, it waits for the checkout. If cloning fails, the message stays unsent.

**Cancel** stops the clone. Closing the window leaves it running. Click its progress in the sidebar to reopen the window.

- **A project is a repository**, not one checkout of it. Adding a linked worktree or a subfolder adds the repository it belongs to. With several machines, checkouts of the same repository count as one project, matched by repository name, so a project missing from one machine offers to clone it there.
- **A project's badge shows its own icon** when its main checkout has one where [T3 Code](https://github.com/pingdotgg/t3code) looks, such as `favicon.svg` or `public/favicon.png`. An SVG draws only images embedded in it as PNG, JPEG or GIF, never a file or URL it names; one with a WebP in it shows initials. A changed or deleted icon shows within 30 seconds.
- **New session lists every machine's projects.** Picking one this machine lacks starts the session on a machine that has it. With the sidebar filtered to one project, a new session starts there without asking.
- **The repository link leaves out credentials** that a remote's URL holds.
- **A session can be in several projects.** Check more than one in the project window to start a new session in all of them: it works in the first checked and reaches the others as added directories, so they must all be on one machine. Moving its draft to another machine keeps only those it has checkouts of there. A session names its own project, then those of its added directories that are among your projects. A lead names the projects you picked for it. The project filter shows such a session when any of its projects is chosen, and **Filter sessions** finds it by any of their names. A subagent's session shows the projects of the session it runs under.
- **Added directories are saved with the session**, and reach the model from its next turn on.

For a session that belongs to no project, see [No project](./no-project).
