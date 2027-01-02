---
title: The daemon
---

**Settings → General → About** shows each machine's daemon, with **Restart…** and **Stop…**.

- **Restart cuts running turns short.** They carry on afterwards, but background processes stop.
- **Stop sticks, unless Rho's service is on.** Rho UI won't start that daemon again by itself until you press **Start** or Rho UI restarts. On a machine where you set up a bridge, paired a device or linked another machine, Rho's service starts it again within a minute, and Rho UI reconnects then: run `rho daemon service off` there first.
- **Both disconnect every other client** of that daemon, such as Rho's terminal UI or another Rho UI. Before you confirm, they say how many.
- **A daemon too old for Rho UI** refuses to connect. **Updates** offers to update Rho there, or to restart the daemon into the newer Rho installed there. If Rho there is on Stable and Rho UI is on the beta, it offers to [switch Rho to the beta](./releases). Restarting a busy remote daemon needs a Rho installed there that is new enough for it (see [Older Rho versions](./versions-older)); otherwise Rho UI can only show Rho's message with **Reconnect**.
- **A daemon newer than Rho UI** refuses to connect too, and **Updates** says to update Rho UI.
- **A newer Rho 4 needs nothing from you.** Rho UI works with every later Rho 4, and leaves out only what it doesn't know yet. If it ever can't read something, the error there says to update Rho UI. During the 4.0 beta, a newer beta may require both sides to update together (its release notes will say so).
- **An older Rho 4 than Rho UI needs** still connects, but some things won't work there. **Updates** lists it once an update is out, or with **Restart…** when a new enough Rho is installed and the daemon still runs the old one. Rho 3 and 4.0.0-beta.1 don't connect.
- **A development build** of Rho or Rho UI, such as one built from source, may have the same version and still differ, so some requests may fail. The sidebar warns until you close the warning or turn off **Warn about development builds** under **General → About**.
