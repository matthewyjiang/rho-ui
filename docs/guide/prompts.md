---
title: Instructions and prompts
---

**Settings → Prompts** edits what that machine's Rho reads for every project: your global instructions, `~/.rho/AGENTS.md`, your prompt templates, the files in `~/.rho/prompts/`, and your per-model prompts, in `~/.rho/model-prompts/`. All stay in your home folder there, even when `RHO_HOME` moves the rest of Rho's data.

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
- **Only sessions on Rho expand them.** Sessions on another runtime, such as Claude Code, don't list templates, and get `/prompt:review` as you typed it.

When several templates share a name, the first of these is used:

1. the one in that machine's `config.toml`, under `[prompt_templates]`, which Settings shows but doesn't change
2. the project's, in its `.rho/prompts/`, which needs no [trust](./project-trust)
3. yours, in `~/.rho/prompts/`; of two files there, `review.txt` before `review.md`

A template of yours that isn't used is marked **Overridden**. What a project overrides depends on the [project Settings shows](./project-trust#which-project-settings-shows). A file Rho can't use at all, such as one with a space in its name, is listed under **Skipped files**.

## Per-model prompts

A per-model prompt adds to Rho's own instructions, or replaces them, in one model's sessions. Your global instructions and the project's `AGENTS.md` apply either way.

- **Only sessions on Rho use them**, from the next time one opens or switches model.
- **One model, one file.** A file names its model at its top, whatever the file is called.
- **A broken file** stops the sessions of the model it names from starting until you fix or delete it. So do two files for one model. Rho ignores a file that names no model.

## When the file changed meanwhile

If a file changed after you opened it, Rho doesn't save over it. You choose which text to keep. The same goes for [agent files](./agent-definitions) and the [hooks file](./hooks).

If the connection drops during a save, Rho UI checks the file once the machine is back.
