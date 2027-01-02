---
title: Updating Rho
---

Rho UI checks each machine for a newer Rho when it connects, at most once an hour, because GitHub allows 60 unauthenticated requests an hour. Opening **Updates** checks right away. **Updates**, in the sidebar and in **Settings → General → About**, updates Rho on each machine you leave checked, the way it was installed.

- **The daemon runs the update when it can,** on this computer, over ssh and [in a browser](./browser) alike. Otherwise Rho UI runs `rho update` there, which shows no progress.
- **Over a bridge, the daemon updates itself.** **Update** on the machine's **Rho** row in **Settings → Machines** runs it. A bridge machine whose Rho is too old for that (see [Older Rho versions](./versions-older)) needs `rho update` in a terminal there once, and so does one too old for Rho UI [in a browser](./browser). If the daemon doesn't come back, run `rho daemon start` there, or restart its bridge if an [older Rho](./versions) set it up.
- **Some installs need a terminal.** When the update needs one, as pacman's `sudo` does, Rho UI shows the command to copy instead. It does the same for a Cargo or mise install on Windows.
- **Scoop installs** on this computer update without a terminal while no Rho program runs from Scoop's folder, such as `rho` in a terminal or the bridge (`rho daemon serve --http`). Scoop skips an app while one does, so Rho UI shows the command until they're closed. A global Scoop install (`scoop install -g`) always needs an administrator's terminal.
- **Running turns finish first.** After an update, the daemon keeps running the old Rho until nothing would be cut short, and Rho UI connects again by itself once it restarts. **Restart now** in its row doesn't wait.
- **GitHub can refuse the check.** Everyone behind one address, such as a company network, shares its 60 requests an hour. An update by Rho's install script would fail too. A Cargo, Homebrew or mise install may still update with `rho update` in a terminal.
- **The 4.0 beta** is a choice per machine: see [Stable and the 4.0 beta](./releases).
- **A Rho too old for `rho update --check`** gets no offer: update it once by hand.

[Rho versions](./versions) lists which Rho added what.
