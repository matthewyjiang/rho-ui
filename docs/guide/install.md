---
title: Install
---

Rho UI is the desktop app for [Rho](https://matthewyjiang.github.io/rho/). It runs on Linux, macOS and Windows, and needs a Rho daemon to talk to, on this machine or on one you reach over ssh. See [Requirements](./requirements).

## Install with the script

On Linux (x86_64) or macOS (Apple silicon):

```bash
curl -fsSL https://matthewyjiang.github.io/rho-ui/install.sh | sh
```

On Windows (x86_64), in PowerShell:

```powershell
irm https://matthewyjiang.github.io/rho-ui/install.ps1 | iex
```

The script downloads the [latest release](https://github.com/matthewyjiang/rho-ui/releases/latest) for your OS and checks it against the release's `SHA256SUMS`. It checks that the build starts before it replaces anything, so a build that can't run on your system leaves the one you had. Then open **Rho** from your app menu, Applications or the Start menu, or run `rho-ui` in a terminal.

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

<!-- The ids below are this page's old section anchors: keep them. -->
To install a release without the script, see <a id="install-a-release-by-hand" href="./install-by-hand">Install by hand</a>. For what it runs on, see <a id="requirements" href="./requirements">Requirements</a>, and for updates, <a id="update" href="./update-rho-ui">Updating Rho UI</a>.

<!-- scripts/install.sh and install.ps1 link to #from-source: keep the id. -->

## Other platforms {#from-source}

There's no release for Intel Macs, ARM Linux or ARM Windows yet. On those, build Rho UI from source with Rust and Zig at the versions the repository's `mise.toml` pins, on Linux and Windows libclang (`libclang-dev` on Ubuntu and Debian, LLVM on Windows), and on Linux the system packages in GPUI Kit's [installation guide](https://gpui-kit.com/docs/installation/):

```bash
git clone https://github.com/matthewyjiang/rho-ui
cd rho-ui
mise install   # or install the Rust and Zig versions in mise.toml yourself
cargo install --path crates/rho-ui
```

That build has no web app inside it for [`rho-ui serve`](./browser). For one that does, run `cargo xtask dist` instead, which leaves it in `target/release/rho-ui`; on macOS it needs Homebrew's `llvm` (`brew install llvm`). To add it to a Linux app menu, run the desktop-entry steps under [Install by hand](./install-by-hand#linux) from the checkout's `assets/` folder, with `BIN` set to where your build is, such as `~/.cargo/bin/rho-ui`. A build from source doesn't update itself: pull and build again.
