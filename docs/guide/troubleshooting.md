---
title: Troubleshooting
---

## Rho UI can't find `rho`

Opened from the Finder or a Linux app menu, Rho UI doesn't get your shell's `PATH`. Link `rho` into `~/.local/bin` (see [Run](./getting-started#run)).

## A machine won't connect over ssh

Run `ssh HOST` in a terminal. Accept the host key if asked. It must then sign in by itself: copy your key with `ssh-copy-id HOST`, or `ssh-add` one with a passphrase. Jump hosts aren't supported yet. See [Remote machines](./machines).

## A remote daemon dies when Rho UI disconnects

systemd kills it with the ssh session where `KillUserProcesses=yes`. Run `loginctl enable-linger` on that machine.

## No notifications on macOS

macOS shows them only for the installed `Rho.app`, not a binary run from a terminal. See [Notifications](./notifications).

## Signing in to `gh` again doesn't help

A token in `GH_TOKEN` or a similar variable wins over `gh`'s sign-in. Change the variable. See [Source control](./source-control).

## A remote machine can't store keys

A daemon started over ssh often can't reach the Secret Service on Linux. Switch that machine to the file store (see [Providers and sign-in](./providers#the-credential-store)).

## `rho-ui serve` won't start on a headless Linux server

It needs the desktop's `libxcb`, `libxkbcommon` and `libxkbcommon-x11` libraries. See [In a browser](./browser).

## A project's hooks, plugins or agents don't load

Rho skips them until you trust them. For hooks, turn on **Trust projects' hooks** under **MCP & hooks** in Settings; a session already open loads them once Rho opens it again. For plugins and agents, set `RHO_TRUST_PROJECT_PLUGINS` or `RHO_TRUST_PROJECT_AGENTS` to `1` in the environment Rho UI gives that machine's sessions, then restart Rho UI. See [Trusting a project](./project-trust).

## Linking says to update Rho

Both machines need a Rho that can link (see [Older Rho versions](./versions-older)). Update the machine the message names, from **Updates** or with `rho update` there. See [Updating Rho](./update-rho).

## Linking says a machine can't listen

Linking turns on each machine's bridge on its Tailscale or NetBird address, and the message under it says what stopped it. Connect the machine to one, free port 8766 if another program holds it, or set the bridge up yourself with `rho daemon bridge setup --http <address>`; a bridge set up by Rho before 3.12 needs setup run again. See [Linked machines](./linked-machines).

## Linking says one machine couldn't reach the other

Linked machines reach each other's bridge, on port 8766 by default. If your Tailscale or NetBird network limits which ports its peers reach, allow TCP to that port between the two machines.

## A linked machine shows unreachable

It went quiet without saying it would sleep: its daemon or bridge stopped, it lost power, or the network between the two is down. Run `rho daemon start` there, and check that `rho machines` lists this machine. See [Online, asleep and unreachable](./machine-states).

## Two machines won't link again

One still lists the other, as unlinked by it. Unlink it on that machine too. See [Linked machines](./linked-machines#unlinking).

## Theme edits stopped showing

A dotfile tool that makes the `themes` folder anew stops Rho UI watching it. Restart Rho UI.
