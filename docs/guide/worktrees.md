---
title: Worktrees
---

In a git project you can start a session in a **New worktree** instead of the project's checkout, so parallel sessions in one repository never write the same files.

- Nothing is created until the first message goes, so trying the option leaves nothing behind.
- The daemon adds the worktree on a new `rho/…` branch from `HEAD`.
- The daemon removes it once it is clean and merged, and keeps the branch.
- **Settings → Worktrees** and `rho worktrees prune` remove the worktrees Rho added that can go now: those that are clean, merged into their checkout's current `HEAD`, and whose session is idle. Branches are kept either way.
