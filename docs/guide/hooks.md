---
title: Hooks
---

Hooks run programs at points in a session, such as before a tool runs. Each machine's Rho reads two hooks files: yours, `~/.rho/hooks.toml`, and a project's `.rho/hooks.toml`, which loads only once project hooks are [trusted](./project-trust) on that machine. **Settings → MCP & hooks** edits them.

- **Rho checks every change.** Adding, editing, turning off or removing a hook changes its hooks file on that machine, through its Rho. Rho checks the whole file as a session would load it and refuses a change that would break it. Comments in the file are kept.
- **A new hook goes in your file**, or in the project's when Settings shows one. For a session in a worktree, that's the worktree's file ([which project Settings shows](./project-trust#which-project-settings-shows)). A project's hook runs from the project's folder and must name its program by path, as `./scripts/lint.sh`.
- **Tools and variables are lists.** A hook's **Tools** are names or prefixes such as `mcp/github/*`, separated by commas. Left empty, the hook runs for every tool. Its **Variables** are names, separated by commas, whose values it gets from Rho's environment.
- **A hook keeps its name and its file.** To rename or move one, add it again and remove the old one.
- **A hook that runs before a tool can stop it.** Rho waits for these hooks before the tool runs, and one that fails or runs out of time denies the tool call.
- **A hook with a mistake doesn't run**, and the other hooks do. A file that doesn't parse runs none of its hooks. While one that can stop a tool is missing this way, its session says so above the message box until it's fixed and reloaded. On a low phone page, a waiting request hides that. A session that isn't on screen when Rho restarts waits for you to open it, as does its interrupted turn.
- **A file that doesn't parse can't be edited hook by hook.** Fix your own with **Edit file…**, which saves only text Rho would load, and a project's in the project.

## When a change applies

An edited hooks file doesn't apply to open sessions by itself. Each keeps running the hooks it loaded until you reload its hooks, and a session started after the change gets the new file. A session's Hooks view shows its hooks and their latest runs, and marks those the file added (**Not loaded**) and dropped (**Dropped on reload**) until you reload. It reads between turns, so during one it shows the runs it read before.

- **A reload during a turn is refused.** Reload once it ends.
- **Rho refuses a reload while a hook that can stop a tool has a mistake**, and the session keeps the hooks it ran.
- **A new kind of hook needs the session reopened.** If the file adds a blocking hook to a session that started without one, or an observing hook to one without those, Rho refuses the whole reload. The session keeps the hooks it ran until it's opened again.
