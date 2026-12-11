---
title: Claude Code, Antigravity and Devin
---

A session can run on Claude Code, Antigravity or Devin instead of Rho's own loop. The model picker lists each runtime's models under its name. Pick one of Claude Code's in a new session and the session opens on Claude Code. It runs Rho's prompt and tools there, and Claude Code signs itself in.

- **A session on another runtime stays there.** Its picker lists only its own runtime's models. A Rho session can [switch to another runtime](./switching-models#switching-to-claude-code-or-antigravity), but not back.
- **Antigravity's model list can be out of date.** It holds the models Antigravity offered the last time Rho opened a session on it, and before its first session only its default. A Rho session's picker asks Antigravity for them the first time it opens after Rho UI connects. Refreshing the model lists asks it again.
- **Claude Code keeps the conversation.** Rho can't rewind, fork or compact it, and the session has no side chats, History, Context or Hooks. It takes text only, with no attachments, and reaches only the directories it opened with. Reasoning and fast mode are the runtime's to set. A message sent while a turn runs waits for the turn to end.
- **Its copy of the conversation can go.** Claude Code keeps it on the machine the session ran on. Once it is gone, cleaned up or on another machine, the session takes no more turns. Its transcript stays to read, and **Start fresh** opens a new session on the same runtime.
- **Devin is a preview.** Rho runs it in Devin Cloud, on Devin's own machine. Its model list holds the models Devin offered the last Devin session on that machine's Rho, and before the first, only its default. A Devin session runs only in Bypass, so a new one opens only while Rho's permission mode is Bypass. It runs only from a clean checkout whose branch is pushed. Its runs draw on your Devin plan. Sign it in with `rho login devin` in a terminal on the session's machine; until then its turns fail and say so.
- **A local daemon finds these programs on your login shell's `PATH`**, even when Rho UI opens from the Dock or an app menu.
