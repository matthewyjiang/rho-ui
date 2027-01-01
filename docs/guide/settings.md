---
title: Settings
---

Rho UI keeps two kinds of settings:

- **Its own**, such as theme, scale, fonts and machines, in a file on this computer (see [Where things are kept](./files)). They apply before any daemon answers. If the file can't be written, Rho UI says why, and changes last only until it closes. A file it can't read is never written over.
- **Rho's**, in each machine's `~/.rho/config.toml`. The machine you choose in Settings stays selected across pages. With [Sync settings](./sync-settings), **All machines** shows only shared settings. Choose a machine to manage its sign-ins, worktrees and other machine-specific settings.

<a id="rho"></a>

## Rho's settings

Depending on the setting, a change applies at once, from the next turn, or to new sessions only; a setting that waits for Rho to restart says so. While `config.toml` doesn't load, Rho keeps the last values that did, and the page shows why. If `config.toml` changed elsewhere since the page read it, Rho refuses the write and the setting says so. Text you typed stays in its box: <kbd>Enter</kbd> tries again, and <kbd>Escape</kbd> drops it. A change made as a machine's connection drops may not be saved: Rho UI says which.

When both percentages under **Advanced → Compaction** are **Automatic**, they follow the context window of each session's model. Once you set one, both are fixed for every model, and Rho works out the other. Reset both to go back.

A model setting lists the models that machine's Rho can run with its sign-ins, following each sign-in and sign-out. If Rho can't list them, the page says why and shows the model without a picker.

## Work requests in Discord

Rho asks by default. Turning off **Ask me before work starts** skips initial approval only for local projects and messages to the lead. Work on a linked machine always asks.

Who **Can start work**, project restrictions and operation approvals stay the same. New sessions run in the channel's **Default mode**, or Supervised where Auto can't run. Earlier requests keep their mode. The lead keeps its own mode.

Without **Ask me before the bot posts**, posts you ask for in the [Rho chat](./bots) go out unseen. Pages can try to steer a bot with **Web access**. **Shell access** doesn't support Windows 10.

A channel's **Lead** is the one session the bot can hand work to. It has to be on the bot's machine and run Rho's built-in lead. One that kept older instructions after an upgrade may be refused. Leads under **Folders** only share their notes and get no work. Choosing a lead shares no files.

## Extensions

Extensions are small scripts in `~/.rho/extensions/` or a project's `.rho/extensions/` that adjust shell commands or add notes for the model. Turn them on and edit their settings under **Settings → Extensions**; extensions stay off until you review their permissions, and pause if their file changes.

## Experimental

**Settings → General → Experimental** switches on features still being tested: [Kiro](./kiro), [Devin](./devin) and [Sync settings](./sync-settings). Switching Kiro or Devin off hides it from the model picker and first-run setup. Whatever already uses it stays.

## More settings

<!-- Each id below is an old section anchor of this page, kept so old links land near what they meant: keep them. -->

- <a id="appearance" href="./appearance">Appearance</a>, <a id="smooth-scrolling" href="./appearance">smooth scrolling</a> and <a id="custom-themes" href="./custom-themes">custom themes</a>
- <a id="providers" href="./providers">Providers and sign-in</a>
- <a id="source-control" href="./source-control">Source control</a>
- <a id="worktrees" href="./worktrees">Worktrees</a>
- <a id="the-daemon" href="./daemon">The daemon</a>
- <a id="updating-rho" href="./update-rho">Updating Rho</a>
- <a id="mcp-hooks" href="./mcp-servers">MCP servers</a> and <a href="./hooks">hooks</a>
- <a id="plugins" href="./plugins">Plugins</a>
- <a href="./skills">Skills</a>
- <a href="./prompts">Global instructions, prompt templates and per-model prompts</a>
- <a id="agents" href="./agent-definitions">Agent definitions</a>
- <a href="./project-trust">Trusting a project</a>
