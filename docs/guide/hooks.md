---
title: Hooks
---

Hooks run programs at points in a session, such as before a tool runs. Each machine's Rho reads two hooks files: yours, `~/.rho/hooks.toml`, and a project's `.rho/hooks.toml`, which loads only once project hooks are [trusted](./project-trust) on that machine. **Settings → MCP & hooks** edits them.

- **Rho checks every change.** Adding, editing, turning off or removing a hook changes its hooks file on that machine, through its Rho. Rho checks the whole file as a session would load it and refuses a change that would break it. Comments in the file are kept.
- **A new hook goes in your file**, or in the project's when Settings shows a project (see [which project Settings shows](./project-trust#which-project-settings-shows): for a session in a worktree, it's the worktree's file). A project's hook runs from the project's folder and must name its program by path, as `./scripts/lint.sh`.
- **Tools and variables are lists.** A hook's **Tools** are names or prefixes such as `mcp/github/*`, separated by commas. Left empty, the hook runs for every tool. Its **Variables** are names, separated by commas, whose values it gets from Rho's environment.
- **A hook keeps its name and its file.** To rename or move one, add it again and remove the old one.
- **A hook that runs before a tool can stop it.** Rho waits for these hooks before the tool runs, and one that fails or runs out of time denies the tool call.
- **An invalid hooks file stops every hook**, the other file's too, until it's fixed. A file that doesn't parse can't be edited hook by hook. Fix your own with **Edit file…**, which saves only text Rho would load, and a project's in the project.
- **Open sessions keep the hooks they loaded** until they reload their hooks. A change applies to sessions started after it.
