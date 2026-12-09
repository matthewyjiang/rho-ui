---
title: Switching models
---

A model or permission change made while a turn runs applies when the turn ends. A session's runtime never changes. It stays on Claude Code, Antigravity or Rho's own loop for its whole life (see [Claude Code and Antigravity](./sessions#claude-code-and-antigravity)).

## Reasoning another provider wrote

A model can't be sent the reasoning another provider's model wrote. After a switch to such a model, or when you open a session whose model can't read its reasoning, the session's requests leave those blocks out, and a card above the composer says how many.

To keep what the blocks held, compact on the model that wrote them first. Rho UI moves the session back to that model and runs `/compact` there, so the summary carries the reasoning, then Rho moves the session to the model you picked.

- **Rho moves it only if the compaction shortened the conversation.** A compaction that removes nothing, fails or that you stop leaves the session on the model that wrote the reasoning.
- **The move happens in Rho**, so it finishes even if you close Rho UI.
- **Blocks in the turns the compaction keeps are still left out.** The card doesn't offer again for them, but the panel's Context tab still counts them.
