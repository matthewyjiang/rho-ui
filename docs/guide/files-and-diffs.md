---
title: Files and changes
---

Files and Changes read the session's folder on its machine when a turn ends and when you refresh them, not while the agent works. In a git repository they show what git sees: tracked files, and untracked files `.gitignore` doesn't exclude. Changes compares against `HEAD`, staged or not.

- **Files won't open a file over 2 MiB** or a binary one, and lists at most 8 MiB of paths.
- **Changes shows at most 8 MiB of changes.**
- **Files lists only the session's folder.** A file in an added directory, or one `.gitignore` excludes, still opens from a [file link](./file-links), but the tree has no row for it.
- **A side chat's turns don't refresh them.** The session's turns do.
