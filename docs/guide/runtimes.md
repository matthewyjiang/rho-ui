---
title: Claude Code, Antigravity and Devin
---

A session can run on Claude Code, Antigravity or Devin instead of Rho's own loop. The model picker lists each runtime's models under its name. Pick one of Claude Code's in a new session to open it on Claude Code. It runs Rho's prompt and tools there.

## Starting with an agent

First-run setup can continue with an agent already there. Rho UI remembers it on this device, and new sessions on that machine start on it while its Rho has no model. Leads do so only on Claude Code; with another agent, they need a model.

Until an agent signs in, its turns fail. Rho UI can sign Claude Code and Antigravity in, on a remote machine too. Or use a terminal there:

```bash
claude-agent-acp --cli auth login
# If you installed it from Rho UI:
~/.rho/runtimes/claude-agent-acp/bin/claude-agent-acp --cli auth login
rho login antigravity
rho login devin
```

To add a provider, sign in under **Settings → Providers**, then pick one of its models in a new session. Once you set Rho's conversation model in Settings, new sessions start on Rho.

## How they differ

- **A session on another runtime stays there.** Its picker lists only its own runtime's models. A Rho session can [switch to another runtime](./switching-models#switching-to-claude-code-or-antigravity), but not back.
- **Antigravity's model list can be out of date.** It holds the models Antigravity offered the last time Rho opened a session on it, and before its first session only its default. A Rho session's picker asks Antigravity for them the first time it opens after Rho UI connects. Refreshing the model lists asks it again.
- **Claude Code keeps the conversation.** Rho can't rewind, fork or compact it, and the session has no side chats, History, Context or Hooks. It takes text only, with no attachments, and reaches only the directories it opened with. Reasoning and fast mode are the runtime's to set. A message sent while a turn runs waits for the turn to end.
- **Its copy of the conversation can go.** Claude Code keeps it on the machine the session ran on. Once it is gone, the session takes no more turns. **Start fresh** opens a new session on the same runtime, or for a lead, [a new lead in its folder](./leads#on-claude-code).
- **Devin is a preview.** Rho runs it in Devin Cloud. Its model list holds the models Devin offered the last Devin session on that machine's Rho, and before the first, only its default. A Devin session runs only in Bypass; picking Devin in another mode [offers it](./switching-models#devin-in-bypass). It runs only from a clean checkout whose branch is pushed. Its runs draw on your Devin plan.
- **Rho gives Devin the project's repository** from the branch's remote. A repository your Devin organization hasn't connected fails the turn, and says what to connect. An agent definition's `options: {repos: ""}` runs Devin without one.
- **The platform is the one Devin setting Rho UI shows**, in the model panel, once a Devin session has run on that machine's Rho, and only until the session's first turn. Devin's persona and organization stay at Devin's defaults; an agent definition's `options:` can set them.
- **Antigravity runs only in Plan or Bypass.**
- **[Claude Code's adapter](./claude-code-adapter) needs Node.js.**
- **A local daemon finds these programs on your login shell's `PATH`**, however you open Rho UI.
