---
title: Rho versions
---

Rho UI [requires Rho 4](./requirements). [Update Rho](./update-rho).

[Older versions (3.1–3.20)](./versions-older).

| Rho | New in Rho UI |
| --- | --- |
| 3.22 | [File uploads](./attachments#files-on-another-machine) to sessions on another machine, [usage limits](./limits) and [CLIProxyAPI quota](./providers#cliproxyapi-quota). |
| 3.23 | [CLIProxyAPI setup](./providers#setting-up-a-provider) and local quota monitoring. |
| 3.24 | [Usage history](./limits#usage-history) across machines. |
| 3.25 | [Conversation exports](./sessions#conversation-exports). |
| 3.26 | Plan-weighted estimates for [CLIProxyAPI subscription limits](./limits) on desktop. |
| 3.27 | [Guest links](./guest-links) hosted by the session machine. |
| 3.28 | Installing [Claude Code's adapter](./claude-code-adapter) from the model picker or first-run setup. Projects keep their names, branches and icons alongside projects from other systems. [Copying settings](./machines#copying-settings) copies an MCP server's stored secrets. [Notifications](./notifications) only for turns you wait on. Previously, all main turns and no child turns. |
| 3.29 | Commenting on, merging, and marking pull requests ready or draft. **Settings → Git → Source control**. [GitHub Enterprise and other forges](./source-control). **Settings → Agents → Prompts**, for your [global instructions and prompt templates](./prompts), which [copying settings](./machines#copying-settings) copies too. [No cap](./child-session-settings#the-agent-budget) on concurrent agents. |
| 3.30 | [**Child sessions**](./child-session-settings) in a session on Claude Code. [Leads on Claude Code](./leads#on-claude-code). [Signing in to Claude Code or Antigravity](./runtimes#starting-with-an-agent) from Rho UI. |
| 3.31 | **Settings → Agents → [Skills](./skills)**. [Per-model prompts](./prompts#per-model-prompts). [Deleting a worktree](./worktrees#deleting-a-worktree) that isn't clean or merged. |
| 3.32 | [Kiro](./kiro). It and Devin need [switching on](./settings#experimental). [Editing files](./files-and-changes). **Conflicts** and **Ready to merge** on [pull requests](./pull-requests). Turn ticks for every turn, after Rho UI starts and in a session opened while it works. An edit's changed lines in a reopened session Rho 3.32+ ran. |
| 3.33 | [Sections in forms](./replies) that open in place. [Trusting projects' hooks](./project-trust#hooks). Live inheritance of [child session settings](./child-session-settings). [Triggers](./triggers). Merging [multi-repository PRs](./pull-requests). PRs of [a folder's repositories](./pull-requests). [Multi-repository changes](./files-and-changes). [Sync settings](./sync-settings). Earlier turns' endings. |
| 3.34 | [Automatic compaction](./settings#rho). [Suggested next message](./suggested-message). |
| 3.35 | [AWS Bedrock](./providers). **Settings → Bots**, with Discord. [Guest page downloads](./guest-links). [Pull request changes](./pull-requests). [Per-hook errors](./hooks). Trigger [daily limits](./triggers). |
| 3.36 | [Multiple bots](./bots). Discord channel avatars. [Work approval and leads](./settings#work-requests-in-discord). [Triggers](./triggers): one-time, agent, permissions. |
| 3.37 | [Messages after the turn](./steering#after-the-turn). [Discord: web, shell, post approval and default mode](./settings#work-requests-in-discord). A bot looking things up in its whole [Rho chat](./bots) for a channel, command output and files included. Links to [any pull request](./pull-requests). [PR artifacts](./pull-requests). |
| 3.38 | [**Shell access**](./settings#work-requests-in-discord) on macOS and Windows 11. Discord: your messages on the right, leads' tasks without prompt text. [Custom ordering](./session-list). |
| 3.39 | [Your answers](./replies) paired with their questions. [Steers](./steering) kept until the agent reads them. |
| 3.40 | [Bots](./bots): their own look, also in Discord; reactions and replies in your private chat. [Files](./attachments#files-on-another-machine) sent to another machine keep their names. |
| 3.41 | [Auto](./child-session-settings) for sessions on Claude Code. |
| 3.42 | A subagent's approvals in the session that started it. [Steering](./steering) Antigravity. |
| 3.43 | Switching an open [lead](./leads#on-claude-code) to Claude Code, and [sessions on Claude Code back to Rho](./switching-models#switching-to-claude-code-or-antigravity). |
| 3.44 | Names and live output for [background work](./background-work). [MCP key](./mcp-keys) status. [Limits](./limits) in a paired browser. [Forms](./replies) kept after reconnecting. |
| 3.45 | [Per-runtime defaults](./runtimes#starting-with-an-agent). Claude Code [account status and sign-out](./runtimes). [Extensions](./project-trust#extensions). |
| 3.46 | [Agent discovery](./runtimes) after `PATH` changes. Managing [extensions](./project-trust#extensions). [Ordering leads](./session-list). [Betas](./releases). |
| 4.0 | [**Shared**](./shared). Live [hook changes](./hooks#when-a-change-applies). |

To [add linked machines](./adding-linked-machines) without a code, the first machine needs Rho 3.32, the others 3.19.

**Updates** lists older versions.
