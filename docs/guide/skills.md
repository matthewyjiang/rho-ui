---
title: Skills
---

A skill is a folder with a `SKILL.md` in it: instructions an agent loads when a task calls for them, or when you type `$` and the skill's name. **Settings → Agents → Skills** lists every skill that machine's Rho finds for a session in the [project it shows](./project-trust#which-project-settings-shows), those it doesn't use included, and why.

## Which one is used

When several skills share a name, Rho uses the first of these. The others are marked **Overridden**.

1. Rho's built-in skills, which nothing replaces
2. yours, in `~/.rho/skills`
3. yours, in `~/.agents/skills`, which other agents on that machine read too
4. the project's `.agents/skills`, from the session's folder up to the repository's root
5. the project's plugins
6. your plugins

A project's own skills load without trust. Those of its plugins need the plugins [trusted](./project-trust#plugins-and-agents). To stop using a plugin's skills, turn off the [plugin](./plugins).

A skill Rho can't use is under **Skipped files**. Most often its `name` isn't the name of its folder, or it has no `description`.

## What you can change

- **Your own skills, in either folder**, can be edited and deleted. New ones go to `~/.agents/skills`. Rho saves only a `SKILL.md` it would load. If the file [changed meanwhile](./prompts#when-the-file-changed-meanwhile), you choose which text to keep.
- **A skill's other files**, such as its scripts, are read-only here.
- **A linked skill**, such as one kept in your dotfiles, is read-only too. Edit it where it links to.
- **Project, plugin and built-in skills** can only be viewed.

Both folders are in your home folder on that machine, even when `RHO_HOME` moves the rest of Rho's data.

## Deleting a skill

Deleting removes the skill's folder and every file in it, for good. Rho keeps no copy. If anything in the folder changed after you were asked, nothing is deleted. Deleting a linked skill removes only the link. Rho refuses to delete a folder it can't read all of. If a linked skill leads into the folder you delete, Rho asks you to delete that link first.

## When a change applies

- **`$name`** loads a new or edited skill at once, in open sessions too.
- **An open session's agent** isn't told of a new skill, or of a changed description, until the session is opened again. It keeps the list it opened with, though a skill it loads has its newest text.
- **A skill with `disable-model-invocation: true`** is never offered to the agent. It loads only when you type its name, which its row says.
