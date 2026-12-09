---
title: No project
---

For a quick question or throwaway work, pick **No project**. The session gets a folder of its own, `~/.rho/scratch/<name>/` on its machine (under `$RHO_HOME` if you set one), named from its first message.

- It works in that folder in place, never in a worktree.
- It belongs to no project. The project filter never hides it, and a new session started from it opens in a project.
- No project is never the default.
- Rho UI doesn't remove these folders.
