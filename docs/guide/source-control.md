---
title: Source control
---

Each machine's Rho reads a session's pull requests, and comments on and merges them, through a **forge**: the program that serves the pull request's host. **Settings → Source control** lists each machine's. Rho chooses by host, so Rho UI has nothing to set.

- **github.com works with no setup**, through a `gh` signed in on that machine. The daemon looks for `gh` on `PATH`, then through your login shell, then among [mise](https://mise.jdx.dev)'s shims (`MISE_SHIMS_DIR`, else `shims` in mise's data folder, `~/.local/share/mise` by default). A shim runs only when mise has a `gh` version to run, as from its global config.
- **Sign in in a terminal.** Signing in to `gh` asks questions, so run `gh auth login --hostname <host>` in a terminal on that machine, then **Refresh**.
- **A token in the environment wins.** `gh` prefers a token from a variable such as `GH_TOKEN` over its own sign-in, so when that token is refused, signing in again doesn't help. Change the variable where it's set.

## GitHub Enterprise

A host `gh` is signed in to works for pull requests you or the agent [link](./pull-requests). To have Rho find the pull request of each session's branch there too, add the host to `~/.rho/config.toml` on that machine:

```toml
[forges."ghe.example.com"]
gh = "gh"
```

A host whose only token is in `GH_ENTERPRISE_TOKEN` always needs this entry, as `gh` doesn't list it as a sign-in.

## A `gh` of your own

To run one Rho doesn't find, or a different one, name its path:

```toml
[forges."github.com"]
gh = "/opt/gh/bin/gh"
```

Reading, comments, merges and pictures all use it.

## Other forges

`[forges]` can also name an **adapter**, a program that connects Rho to another forge. A pull request offers only the actions its adapter has, and pictures on that forge load only if anyone may see them.
