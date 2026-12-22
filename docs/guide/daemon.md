---
title: The daemon
---

**Settings → About** shows each machine's daemon, with **Restart…** and **Stop…**.

- **Restart cuts running turns short.** They carry on afterwards, but background processes stop.
- **Stop sticks.** Rho UI won't start that daemon again by itself until you press **Start** or Rho UI restarts.
- **Both disconnect every other client** of that daemon, such as Rho's terminal UI or another Rho UI. Before you confirm, they say how many.
- **A daemon too old for Rho UI** refuses to connect. **Updates** offers to update Rho there, or to restart the daemon into the newer Rho installed there. Restarting a busy remote daemon needs a Rho installed there that is new enough for it (see [Older Rho versions](./versions-older)); otherwise Rho UI can only show Rho's message with **Reconnect**.
- **A daemon newer than Rho UI** refuses to connect too, and **Updates** says to update Rho UI.
- **A daemon of another build**, such as one built from source, speaks the same protocol, but some requests may fail. The sidebar warns until you close the warning or turn off **Warn about other builds** in About.
