---
title: Updating Rho UI
---

A release build checks GitHub for a newer release on startup, every hour, and whenever you open **Updates** (from the sidebar or **Settings → General → About**). The dialog lists Rho UI alongside each machine's Rho. Updating runs that release's install script over the running Rho UI, in the folder it's in, so it needs `curl` on Linux and macOS. Running the install script again updates Rho UI too.

- **Rho UI and Rho update together.** Rho UI installs everything you leave checked. Each machine's Rho restarts into its update once nothing would be cut short, and Rho UI restarts into its own last, 5 seconds after every install ends.
- **The restart keeps your messages and files.** Your sessions keep running in the daemon, and [text and form input you haven't sent](./sessions#things-to-know), or text not saved in **Files**, comes back. The restart waits for an upload, a file being saved, a message still waiting to go, a side chat in use, a machine you're adding, Rho being installed or updated, a pull request comment you haven't posted, an answer you've started typing, or a file you're editing in Settings. A password in a form is lost.
- **Not now** puts off the restart until you choose it. An update that fails, or a machine that doesn't come back, holds off Rho UI's restart until it's fixed, or you restart Rho UI yourself.
- **A machine whose Rho is older** than the one this release was built against is listed with Rho UI, to update together. You can leave it out, but some of Rho UI won't work there until it's updated, and its row says so. If that Rho isn't out yet, Rho UI's row says which machines can't get it.
- **Only a release laid out as the install script lays it out updates itself**, including one you [installed by hand](./install-by-hand): `rho-ui` (`rho-ui.exe`) on Linux and Windows, `Rho.app` on macOS. A renamed copy and a build from source never do. On macOS an update also links `rho-ui` into `~/.local/bin`, or into `RHO_UI_INSTALL_DIR` if that's set where Rho UI runs.

## In a browser

A page updates the [`rho-ui serve`](./browser) it came from, and every page of it then reloads itself.

- **Kept:** the open session, text and form input you haven't sent, text not saved in **Files**, and pictures and text files up to about 3 MB together.
- **Waited for:** also other files, text the browser has no room for, a download, a sign-in, and what another tab has. **Restart Rho UI** goes ahead anyway.
- **Ended:** open terminals.

Rho updates on its own track: see [Updating Rho](./update-rho). To get betas, see [Stable and the 4.0 beta](./releases).
