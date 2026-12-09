---
title: Trusting a project
---

A project can carry its own hooks, plugins and agents. Rho loads them only when the environment Rho UI gives that machine's sessions sets the matching variable:

| Variable | Loads a project's |
| --- | --- |
| `RHO_TRUST_PROJECT_HOOKS=1` | Hooks file, `.rho/hooks.toml` |
| `RHO_TRUST_PROJECT_PLUGINS=1` | Plugins, `.agents/plugins`, with their MCP servers |
| `RHO_TRUST_PROJECT_AGENTS=1` | Agent files, `.agents/agents` |

- **Each variable trusts every project on that machine**, not just one.
- **On this machine**, the environment is the one Rho UI started with. On a remote machine, it's the login environment there. Restart Rho UI after changing it.
- **An untrusted project's plugins show as untrusted** under Plugins, and their MCP servers don't show. Its agents don't show at all.

## Which project Settings shows

A project's hooks, plugins and agents apply only to sessions in it, so **MCP & hooks**, **Plugins** and **Agents** in Settings read for one project. It's the folder of the session or draft on screen when Settings opened, on its machine, or none, which lists your own alone. For a session in a worktree that's the worktree, whose hooks file the session loads, not the main checkout's. For a lead, it's the first project it works in. Pick another of that machine's projects to see what its sessions get.
