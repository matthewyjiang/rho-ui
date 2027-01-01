---
title: Worktrees
---

In a git project you can start a session in a **New worktree** instead of the project's checkout, so parallel sessions in one repository never write the same files.

- Nothing is created until the first message goes, so trying the option leaves nothing behind.
- The daemon adds the worktree on a new `rho/…` branch from `HEAD`.
- The daemon removes it once it is clean and merged, and keeps the branch.
- **Settings → Git → Worktrees** and `rho worktrees prune` remove the worktrees Rho added that can go now: those that are clean, merged into their checkout's current `HEAD`, and whose session is idle. Branches are kept either way.

## Deleting a worktree

**Settings → Git → Worktrees** also deletes a worktree that isn't clean or merged, after showing what that loses.

- Uncommitted changes and untracked files are gone for good, and so are the files git ignores, such as build output and `.env` files. The counts leave out the ignored ones.
- The branch stays, with its commits. A detached worktree has no branch, so commits that no other branch or tag has go with it.
- Opening its session again adds the worktree back from its branch, without what was lost.
- A worktree that a session or another program is using can't be deleted. Neither can one locked with `git worktree lock`, or one with another repository or a submodule in it, whose commits the counts couldn't show. Finish or abort a merge, rebase, cherry-pick, revert or bisect first: it may hold work that is nowhere else.
- If a worktree changes while you decide, it stays, and Rho UI asks again with the new counts.

**Leftover folders** are in Rho's worktree directory but are no longer git worktrees.
