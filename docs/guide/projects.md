---
title: Projects
---

Every folder in a machine's clone folder is a project. The clone folder is `$RHO_HOME/projects` unless you set another in **Settings → Machines**. Rho UI looks again each time you start a new session, and skips hidden folders. Since the folder puts a project on the list, removing it from the list does nothing: move or delete the folder instead.

Cloning uses the selected machine's Git credentials. `owner/repo` and `github.com/owner/repo` mean GitHub over HTTPS. Hidden folders appear only when you type a name starting with `.`.

Switching a draft to a machine without the project clones it there first. A message sent during the switch waits for the checkout. If cloning fails, the message stays unsent.

Adding a project from **New → Project** or **Add a project…** in the command palette opens a new session draft in that folder. If you close the window while cloning, the clone continues without opening a draft. Only **Cancel** stops it.

- **A project is a repository**, not one checkout of it. Adding a linked worktree or a subfolder adds the repository it belongs to. With several machines, checkouts of the same repository count as one project, matched by repository name, so a project missing from one machine offers to clone it there.
- **A project's badge shows its own icon** when its main checkout has one where [T3 Code](https://github.com/pingdotgg/t3code) looks, such as `favicon.svg` or `public/favicon.png`. An SVG draws only images embedded in it as PNG, JPEG or GIF, never a file or URL it names; one with a WebP in it shows initials. A changed or deleted icon shows within 30 seconds.
- **New session lists every machine's projects.** Picking one this machine lacks starts the session on a machine that has it. With the sidebar filtered to one project, a new session starts there without asking.
- **The repository link leaves out credentials** that a remote's URL holds.
- **A session can be in several projects.** Check more than one in the project window to start a new session in all of them: it works in the first checked and reaches the others as added directories, so they must all be on one machine. Moving its draft to another machine keeps only those it has checkouts of there. A session names its own project, then those of its added directories that are among your projects. A lead names the projects you picked for it. The project filter shows such a session when any of its projects is chosen, and **Filter sessions** finds it by any of their names. A subagent's session shows the projects of the session it runs under.
- **Extra folders…** in a session's **⋯** menu adds projects or any other folder, and takes them out again. They are saved with the session, and a change made during a turn applies once it ends.

For a session that belongs to no project, see [No project](./no-project).
