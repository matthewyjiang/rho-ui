---
title: Plugins
---

Agent plugins bring sessions skills, MCP servers and agent files. Each machine's Rho has your plugins, in `~/.agents/plugins`, and each project's, in its `.agents/plugins`. A project's plugins load only for sessions in that project, and only once project plugins are [trusted](./project-trust) on that machine. **Settings → Tools → Plugins** shows the plugins of [one project at a time](./project-trust#which-project-settings-shows).

- **New sessions only.** Adding, enabling, updating or removing a plugin changes what sessions opened afterwards load. Open sessions keep what they loaded.
- **Same name.** A trusted project's plugin takes the place of yours of the same name in sessions there.
- **It comes from that machine.** A path names a folder on that machine, never this one. A copy keeps the folder as it was, and a link follows its edits. A git URL, including a GitHub link to a branch or a folder, is fetched by `git` on that machine, and so is every update.
- **Private repositories need credentials git finds by itself.** git can't prompt there, and Rho refuses a URL with a password in it, so use an ssh key or a credential helper on that machine.
- **Removing** deletes the plugin's folder, or only the link to one, and keeps its data.
