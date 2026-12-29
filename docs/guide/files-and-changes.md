---
title: Files and changes
---

Files and Changes read the session's folder on its machine when a turn ends, when a lost connection comes back and when you refresh them, not while the agent works. In a git repository they show what git sees: tracked files, and untracked files `.gitignore` doesn't exclude. Changes compares against `HEAD`, staged or not.

- **You can edit any UTF-8 text file Files shows whole.** Unsaved text belongs to the file, not the tab: it stays when you close the file, switch sessions, lose the connection or quit. A page keeps up to about 3 MB of it, over a reload or a crash but not once you close the tab.
- **An agent can change a file while you edit it.** Your text stays, and a save asks which version to keep. If you have no unsaved text, the new version shows, and undo brings the old one back. An agent that never read the file, or that changes it with a shell command, can still replace what you saved.
- **A save keeps** the file's permissions, line endings and byte order mark, and writes through a symlink. It breaks hard links.
- **Files previews text up to 2 MiB** and lists at most 8 MiB of paths. Markdown renders by default, but a link to a line opens the source.
- **Images and PDFs** can be up to 32 MiB. PNG, JPEG, GIF and WebP images are limited to 4096 px a side and 64 MiB decoded across all frames. PDF previews show the first page only, time out after 15 seconds, and require Poppler's `pdftocairo` on the computer running the desktop app, even for remote sessions.
- **In a [browser](./browser)**, PDFs don't show, but you can download them. Text over about 100 KB shows its first part until you choose **Show all**; over about 260 KB, all of it shows without wrapping, colors or rendered Markdown.
- **Changes shows at most 8 MiB of changes.**
- **A folder outside any repository** shows the changes of the repositories in it, grouped, up to two folders down. Hidden folders and symlinks are passed over. All of them share the 8 MiB, in order of name.
- **Files lists only the session's folder.** A file in an added directory, or one `.gitignore` excludes, still opens from a [file link](./file-links), but the tree has no row for it, unless it holds unsaved text.
- **A side chat's turns don't refresh them.** The session's turns do.

## Add to prompt

Lines you select in Files or Changes go in the message with their path and line numbers. The composer offers to add them.

- **Lines a change removed** are marked as removed, since the agent can't find them in the file. Unsaved text is marked as unsaved.
- **Over 64 KB**, only the path and line numbers go in, and the agent reads the rest from the file. Removed and unsaved lines always go in whole.
