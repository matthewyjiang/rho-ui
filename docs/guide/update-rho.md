---
title: Updating Rho
---

Rho UI checks each machine for a newer Rho when it connects, at most once an hour, because GitHub allows 60 unauthenticated requests an hour. **Updates**, in the sidebar and in **Settings → About**, updates Rho on each machine you leave checked, the way it was installed.

- **The daemon runs the update when it can.** Otherwise, as with no daemon running, Rho UI runs `rho update`, on this computer or over ssh. On a machine reached over its bridge, **Update** on the machine's **Rho** row in **Settings → Machines** has the daemon update itself. If the daemon doesn't come back, as when the bridge's service stopped, restart the bridge there.
- **Some installs need a terminal.** When the update needs one, as pacman's `sudo` does, Rho UI shows the command to copy instead. So it does for a Cargo or mise install on Windows.
- **Scoop installs** on this computer update without a terminal while no Rho program runs from Scoop's folder, such as `rho` in a terminal or the bridge (`rho daemon serve --http`). Scoop skips an app while one does, so Rho UI shows the command until they're closed. A global Scoop install (`scoop install -g`) always needs an administrator's terminal.
- **Running turns finish first.** After an update, the daemon keeps running the old Rho until nothing would be cut short, and Rho UI connects again by itself once it restarts. **Restart now** in its row doesn't wait.
- **A Rho too old for `rho update --check`** gets no offer: update it once by hand.

[Rho versions](./versions) lists which Rho added what.
