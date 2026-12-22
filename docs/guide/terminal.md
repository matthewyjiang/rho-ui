---
title: Terminal
---

A session's terminal runs your login shell in the session's folder, on the session's machine. That machine's Rho daemon starts it, over the same connection as its sessions: this machine's socket, ssh or the machine's bridge.

- **It lives as long as its connection.** A session's shells keep running while you look at another session, until Rho UI quits. Restarting or updating that machine's daemon, this machine's included, ends its terminals, and so does a link that stalls long enough for Rho UI to reconnect. A terminal's last screen stays to read and copy until **Restart** opens a new one.
- **At most 10 run at once on a machine**, counting every session's there, so they leave room on its connection for reading files and diffs. Close one to open another.
- **Closing one ends what runs in it.** Rho UI asks first while a program other than a shell is in front. It can't tell for a script run as `bash build.sh`, a job in the background, or a machine on Windows or with Rho before 3.12: those close without asking.
- **Its environment** is the one the machine's sessions get from Rho UI: on this machine, Rho UI's own with your login shell's `PATH` folders first, and elsewhere the login one there. It adds `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=rho-ui`, `TERM_PROGRAM_VERSION`, and this machine's `LANG` and `LC_*`. The terminal answers XTVERSION (`CSI > q`) with `rho-ui` and its version, which a program over ssh from the shell can ask too.
- **Its keys are Ghostty's** (see [Terminal shortcuts](./terminal-keys)). It takes <kbd>Tab</kbd> for the shell, and off macOS also <kbd>Ctrl</kbd>+<kbd>B</kbd>, <kbd>Ctrl</kbd>+<kbd>N</kbd> and <kbd>Ctrl</kbd>+<kbd>C</kbd>.
- **A program that takes the mouse**, such as vim or htop, gets your clicks. Hold <kbd>Shift</kbd> to select, paste or open a link anyway.
- **Nerd Font icons draw in any code font.** Rho UI bundles JetBrains Mono Nerd Font Mono for the icons your font lacks. In a browser the icons come from the code font alone, which by default is a Nerd Font.
