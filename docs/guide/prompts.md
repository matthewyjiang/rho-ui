---
title: Instructions and prompt templates
---

**Settings → Prompts** edits two things that machine's Rho reads for every project: your global instructions, `~/.rho/AGENTS.md`, and your prompt templates, the files in `~/.rho/prompts/`. Both stay in your home folder there, even when `RHO_HOME` moves the rest of Rho's data.

## Global instructions

Rho adds this file to what each session's agent is told, along with any `AGENTS.md` of the project.

- **New sessions** use a change at once.
- **An open session on Rho** keeps the text it opened with. It picks up the change only once Rho has unloaded it, a minute or two after its last turn with no app showing it, and you open it again.
- **An open Claude Code session** gets the change with your next message.

Deleting the file works the same way: open sessions on Rho may keep the old text. Saving an empty box keeps the file, with nothing in it.

## Prompt templates

A template is a prompt you send by name: `/prompt:review` sends the text of `review.md`. A change applies the next time you use it, in open sessions too.

- **Names** use letters, numbers, `-` and `_`, and can't be the name of one of Rho's own commands. Upper and lower case count as the same name.
- **Arguments** are the words after the command. `$1` and `$2` take one each, and `$ARGUMENTS` takes them all. A template with none of these gets the words added at its end.
- **Only sessions on Rho expand them.** Claude Code, Antigravity and Devin sessions don't list templates, and get `/prompt:review` as you typed it.

When several templates share a name, the first of these is used:

1. the one in that machine's `config.toml`, under `[prompt_templates]`, which Settings shows but doesn't change
2. the project's, in its `.rho/prompts/`, which needs no [trust](./project-trust)
3. yours, in `~/.rho/prompts/`; of two files there, `review.txt` before `review.md`

A template of yours that isn't used is marked **Overridden**. What a project overrides depends on the [project Settings shows](./project-trust#which-project-settings-shows). A file Rho can't use at all, such as one with a space in its name, is listed under **Skipped files**.

## When the file changed meanwhile

If a file changed after you opened it, Rho doesn't save over it. **Load new version** replaces your text with the file's. **Overwrite** replaces the file with your text. The same goes for [agent files](./agent-definitions) and the [hooks file](./hooks).
