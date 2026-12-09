---
title: GitHub and gh
---

Each machine's Rho daemon reads a session's pull requests with a `gh` signed in on that machine. Comments and merges run `gh` through the daemon too.

- **Where it finds `gh`.** The daemon looks on `PATH`, then through your login shell, then among [mise](https://mise.jdx.dev)'s shims (`MISE_SHIMS_DIR`, else `shims` in mise's data folder, `~/.local/share/mise` by default). A shim runs only when mise has a `gh` version to run, as from its global config.
- **Program** in **Settings → Source control** sets the `gh` that comments and merges run, and that signs in to fetch a private repository's images, if it lives elsewhere. Reading pull requests ignores it: the daemon finds `gh` on its own.
- **Sign in in a terminal.** Signing in to `gh` asks questions, so run `gh auth login` in a terminal on that machine.
- **A token in the environment wins.** `gh` prefers a token from a variable such as `GH_TOKEN` over its own sign-in, so when that token is refused, signing in again doesn't help. Change the variable where it's set.
