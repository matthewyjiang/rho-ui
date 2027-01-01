---
title: Agent definitions
---

**Settings → Agents → Your agents** lists the agents each machine's Rho loads for a session in the [project it shows](./project-trust#which-project-settings-shows), as `/agents` lists them in Rho's terminal UI.

- **The first definition wins.** When two definitions share a name, the first of these wins and the others don't show: a workflow's, the project's `.agents/agents`, `~/.rho/agents`, `~/.agents/agents`, the project's plugins, your plugins, then Rho's built-in agents. Deleting a file brings back the one it hid.
- **A project's agents need trust.** Rho loads a project's agent files only once project agents are [trusted](./project-trust) on that machine. Until then they don't show at all.
- **Model overrides apply in every project.** They go in that machine's `config.toml`, under `[internal_agents.<name>]`. A loaded session picks up the advisor's, compaction's and the session titler's from its next turn. Any other agent's applies to sessions opened afterwards. A plugin's agent takes one only when it runs on Rho itself, and only some internal agents run on Claude Code. Changing the model keeps the override's reasoning level.
- **The advisor and the permission classifier** never fall back to the conversation's model. They stay off until they have a model of their own.
- **Editing a file** saves only text Rho would load as that agent. If the file [changed meanwhile](./prompts#when-the-file-changed-meanwhile), Rho refuses the save, and you choose which text to keep. Files of shared agents, plugins and built-in agents are read-only in Settings.
- **New agent… starts a session** that asks what the agent is for, then writes its file. It runs on that session's model and asks before it writes, as any session would. It works in the project's own checkout, even when new sessions start in a worktree, so a project agent lands where Settings reads it. The new agent shows the next time Settings opens.
