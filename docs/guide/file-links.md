---
title: File links
---

A path in a message or a tool call links to its file when it's a file inside the session's folder or one of its added directories, such as a lead's projects, checked on the session's machine. Other paths, folders, and anything in a code block stay plain text. A link opens the file in Files.

- **A relative path** is looked up in the session's folder first, then in each added directory in the order they were added, and links to the first file it finds.
- **A reply's paths are checked once it's finished**, so they turn into links a moment after it ends.
- **`path:42`** opens at line 42.

## Opening in another app

The right-click menu of a file link, or of a file in Files or Changes, also opens the file in this machine's app for its kind. A remote session's file opens as a copy, read whole from its machine into Rho UI's cache (see [Where things are kept](./files)). In a [browser](./browser), the menu downloads the file instead, up to 240 MiB.

- **The copy is read-only**, since an edit to it would never reach the machine.
- **Opening the same file again replaces it**, and Rho UI deletes a copy a day after it was made.
