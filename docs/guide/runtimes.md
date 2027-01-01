---
title: Claude Code, Antigravity and previews
---

A session can run on Claude Code, Antigravity, Devin or Kiro instead of Rho's own loop. In the model picker, **In Rho** uses your provider sign-ins. **In other agents** uses the chosen agent's own account on the session's machine.

## Starting with an agent

If you installed an agent while Rho was running, reopen the model picker. For missing programs, Rho checks the machine's current `PATH` (the login shell's on Linux and macOS).

First-run setup can continue with an agent already there. Rho UI remembers it on this device, and new sessions there start on it while its Rho has no model. Leads do on Claude Code alone.

Until an agent signs in, its turns fail. Sign in to Claude Code or Antigravity under **Settings → Runtimes** on the chosen machine. Signing Claude Code out in Settings also signs it out outside Rho, while keeping your sessions. **Installed** doesn't mean you're signed in. Checking Antigravity can renew its login, so opening Settings doesn't check it. Or use a terminal on that machine:

```bash
claude-agent-acp --cli auth login
# If you installed it from Rho UI:
~/.rho/runtimes/claude-agent-acp/bin/claude-agent-acp --cli auth login
rho login antigravity
```

To add a provider, sign in under **Settings → Models → Providers**, then pick one of its models in a new session. Once you set Rho's conversation model under **Models → Defaults**, new sessions start on Rho.

Under **Settings → Runtimes**, each agent has its own default model and options for new sessions on that machine, without making new sessions start there. Some choices appear only after a first run. Explicit session or agent settings win, and unavailable saved values fall back to the program's default.

## How they differ

- **A session on another runtime stays there.** Its picker lists only its own runtime's models. A Rho session can [switch to another runtime](./switching-models#switching-to-claude-code-or-antigravity), but not back.
- **Antigravity's model list can be out of date.** It holds the models Antigravity offered the last time Rho opened a session on it, and before its first session only its default. A Rho session's picker asks Antigravity for them the first time it opens after Rho UI connects. Refreshing the model lists asks it again.
- **Claude Code keeps the conversation.** Rho can't rewind, fork or compact it, and the session has no side chats, History, Context or Hooks. It takes text only, with no attachments, and reaches only the directories it opened with. Reasoning and fast mode are the runtime's to set. A message sent while a turn runs waits for its end.
- **Its copy of the conversation can go.** Claude Code keeps it on the machine the session ran on. Once gone, the session takes no more turns. **Start fresh** opens a new session on the same runtime, or [a new lead](./leads#on-claude-code).
- **[Devin](./devin) and [Kiro](./kiro) are previews.** Switch them on under [**Settings → General → Experimental**](./settings#experimental).
- **Antigravity runs only in Plan or Bypass.**
- **[Claude Code's adapter](./claude-code-adapter) needs Node.js.**
- **A local daemon finds these programs on your login shell's `PATH`**, however you open Rho UI.
