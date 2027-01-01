---
title: Older Rho versions
---

What Rho 3.1 to 3.20 added in Rho UI. For later releases, see [Rho versions](./versions).

| Rho | What it adds in Rho UI |
| --- | --- |
| 3.1 | Sessions on a machine reached over ssh. |
| 3.4 | Pull requests in the panel. |
| 3.5 | Side chats. |
| 3.6 | The Context view. Search across every session. |
| 3.7 | A step that acts on another session links to it. |
| 3.8 | The Hooks view. Reconnecting by itself after every daemon restart. An older daemon waits for **Reconnect** unless Rho UI knew of the restart. |
| 3.9 | Edit, retry, branches, **History** and [rewind](./rewind). The agent asking you for [MCP server keys](./mcp-keys). Restarting a busy remote daemon. |
| 3.10 | Sessions on Claude Code or Antigravity. The agent's browser, in a Rho built with it. Subagents under their session. A child session past the agent budget waits for a slot rather than failing. Updating Rho on Windows without a terminal, except Cargo and mise installs. Rho UI's first-run setup, as Rho starts with no model. |
| 3.11 | Child sessions on Claude Code or Antigravity, chosen under **Child sessions**. A question a child session asks goes to its starter first, and doesn't count as needing you. A message with attachments [steers](./steering) a running turn. Files, Changes and file links. Browsing folders to add a project, and cloning one. Leads and **No project**. Branches and project icons in the sidebar. Pull request comments, merges and pictures. The daemon updating Rho itself. A bridge that carries files, git and pull requests. The agent's browser laid out at the panel's size while you drive it. |
| 3.12 | The terminal. `rho daemon bridge setup` and one-time pairing strings. Paired devices. A bridge that carries the terminal. **Update** on a machine shows only when a newer Rho is out. A question a child session's starter leaves unanswered passes up to the session the starter reports to. |
| 3.13 | An orchestrator counts as done once it reports done with all its pull requests merged. A message from another session, or one Rho wrote, shows apart from yours. |
| 3.14 | Done status. Background work that ended while Rho UI was closed. |
| 3.15 | **Settings → Agents → Your agents**. |
| 3.16 | [Handoffs](./switching-models#handoffs) when a session switches models. A Scoop install on Windows updates without a terminal. The agent asking you for a [secret](./secrets) its commands use. [Linked machines](./linked-machines), on both machines. Turning a machine's bridge on from **Pair device…**, on Windows from 3.19. |
| 3.17 | [Switching a Rho session to another runtime](./switching-models#switching-to-claude-code-or-antigravity). Changing [what a linked machine may do](./machine-access) part by part. |
| 3.18 | [Devin](./devin). Reasoning levels for [child sessions](./child-session-settings) and a waiting [switch](./switching-models). [MCP sessions](./sessions-on-other-machines#in-the-session-list), and a machine's MCP server and clients under **Settings → Machines**. |
| 3.19 | [Commands added mid-session](./commands). [Signing an MCP server in](./mcp-sign-in) with OAuth. [Adding every linked machine](./adding-linked-machines). [Every linked machine at once](./every-linked-machine): linking a new machine with them, vouched devices, and revoking or removing on all of them. Revoking [tokens](./machines#over-its-websocket-bridge) on removal. Devin's [platform](./devin), and Rho choosing Devin's repository. A new session on Devin or Antigravity opening in the mode set in it. |
| 3.20 | [Devin in Bypass](./switching-models#devin-in-bypass) for new sessions. |
