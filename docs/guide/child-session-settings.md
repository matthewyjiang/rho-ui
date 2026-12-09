---
title: Child session settings
---

A session's child sessions open in the permission mode, and on the runtime and model, you choose for them under **Child Sessions** in its settings, apart from its own. With none chosen, they open in the mode from Rho's config, on Rho's own loop, with the model from Rho's config.

- **A start that names its own runtime, agent or model keeps it**, and an agent that names its own model keeps that model.
- **A choice made while a turn runs applies once the turn ends.** Child sessions the turn starts meanwhile open with the choice as it was.
- **The choice passes down.** Each child session passes it on to its own child sessions. It is saved with the session.
- **A runtime this machine can't run isn't offered.** A saved choice of one makes each start fail, and says why.

## The agent budget

Children share one budget across every session on the daemon, whatever their project: `behavior.agent_concurrency` in Rho's config. Within it, `RHO_CLAUDE_AGENT_CONCURRENCY` in the daemon's environment limits Claude Code's runs. Past the budget, a child session's turn waits for a slot, as a subagent's run does.
