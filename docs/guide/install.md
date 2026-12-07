---
title: Install
---

Rho UI is the desktop app for [Rho](https://matthewyjiang.github.io/rho/). It runs on Linux, macOS and Windows, and needs a Rho daemon to talk to, on this machine or on one you reach over ssh.

## Install with the script

On Linux (x86_64) or macOS (Apple silicon):

```bash
curl -fsSL https://matthewyjiang.github.io/rho-ui/install.sh | sh
```

On Windows (x86_64), in PowerShell:

```powershell
irm https://matthewyjiang.github.io/rho-ui/install.ps1 | iex
```

The script downloads the [latest release](https://github.com/matthewyjiang/rho-ui/releases/latest) for your OS, checks it against the release's `SHA256SUMS`, and checks that it starts before it replaces anything, so a build that can't run on your system leaves the one you had. Then open **Rho** from your app menu, Applications or the Start menu, or run `rho-ui` in a terminal.

Where it puts things:

- **Linux:** `rho-ui` in `~/.local/bin`, and the app menu's entry and icon in `~/.local/share`.
- **macOS:** `Rho.app` in `/Applications` (`~/Applications` if you can't write there), with `rho-ui` linked into `~/.local/bin`.
- **Windows:** `rho-ui.exe` in `%LOCALAPPDATA%\Programs\rho-ui`, added to your user `PATH`, and **Rho** in the Start menu.

`RHO_UI_VERSION` installs another release than the latest, `RHO_UI_INSTALL_DIR` another folder for `rho-ui`, and on macOS, `RHO_UI_APP_DIR` another one for `Rho.app`. Set them for the shell that runs the script, not for `curl`:

```bash
curl -fsSL https://matthewyjiang.github.io/rho-ui/install.sh | RHO_UI_VERSION=0.1.0 sh
```

```powershell
$env:RHO_UI_VERSION = "0.1.0"; irm https://matthewyjiang.github.io/rho-ui/install.ps1 | iex
```

## Requirements

- **Linux:** x86_64 with glibc 2.39 or later (Ubuntu 24.04, Debian 13 or newer), and Wayland or X11 with a working Vulkan driver. A server without a desktop, for [`rho-ui serve`](./browser), still needs `libxcb`, `libxkbcommon` and `libxkbcommon-x11` installed, or the script finds the build doesn't run there.
- **macOS:** Apple silicon.
- **Windows:** x86_64.
- **Rho 3 or later**, which runs your sessions. Rho UI doesn't need it to start: on a machine without it, Rho UI's setup starts with **Install Rho**, which runs [Rho's own installer](https://matthewyjiang.github.io/rho/), and then connects. Rho UI starts the daemon itself when none is running.
- **Rho 3.11 or later for files, git and `gh`.** Files and Diff in the panel, file links in the transcript, browsing folders to add a project, cloning one, leads and **No project** read a machine's files through its daemon, this machine's too; so do the sidebar's branches and project icons, and a pull request's comments, merges and pictures use its `gh` through it. With an older Rho, sessions work without them, and the sidebar names projects by their folders.
- **Or a machine you reach over ssh** that runs Rho 3.1 or later. Rho UI connects to its daemon, starts it if needed, and offers to install Rho there too. [Remote machines](./machines) lists what ssh and that machine need.

## Update

A release build checks GitHub for a newer release when it starts, then hourly, and lists it under **Updates**, in the sidebar and in **Settings → About**, with each machine's Rho. Updating runs that release's install script over the running Rho UI, in the folder it's in, so it needs `curl` on Linux and macOS.

Rho UI and Rho update together: Rho UI installs everything you leave checked, each machine's Rho restarts into its update once nothing would be cut short, and Rho UI restarts into its own last, 5 seconds after every install ends. **Not now** puts off the restart until you choose it. An update that fails, or a machine that doesn't come back, holds off Rho UI's restart until it's fixed, or you restart Rho UI yourself. Your sessions keep running in the daemon across the restart, but text you haven't sent is lost.

Each Rho UI release names the Rho it was built against. A machine whose Rho is older is listed with Rho UI, to update together. You can leave it out, but some of Rho UI won't work there until it's updated, and its row says so. If that Rho isn't out yet, Rho UI's row says which machines can't get it, and Rho UI works there as it can.

Running the install script again updates Rho UI too.

Only a release laid out as the install script lays it out updates itself, including one you installed by hand as below: `rho-ui` (`rho-ui.exe`) on Linux and Windows, `Rho.app` on macOS. A renamed copy and a build from source never do. On macOS an update also links `rho-ui` into `~/.local/bin`, or into `RHO_UI_INSTALL_DIR` if that's set where Rho UI runs.

Rho updates on its own track: see [Updating Rho](./settings#updating-rho).

## Install a release by hand

None of the builds is signed yet, so each OS asks once whether to trust one downloaded from a browser. Download your OS's build from the [releases page](https://github.com/matthewyjiang/rho-ui/releases).

**Linux:** unpack the tarball and put `rho-ui` in `~/.local/bin`:

```bash
tar -xzf rho-ui-x86_64-linux.tar.gz
cd rho-ui-x86_64-linux
install -Dm755 rho-ui ~/.local/bin/rho-ui
```

To launch it from your app menu, install its desktop entry and icon from the same folder. The menu doesn't get your shell's `PATH`, so the entry names `rho-ui` by its full path:

```bash
BIN=~/.local/bin/rho-ui
mkdir -p ~/.local/share/applications
sed "s|^Exec=rho-ui|Exec=$BIN|" rho-ui.desktop > ~/.local/share/applications/rho-ui.desktop
install -Dm644 icon.svg ~/.local/share/icons/hicolor/scalable/apps/rho-ui.svg
```

**macOS:** unzip it and move `Rho.app` to Applications. The first time you open it, macOS says it can't verify the app. Click **Done**, then open **System Settings → Privacy & Security**, click **Open Anyway** beside the note that Rho was blocked, and confirm. Or, in a terminal, before opening it:

```bash
xattr -dr com.apple.quarantine /Applications/Rho.app
```

The install script skips this step: a download made with `curl` isn't quarantined.

**Windows:** unzip it and run `rho-ui.exe`. If SmartScreen says it protected your PC, click **More info**, then **Run anyway**. It opens no console window, so it shows no command-line errors.

<!-- scripts/install.sh and install.ps1 link to #from-source: keep the id. -->

## Other platforms {#from-source}

There's no release for Intel Macs, ARM Linux or ARM Windows yet. On those, build Rho UI from source with Rust and Zig at the versions the repository's `mise.toml` pins, and on Linux the system packages in GPUI Kit's [installation guide](https://gpui-kit.com/docs/installation/):

```bash
git clone https://github.com/matthewyjiang/rho-ui
cd rho-ui
mise install   # or install the Rust and Zig versions in mise.toml yourself
cargo install --path crates/rho-ui
```

That build has no web app inside it for [`rho-ui serve`](./browser). For one that does, run `cargo xtask dist` instead, which leaves it in `target/release/rho-ui`; on macOS it needs Homebrew's `llvm` (`brew install llvm`).

To add it to a Linux app menu, run the desktop-entry steps under [Install a release by hand](#install-a-release-by-hand) from the checkout's `assets/` folder, with `BIN` set to where your build is, such as `~/.cargo/bin/rho-ui`.

A build from source doesn't update itself: pull and build again.
