---
title: Source control
---

Each machine's Rho reads a session's pull requests, and comments on and merges them, through a **forge**: the program that serves the pull request's host. **Settings → Git → Source control** lists each machine's and adds, edits and removes them, in `[forges]` of `~/.rho/config.toml` on that machine. You can edit that file by hand too.

- **github.com works with no setup**, through a `gh` signed in on that machine. Rho looks for `gh` on `PATH`, then through your login shell, then among [mise](https://mise.jdx.dev)'s shims (`MISE_SHIMS_DIR`, else `shims` in mise's data folder, `~/.local/share/mise` by default). A shim runs only when mise has a `gh` version to run, as from its global config.
- **Sign in in a terminal.** Signing in to `gh` asks questions, so run `gh auth login --hostname <host>` in a terminal on that machine, then **Refresh**.
- **A token in the environment wins.** `gh` prefers a token from a variable such as `GH_TOKEN` over its own sign-in, so when that token is refused, signing in again doesn't help. Change the variable where it's set.

GitLab, GitCafe, Gitea and Forgejo on Codeberg also work without a `[forges]` entry. Install the program on the machine running Rho and sign in there:

- **gitlab.com:** `glab auth login --hostname gitlab.com`
- **git.cafe:** `cafe auth login`
- **gitea.com** and **codeberg.org:** `tea login add` with the matching HTTPS URL. Use a version with `tea api`.

Codeberg, Gitea and GitCafe come from extensions included with Rho, which you can turn off or on again under **Settings → Git**. An explicit entry overrides the built-in forge.

## GitHub Enterprise

A host `gh` is signed in to works for pull requests you or the agent [link](./pull-requests). To have Rho find the pull request of each session's branch there too, add the host, served by GitHub Enterprise:

```toml
[forges."ghe.example.com"]
gh = "gh"
```

A host whose only token is in `GH_ENTERPRISE_TOKEN` always needs this entry, as `gh` doesn't list it as a sign-in.

## A `gh` of your own

To run one Rho doesn't find, or a different one, give github.com its path:

```toml
[forges."github.com"]
gh = "/opt/gh/bin/gh"
```

Reading, comments, merges and pictures all use it.

## Other forges

An **adapter** is a program that connects Rho to another forge. [Rho's guide to adapters](https://matthewyjiang.github.io/rho/integrations/forge-adapters) says how to write one, with a small one for Gitea to start from.

```toml
[forges."git.example.com"]
command = ["rho-forge-gitea", "--url", "https://git.example.com"]
env_from_env = { GITEA_TOKEN = "GITEA_TOKEN" }
```

- **It runs as you.** Rho runs the program on that machine with all your rights and no sandbox, so add only one you trust.
- **Tokens stay out of Rho.** The entry names the variables the adapter gets. Set their values in your login environment on that machine; after changing one, run `rho daemon stop` there, as Rho reads that environment once. Don't put a token in the command, which `config.toml` holds as plain text.
- **It may do less than `gh`.** A pull request offers only the actions its adapter has, and pictures on that forge load only if anyone may see them.
