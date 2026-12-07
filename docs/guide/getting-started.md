---
title: Getting started
---

Rho UI is a window onto the [rho](https://matthewyjiang.github.io/rho/) daemon. The daemon runs the sessions; Rho UI lists them, shows them, and sends what you type. That has two consequences worth knowing up front:

- Sessions keep running after you close Rho UI. The daemon keeps running too. Stop it with `rho daemon stop`, or from [Settings → About](./settings#the-daemon).
- A session you start in rho's terminal UI shows up in Rho UI, and the other way round.

[Install](./install) Rho UI first.

## Run

Open **Rho** from your app menu, or from a terminal:

```bash
rho-ui [DIR] [--rho PROGRAM]
```

- `DIR` is where new sessions start until you pick a project. It defaults to the current directory, or your home folder when that is the filesystem's root or Rho UI's own folder, as when you open it from the Finder, the Dock or Explorer.
- `PROGRAM` is the `rho` that starts the daemon if none is running. It defaults to `rho` on `PATH`, then `~/.local/bin/rho`, where rho's install script puts it. When Rho UI installs rho, it puts it in `PROGRAM`'s folder if `PROGRAM` is a path.

From rho 3.10, rho has no model until you choose one. Until then Rho UI sets it up: install rho if it isn't there, pick a provider, sign in, and pick the model new sessions use. A server you run, such as Ollama, is set up by its address, and its API key if it takes one: Rho UI writes the address to that machine's `config.toml` (`[providers.ollama]`) before it asks the server for its models, so it stays there even if the server didn't answer. A provider that takes neither a sign-in nor an address isn't offered there: choose its model in rho's terminal UI. Rho UI writes that model to rho's `config.toml`, so rho's terminal UI uses it too. A remote machine sets up the first time you start a session there.

Opened from the Finder, the macOS app gets the system's `PATH`, not your shell's. It finds `rho` only in `~/.local/bin`, where rho's installer puts it, or in `/usr/bin` and the other folders of that `PATH`. Opened from a Linux app menu, it gets the menu's `PATH`. For a `rho` in neither, such as Homebrew's, link it into `~/.local/bin`:

```bash
mkdir -p ~/.local/bin && ln -s "$(command -v rho)" ~/.local/bin/rho
```

## Your first session

Press <kbd>Ctrl</kbd>+<kbd>N</kbd> (<kbd>Cmd</kbd>+<kbd>N</kbd> on macOS) and pick a project. The folders in `$RHO_HOME/projects` are listed already; add any other folder you work in, or pick **No project** for work that belongs to none. Then type what you want done. [Sessions](./sessions) covers projects, worktrees and attachments; [Working with a turn](./turns) covers steering and background work.

To work on another machine, add it in **Settings → Machines**: see [Remote machines](./machines).

## Where Rho UI keeps things

| File | Holds |
| --- | --- |
| `~/.config/rho-ui/settings` | Your settings: theme, scale, fonts, machines |
| `~/.local/state/rho-ui/state.sqlite3` | What it remembers: projects, turn times, the sidebar's layout and filter. Pinned, settled and snoozed sessions are kept by each machine's rho daemon |

Both follow `XDG_CONFIG_HOME` and `XDG_STATE_HOME` when set, on macOS too. Sessions themselves are rho's, kept in rho's home.
