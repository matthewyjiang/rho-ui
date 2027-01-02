---
title: Trusting a project
---

A project can carry its own hooks, plugins and agents. Rho loads them only on a machine that trusts them.

## Hooks

**Trust projects' hooks**, under **Settings → Tools → Hooks**, trusts the hooks file of every project on one machine, `.rho/hooks.toml`, including projects you clone or pull later and files that change. Its commands run as you, outside the sandbox, and nothing asks before they run.

- **The switch starts off, and off stops hooks that block commands too.** A project that relies on a hook to refuse dangerous commands isn't protected until you turn it on.
- **That machine's Rho keeps the switch.** It covers every session there, whether opened from Rho UI, a terminal, another device or a linked machine.
- **A session keeps the trust it opened with.** Turning the switch on or off applies once Rho opens the session again, such as after Rho restarts there. Until then the session goes on as it was.
- **`RHO_TRUST_PROJECT_HOOKS` wins over the switch** in the environment a session is opened from: `1` trusts, and any other value doesn't.

## Extensions

Extensions are small scripts in `~/.rho/extensions/` or a project's `.rho/extensions/` that adjust shell commands, ask or stop commands before they run, or add notes for the model. Turn them on and edit their settings under **Settings → Extensions**; extensions in those folders stay off until you review their permissions, and pause if their file changes. If an extension that checks commands breaks or its file changes, Rho blocks those commands until you review it or turn it off.

You can also add extensions by name, Git repository, or local path, and check for updates or remove ones Rho added. Added extensions start off, updates ask you to review changed permissions, and removing one keeps its settings file.

Rho also ships with built-in extensions under **Built in**. They start on and update with Rho, though you can turn any of them off.

## Plugins and agents

These need a variable in the environment Rho UI gives that machine's sessions:

| Variable | Loads a project's |
| --- | --- |
| `RHO_TRUST_PROJECT_PLUGINS=1` | Plugins, `.agents/plugins`, with their MCP servers and [skills](./skills) |
| `RHO_TRUST_PROJECT_AGENTS=1` | Agent files, `.agents/agents` |

- **Each variable trusts every project on that machine**, not just one.
- **On this machine**, the environment is the one Rho UI started with. On a remote machine, it's the login environment there. Restart Rho UI after changing it.
- **An untrusted project's plugins show as untrusted** under **Tools → Plugins**, and their MCP servers don't show. Its agents don't show at all.

## Which project Settings shows

Settings uses one project for **MCP**, **Hooks** and **Plugins** under **Tools**, for **Skills** and **Your agents** under **Agents**, and for **Extensions**. It's the folder of the session or draft on screen when Settings opened, on its machine, or none, which lists your own alone. For a session in a worktree that's the worktree, whose hooks file the session loads, not the main checkout's. For a lead, it's the first project it works in. Pick another of that machine's projects to see what its sessions get.
