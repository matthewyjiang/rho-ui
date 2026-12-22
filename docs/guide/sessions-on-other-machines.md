---
title: Sessions on other machines
---

Once two machines are [linked](./linked-machines), an agent on either can start and drive sessions on the other with Rho's `sessions` tool, within [what that machine allows](./machine-access). Ask in plain words, such as "run the macOS tests on mac".

- **`machine` names the other machine** as `rho machines` lists it on the agent's machine, and the workspace is a folder there. The session comes back as `mac:<id>`, which every other action takes; a bare id is on the agent's own machine. Listing with `"*"` lists every machine's sessions.
- **A call to a machine whose link is down fails at once**, saying why. Nothing waits for it to come back.
- **It counts as a child session** toward its starter's 64 running sessions and how deep sessions nest. Its turns wait in the other machine's [agent budget](./child-session-settings). Two sessions that didn't start each other may prompt each other in reply 20 times by default, across machines too, until a person prompts one of them.

## In the session list

![A search result for a worker running on the mac](/shots/sessions-on-mac.webp)

The starter’s **Agents** tab lists the [child session](./child-sessions). Searching for the child shows it with the machine it runs on. The mark adds a moon while that machine is asleep, "unreachable" while it can't be reached, and "detached" once the machines were unlinked.

- **Add the machine to Rho UI to open its sessions.** Without it, the starter's machine still lists each such session as last heard of, so the family stays whole, but Rho UI can't open it, and what it shows may be long over. A [lead](./leads) there shows as its starter's child until then.
- **One session, one row**, even when Rho UI reaches both machines.

A session an outside agent started through a machine's MCP server, such as Grok or Claude Desktop calling `rho mcp serve` on node0, has no starter session. The session appears in the inbox under its own title, with the client name and the machine where it runs. The [group actions](./session-families) apply to sessions started with the same token on node0.

## Hearing back

The session on the other machine tells its starter how things went, as a child session on one machine does:

- the starter hears how each turn it started or prompted ended, and what the session reports;
- a question the session asks goes to its starter, which may answer it, unless a person answers first;
- a session that prompted it without starting it hears how that turn ended, never a report.

Each arrives **exactly once**, even across a dropped link, a sleeping machine or a restart. See [what happens to work](./machine-states#what-happens-to-work).
