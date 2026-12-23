---
title: Child session settings
---

A session's child sessions open in the permission mode, on the runtime and model, and at the reasoning level you choose for them under **Child Sessions** in its settings, apart from its own. With none chosen, they open in the mode from Rho's config, on Rho's own loop, with the model and reasoning level from Rho's config.

- **A start that names its own runtime, agent or model keeps it**, and an agent that names its own model keeps that model.
- **A reasoning level runs at the nearest one their model takes.** Child sessions on Claude Code or Antigravity, an agent that names its own level, and one that runs on its starter's model reason as they would without it.
- **A mode their runtime doesn't take makes each start fail.** Claude Code takes neither Auto nor Allow edits, and Supervised only for an agent that reports to its starter, such as an orchestrator. With one of these as the mode in Rho's config, choose another here for child sessions on Claude Code. On Rho's own loop, Auto needs a **Permission classifier model** in **Settings → Rho**, and isn't offered without one.
- **A choice made while a turn runs applies once the turn ends.** Child sessions the turn starts meanwhile open with the choice as it was.
- **The choice passes down.** Each child session passes it on to its own child sessions. It is saved with the session.
- **A runtime this machine can't run isn't offered.** A saved choice of one makes each start fail, and says why.

## The agent budget

Children share one budget across every session on the daemon, whatever their project: **Concurrent agents** in **Settings → Rho**, `behavior.agent_concurrency` in Rho's config. It is 10 unless you change it, up to 512, or no cap. Within it, or with no cap, `RHO_CLAUDE_AGENT_CONCURRENCY` in the daemon's environment limits Claude Code's runs. Past the budget, a child session's turn waits for a slot, as a subagent's run does.

An older Rho opens no new session with no cap, or more than 64, in its config: set a lower number before you go back to one.
