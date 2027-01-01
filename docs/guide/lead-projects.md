---
title: A lead's projects
---

A lead's folder is in no project. The projects you pick for it are where it may work: they are the directories its tools reach, and Rho lists them to it.

- **Pick them before the first message.** Check them in the project window, which **New → Lead** opens. The lead gets them as its first message starts it, so its first turn knows them. After that, add more as you would any session's directories.
- **They name the lead.** The title bar and the lead's sidebar row name its projects, and the project filter shows it when any of them is chosen. A lead with no projects names none, and the project filter never hides it.
- **Each is on its own branch.** In the title bar's project card, **Worktree** stands for a git worktree's folder, except one inside the project's own folder, which shows its path. For a session in a folder that only holds repositories, the card names those too.
- **One machine for the lead and its projects.** A lead runs on the machine chosen in its draft, and reaches only projects on that machine. Choosing another machine moves each project you checked to its checkout there. A project that machine lacks stays checked in amber, but the lead doesn't get it unless you clone it there first. Switching back brings it back.
