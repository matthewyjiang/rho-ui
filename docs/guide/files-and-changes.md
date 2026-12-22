---
title: Files and changes
---

Files and Changes read the session's folder on its machine when a turn ends, when a lost connection comes back and when you refresh them, not while the agent works. In a git repository they show what git sees: tracked files, and untracked files `.gitignore` doesn't exclude. Changes compares against `HEAD`, staged or not.

- **Files previews text up to 2 MiB** and lists at most 8 MiB of paths. Markdown renders by default, but a link to a line opens the source.
- **Images and PDFs** can be up to 32 MiB. PNG, JPEG, GIF and WebP images are limited to 4096 px a side and 64 MiB decoded across all frames. PDF previews show the first page only, time out after 15 seconds, and require Poppler's `pdftocairo` on the computer running the desktop app, even for remote sessions.
- **In a [browser](./browser)**, PDFs and videos don't show, but you can download them. Text over about 100 KB shows its first part until you choose **Show all**; over about 260 KB, all of it shows without wrapping, colors or rendered Markdown.
- **Changes shows at most 8 MiB of changes.**
- **Files lists only the session's folder.** A file in an added directory, or one `.gitignore` excludes, still opens from a [file link](./file-links), but the tree has no row for it.
- **A side chat's turns don't refresh them.** The session's turns do.
