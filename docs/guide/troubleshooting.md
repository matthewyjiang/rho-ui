---
title: Troubleshooting
---

## Rho UI can't find `rho`

Opened from the Finder or a Linux app menu, Rho UI doesn't get your shell's `PATH`. Link `rho` into `~/.local/bin` (see [Run](./getting-started#run)).

## A machine won't connect over ssh

Run `ssh HOST` in a terminal. It must sign in without asking anything: add a key with a passphrase to your agent with `ssh-add`, and put the host's key in `known_hosts`. Jump hosts aren't supported yet. See [Remote machines](./machines).

## A remote daemon dies when Rho UI disconnects

systemd kills it with the ssh session where `KillUserProcesses=yes`. Run `loginctl enable-linger` on that machine.

## No notifications on macOS

macOS shows them only for the installed `Rho.app`, not a binary run from a terminal. See [Notifications](./notifications).

## Signing in to `gh` again doesn't help

A token in `GH_TOKEN` or a similar variable wins over `gh`'s sign-in. Change the variable. See [GitHub and gh](./github).

## A remote machine can't store keys

A daemon started over ssh often can't reach the Secret Service on Linux. Switch that machine to the file store (see [Providers and sign-in](./providers#the-credential-store)).

## `rho-ui serve` won't start on a headless Linux server

It needs the desktop's `libxcb`, `libxkbcommon` and `libxkbcommon-x11` libraries. See [In a browser](./browser).

## A project's hooks, plugins or agents don't load

Rho loads them only when the environment Rho UI gives that machine's sessions sets the matching variable to `1`: `RHO_TRUST_PROJECT_HOOKS`, `RHO_TRUST_PROJECT_PLUGINS` or `RHO_TRUST_PROJECT_AGENTS`. Restart Rho UI after setting them. See [Trusting a project](./project-trust).

## Theme edits stopped showing

A dotfile tool that makes the `themes` folder anew stops Rho UI watching it. Restart Rho UI.
