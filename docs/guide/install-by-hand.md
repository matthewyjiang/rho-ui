---
title: Install by hand
---

None of the builds is signed yet, so each OS asks once whether to trust one downloaded from a browser. Download your OS's build from the [latest desktop release](https://github.com/matthewyjiang/rho-ui/releases/latest).

A release laid out as below still [updates itself](./update-rho-ui).

## Linux

Unpack the tarball and put `rho-ui` in `~/.local/bin`:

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
install -Dm644 icon-dark.svg ~/.local/share/icons/hicolor/scalable/apps/rho-ui-dark.svg
```

To use the dark icon in the app menu, set `Icon=rho-ui-dark` in `~/.local/share/applications/rho-ui.desktop`. The installer replaces that entry on update.

## macOS

Unzip it and move `Rho.app` to Applications. The first time you open it, macOS says it can't verify the app. Click **Done**, then open **System Settings → Privacy & Security**, click **Open Anyway** beside the note that Rho was blocked, and confirm. Or, in a terminal, before opening it:

```bash
xattr -dr com.apple.quarantine /Applications/Rho.app
```

The [install script](./install) skips this step: a download made with `curl` isn't quarantined.

## Windows

Unzip it and run `rho-ui.exe`. If SmartScreen says it protected your PC, click **More info**, then **Run anyway**. It opens no console window, so it shows no command-line errors.
