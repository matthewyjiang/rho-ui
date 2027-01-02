---
title: Source control
---

Each machine's Rho reads, comments on and merges pull requests through a **forge**: the program serving that host. **Settings → Git → Source control** lists the hosts on each machine.

- **github.com works with no setup**, through a `gh` signed in on that machine. Rho looks for `gh` on `PATH`, then through your login shell, then among [mise](https://mise.jdx.dev)'s shims (`MISE_SHIMS_DIR`, else `shims` in mise's data folder, `~/.local/share/mise` by default). A shim runs only when mise has a `gh` version to run, as from its global config.
- **Sign in in a terminal.** Signing in to `gh` asks questions, so run `gh auth login --hostname <host>` in a terminal on that machine, then **Refresh**.
- **A token in the environment wins.** `gh` prefers a token from a variable such as `GH_TOKEN` over its own sign-in, so when that token is refused, signing in again doesn't help. Change the variable where it's set.

GitLab, GitCafe, Gitea and Forgejo on Codeberg also work. Install the program on the machine running Rho and sign in there:

- **gitlab.com:** `glab auth login --hostname gitlab.com`
- **git.cafe:** `cafe auth login`
- **gitea.com** and **codeberg.org:** `tea login add` with the matching HTTPS URL. Use a version with `tea api`.

GitLab, Codeberg, Gitea and GitCafe come from extensions included with Rho, which you can turn off or on again under **Settings → Git**.

## Your own server

Sign in on the machine running Rho with `gh` for GitHub Enterprise, `glab` for GitLab, or `tea` for Gitea and Forgejo. Rho then reads and acts on pull requests you or the agent [link](./pull-requests) there, without looking up a session's branch automatically.

A token from a variable such as `GH_ENTERPRISE_TOKEN` names no server, so it doesn't count as a sign-in.

## Other forges

An **extension** connects Rho to another forge. [Rho's guide to Git hosts](https://matthewyjiang.github.io/rho/integrations/forge-adapters) says how to write one. Its hosts also show the pull request of each session's branch.

An extension may support fewer features than `gh`: a pull request offers only the actions the extension provides, and images on that forge load only if they are public.
