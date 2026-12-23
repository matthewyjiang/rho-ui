---
title: Rho versions
---

Rho UI works with Rho 3 or later, and leaves out what a machine's Rho is too old for, or says to [update it](./update-rho).

For Rho 3.1 to 3.11, see [Older Rho versions](./versions-older).

| Rho | What it adds in Rho UI |
| --- | --- |
| 3.12 | The terminal. `rho daemon bridge setup` and one-time pairing strings. Paired devices. A bridge that carries the terminal. **Update** on a machine shows only when a newer Rho is out. A question a child session's starter leaves unanswered passes up to the session the starter reports to. |
| 3.13 | An orchestrator counts as done once it reports done with all its pull requests merged. A message from another session, or one Rho wrote, shows apart from yours. |
| 3.14 | Done status. Background work that ended while Rho UI was closed. |
| 3.15 | **Settings → Agents**. |
| 3.16 | [Handoffs](./switching-models#handoffs) when a session switches models. A Scoop install on Windows updates without a terminal. The agent asking you for a [secret](./secrets) its commands use. [Linked machines](./linked-machines), on both machines. Turning a machine's bridge on from **Pair device…**, on Windows from 3.19. |
| 3.17 | [Switching a Rho session to another runtime](./switching-models#switching-to-claude-code-or-antigravity). Changing [what a linked machine may do](./machine-access) part by part. |
| 3.18 | [Devin](./runtimes). Reasoning levels for [child sessions](./child-session-settings) and a waiting [switch](./switching-models). [MCP sessions](./sessions-on-other-machines#in-the-session-list), and a machine's MCP server and clients under **Settings → Machines**. |
| 3.19 | [Commands added mid-session](./commands). [Signing an MCP server in](./mcp-sign-in) with OAuth. [Adding every linked machine](./adding-linked-machines). [Every linked machine at once](./every-linked-machine): linking a new machine with all of them, vouched devices, and revoking or removing on all of them. Devin's [platform](./runtimes), and Rho choosing Devin's repository. A new session on Devin or Antigravity opening in the mode set in it, not only in Rho's. |
| 3.20 | Offering [Devin in Bypass](./switching-models#devin-in-bypass) in a new session. |
| 3.22 | [File uploads](./attachments#files-on-another-machine) to sessions on another machine, [usage limits](./limits) and [CLIProxyAPI quota](./providers#cliproxyapi-quota). |
| 3.23 | [CLIProxyAPI setup](./providers#cliproxyapi) and optional local quota monitoring. |
| 3.24 | [Usage history](./limits#usage-history) across connected machines. |
| 3.25 | [Conversation exports](./sessions#conversation-exports). |
| 3.26 | Plan-weighted estimates for [CLIProxyAPI subscription limits](./limits) on desktop. |
| 3.27 | [Guest links](./guest-links) hosted by the session machine. |
| 3.28 | Installing [Claude Code's adapter](./claude-code-adapter) from the model picker or first-run setup. A project saved on another system, whose path means nothing on this machine, no longer keeps the machine's other projects from showing their names, branches and icons. [Syncing settings](./machines#syncing-settings) copies an MCP server's stored secrets with it. [Notifications](./notifications) only for turns you wait on. Before, every main session's turn notifies, and no child session's. |
| 3.29 | Commenting on, merging, and marking pull requests ready or draft. **Settings → Source control**. [GitHub Enterprise and other forges](./source-control). **Settings → Prompts**, for your [global instructions and prompt templates](./prompts), which [syncing settings](./machines#syncing-settings) copies too. [No cap](./child-session-settings#the-agent-budget) on concurrent agents. |
| 3.30 | [**Child Sessions**](./child-session-settings) in a session on Claude Code. [Leads on Claude Code](./leads#on-claude-code). [Signing in to Claude Code or Antigravity](./runtimes#starting-with-an-agent) from Rho UI. |

[Adding linked machines](./adding-linked-machines) without a pairing code needs a Rho that accepts requests from this computer or over ssh on the machine you're adding through. Older versions, even those with one-time pairing, need an update there. Each machine you're adding needs Rho 3.19 or later.

Rho UI can identify the sessions a session started only with the Rho this Rho UI release was built against, or newer. **Updates** lists a machine whose Rho is older than that.
