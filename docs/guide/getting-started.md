---
title: Getting started
---

Rho UI is a window onto the [Rho](https://matthewyjiang.github.io/rho/) daemon. The daemon runs the sessions; Rho UI lists them, shows them, and sends what you type. So sessions keep running after you close Rho UI, and ones started in Rho's terminal UI show up too (see [How sessions run](./sessions)).

[Install](./install) Rho UI first.

## Run

Open **Rho** from your app menu, or from a terminal:

```bash
rho-ui [DIR] [--rho PROGRAM]
```

- `DIR` is where new sessions start until you pick a project; with no project yet, it becomes your first. Without `DIR`, they start in the current directory, or your home folder when that is the filesystem's root or Rho UI's own folder, as when you open it from the Finder, the Dock or Explorer. With no project yet, though, they start in [No project](./no-project), and that folder never becomes a project.
- `PROGRAM` is the `rho` that starts the daemon if none is running. It defaults to `rho` on `PATH`, then `~/.local/bin/rho`, where Rho's install script puts it. When Rho UI installs Rho, it puts it in `PROGRAM`'s folder if `PROGRAM` is a path.

With neither argument, Rho UI reopens your last session without restarting work. You can stop or answer a turn still running there at once.

If the machine changes, Rho UI keeps pending input in a local draft. Check the original conversation before resending: the message may have arrived.

Opened from the Finder, the macOS app gets the system's `PATH`, not your shell's. It finds `rho` only in `~/.local/bin`, where Rho's installer puts it, or in `/usr/bin` and the other folders of that `PATH`. Opened from a Linux app menu, it gets the menu's `PATH`. For a `rho` in neither, such as Homebrew's, link it into `~/.local/bin`:

```bash
mkdir -p ~/.local/bin && ln -s "$(command -v rho)" ~/.local/bin/rho
```

## First run

Until Rho has a model, Rho UI sets it up, installing Rho if it isn't there. A remote machine sets up the first time you start a session there. Then either:

- **Continue with an agent already on that machine**: [Claude Code or Antigravity](./runtimes#starting-with-an-agent). Setup can install [Claude Code's adapter](./claude-code-adapter), and sign Claude Code or Antigravity in.
- **Pick a provider**, sign in, and pick the model new sessions use. Rho UI writes it to Rho's `config.toml`, so Rho's terminal UI uses it too. See [Providers and sign-in](./providers) for servers you run, such as Ollama.

## Your first session

Choose **Session** on the empty page or under **New** (+). <kbd>Ctrl</kbd>+<kbd>N</kbd> (<kbd>Cmd</kbd>+<kbd>N</kbd> on macOS) starts a session directly.

With no projects yet, start in [No project](./no-project) or add a folder above the prompt. Otherwise, pick a project. Folders in `$RHO_HOME/projects` are already listed. Type what you want done. [Projects](./projects), [Worktrees](./worktrees) and [Attachments](./attachments) cover what a session starts with, and [Steering a turn](./steering) and [Background work](./background-work) what happens while it runs.

To work on another machine, add it in **Settings → Machines**: see [Remote machines](./machines). <!-- The id below is an old section anchor of this page: keep it. -->
Rho UI's own files are listed in <a id="where-rho-ui-keeps-things" href="./files">Where things are kept</a>.
