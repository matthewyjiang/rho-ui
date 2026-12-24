---
title: Trusting a project
---

A project can carry its own hooks, plugins and agents. Rho loads them only for a machine whose sessions trust them.

## Hooks

**Trust projects' hooks**, under **MCP & hooks** in Settings, trusts the hooks file of every project on one machine, `.rho/hooks.toml`, including projects you clone or pull later and files that change. Its commands run as you, outside the sandbox, and nothing asks before they run.

- **A session keeps the trust it opened with.** Turning the switch on or off applies once Rho opens the session again, such as after Rho restarts there. Until then the session goes on as it was.
- **`RHO_TRUST_PROJECT_HOOKS` wins over the switch** in the environment that machine's sessions run in (below): `1` trusts, and any other value doesn't.
- **The switch covers sessions Rho UI opens**, and the ones their agents start on that machine. Sessions opened from a terminal or another device go by its environment, and ones opened over a link by the linked machine's.
- **Changing a remote machine's SSH host or bridge address turns its switch off**, as another machine may answer there.

## Plugins and agents

These need a variable in the environment Rho UI gives that machine's sessions:

| Variable | Loads a project's |
| --- | --- |
| `RHO_TRUST_PROJECT_PLUGINS=1` | Plugins, `.agents/plugins`, with their MCP servers and [skills](./skills) |
| `RHO_TRUST_PROJECT_AGENTS=1` | Agent files, `.agents/agents` |

- **Each variable trusts every project on that machine**, not just one.
- **On this machine**, the environment is the one Rho UI started with. On a remote machine, it's the login environment there. Restart Rho UI after changing it.
- **An untrusted project's plugins show as untrusted** under Plugins, and their MCP servers don't show. Its agents don't show at all.

## Which project Settings shows

A project's hooks, plugins, skills and agents apply only to sessions in it, so **MCP & hooks**, **Plugins**, **Skills** and **Agents** in Settings read for one project. It's the folder of the session or draft on screen when Settings opened, on its machine, or none, which lists your own alone. For a session in a worktree that's the worktree, whose hooks file the session loads, not the main checkout's. For a lead, it's the first project it works in. Pick another of that machine's projects to see what its sessions get.
