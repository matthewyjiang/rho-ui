---
title: Updating Rho
---

Rho UI checks each machine for a newer Rho when it connects, at most once an hour, because GitHub allows 60 unauthenticated requests an hour. A daemon that updates itself looks for a newer Rho from its own machine. **Updates**, in the sidebar and in **Settings → About**, updates Rho on each machine you leave checked, the way it was installed.

- **On this computer, the daemon runs the update when it can.** Otherwise, and always over ssh, Rho UI runs `rho update`.
- **Over a bridge, the daemon updates itself.** **Update** on the machine's **Rho** row in **Settings → Machines** runs it. A bridge machine whose Rho is too old for that (see [Rho versions](./versions)) needs `rho update` in a terminal there once. If the daemon doesn't come back, as when the bridge's service stopped, restart the bridge there.
- **Some installs need a terminal.** When the update needs one, as pacman's `sudo` does, Rho UI shows the command to copy instead. It does the same for a Cargo or mise install on Windows.
- **Scoop installs** on this computer update without a terminal while no Rho program runs from Scoop's folder, such as `rho` in a terminal or the bridge (`rho daemon serve --http`). Scoop skips an app while one does, so Rho UI shows the command until they're closed. A global Scoop install (`scoop install -g`) always needs an administrator's terminal.
- **Running turns finish first.** After an update, the daemon keeps running the old Rho until nothing would be cut short, and Rho UI connects again by itself once it restarts. **Restart now** in its row doesn't wait.
- **A Rho too old for `rho update --check`** gets no offer: update it once by hand.

[Rho versions](./versions) lists which Rho added what.
