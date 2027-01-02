---
title: Hooks
---

Hooks run programs at points in a session, such as before a tool runs. Each machine's Rho reads two hooks files: yours, `~/.rho/hooks.toml`, and a project's `.rho/hooks.toml`, which loads only once project hooks are [trusted](./project-trust) on that machine. **Settings → Tools → Hooks** edits them.

- **Rho checks every change.** Adding, editing, turning off or removing a hook changes its hooks file on that machine, through its Rho. Rho checks the whole file as a session would load it and refuses a change that would break it. Comments in the file are kept.
- **A new hook goes in your file**, or in the project's when Settings shows one. For a session in a worktree, that's the worktree's file ([which project Settings shows](./project-trust#which-project-settings-shows)). A project's hook runs from the project's folder and must name its program by path, as `./scripts/lint.sh`.
- **Tools and variables are lists.** A hook's **Tools** are names or prefixes such as `mcp/github/*`, separated by commas. Left empty, the hook runs for every tool. Its **Variables** are names, separated by commas, whose values it gets from Rho's environment.
- **A hook keeps its name and its file.** To rename or move one, add it again and remove the old one.
- **A hook that runs before a tool can stop it.** Rho waits for these hooks before the tool runs, and one that fails or runs out of time denies the tool call.
- **A hook with a mistake doesn't run**, and the other hooks do. A file that doesn't parse runs none of its hooks. While one that can stop a tool is missing this way, its session says so above the message box until it's fixed and the hooks are reloaded. A session that isn't on screen when Rho restarts waits for you to open it, and its interrupted turn waits with it.
- **A file that doesn't parse can't be edited hook by hook.** Fix your own with **Edit file…**, which saves only text Rho would load, and a project's in the project.

## When a change applies

A change you make in Settings also applies to the machine's open sessions, each once its running turn ends.

A hooks file changed any other way, such as by an agent, applies only to new sessions, so an agent can't remove a hook that's there to stop it. To reload an open session's hooks, or see which it runs and how their latest runs went, open it in Rho's terminal UI and run `/hooks`.

- **`/hooks` is refused during a turn.** Run it once the turn ends.
- **Rho refuses a reload while a hook that can stop a tool has a mistake**, and the session keeps the hooks it ran.
- **A new kind of hook waits for Rho to restart.** A session that started without hooks that can stop a tool, or without ones that only watch, can't take its first while open. Settings says so where you saved it.
