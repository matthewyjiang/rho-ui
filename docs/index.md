---
title: rho-ui
description: The desktop app for rho.
template: splash
editUrl: false
lastUpdated: false
hero:
  title: rho-ui
  tagline: <strong>The desktop app for rho</strong><br>Run rho's coding-agent sessions in a window, on this machine and on any machine you reach over ssh. Sessions live in the rho daemon, so they keep going after you close the window, and sessions from rho's terminal UI show up here too.
  image:
    file: ./public/icon.svg
    alt: rho-ui
  actions:
    - text: Install
      link: /rho-ui/guide/install
      variant: primary
    - text: Get started
      link: /rho-ui/guide/getting-started
      variant: secondary
    - text: GitHub
      link: https://github.com/matthewyjiang/rho-ui
      variant: secondary
---

![A session in rho-ui fixing a bug: the turn's tool calls and reply, beside its change in the Diff panel](/shots/work-steps.webp)

## Install

On Linux (x86_64) or macOS (Apple silicon):

```bash
curl -fsSL https://matthewyjiang.github.io/rho-ui/install.sh | sh
```

On Windows (x86_64), in PowerShell:

```powershell
irm https://matthewyjiang.github.io/rho-ui/install.ps1 | iex
```

rho-ui needs [rho](https://matthewyjiang.github.io/rho/) 3 or later to run your sessions, and offers to install it on a machine without it. Run the script again to update, or take the **Update** rho-ui offers when a release is out. [Install](/guide/install) has the requirements, where each OS's install goes, and how to install a release by hand.

## What you get

- **Sessions that outlive the window.** The rho daemon runs every turn. Quit rho-ui mid-turn and the work carries on; open it again and the session is where it got to.
- **Every machine in one list.** Add a remote machine by its ssh host. Its sessions sit beside this machine's, its terminals open there, and rho-ui starts its daemon for you.
- **Tools beside the chat.** A terminal, the session's files, its uncommitted diff, and its pull request with checks, threads and merge, in a panel next to the transcript.
- **Answers without leaving the keyboard.** Approvals, plan reviews and the agent's questions come up above the composer, and <kbd>Enter</kbd> answers them.
- **Worktrees per session.** Start a session in a fresh git worktree so parallel sessions in one repository never write the same files.
- **In a browser too.** `rho-ui serve` runs the same app in a browser tab, with the same sessions, settings and terminal.
