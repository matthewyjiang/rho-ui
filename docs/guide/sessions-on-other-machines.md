---
title: Sessions on other machines
---

Once two machines are [linked](./linked-machines), an agent on either can start and drive sessions on the other with Rho's `sessions` tool, within [what that machine allows](./machine-access). Ask in plain words, such as "run the macOS tests on mac".

- **`machine` names the other machine** as `rho machines` lists it on the agent's machine, and the workspace is a folder there. The session comes back as `mac:<id>`, which every other action takes; a bare id is on the agent's own machine. Listing with `"*"` lists every machine's sessions.
- **A call to a machine whose link is down fails at once**, saying why. Nothing waits for it to come back.
- **It counts as a child session** toward its starter's 64 running sessions and how deep sessions nest. Its turns wait in the other machine's [agent budget](./child-session-settings). Two sessions that didn't start each other may prompt each other in reply 20 times by default, across machines too, until a person prompts one of them.

## In the session list

![A worker on the mac, under the lead on this machine](/shots/sessions-on-mac.webp)

The session folds under its starter, as a [child session](./child-sessions) does, with an "on mac" pill. The pill adds a moon while that machine is asleep, "unreachable" while it can't be reached, and "detached" once the machines were unlinked.

- **Add the machine to Rho UI to open its sessions.** Without it, the starter's machine still lists each such session as last heard of, so the family stays whole, but Rho UI can't open it, and what it shows may be long over.
- **One session, one row**, even when Rho UI reaches both machines.

A session an outside agent started through a machine's MCP server, such as Grok or Claude Desktop calling `rho mcp serve` on node0, has no starter session. On node0 it folds under a row named for the token the agent called with, such as "grok via MCP". On the machine it runs on, it lists on its own, marked "from node0 · grok" in its row and its header, by the name node0's Rho gives itself.

## Hearing back

The session on the other machine tells its starter how things went, as a child session on one machine does:

- the starter hears how each turn it started or prompted ended, and what the session reports;
- a question the session asks goes to its starter, which may answer it, unless a person answers first;
- a session that prompted it without starting it hears how that turn ended, never a report.

Each arrives **exactly once**, even across a dropped link, a sleeping machine or a restart. See [what happens to work](./machine-states#what-happens-to-work).
