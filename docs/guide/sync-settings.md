---
title: Sync settings
---

Sync settings keeps Rho's settings the same on several machines: change one for all of them, and each follows. It is a preview, and needs [Rho 3.33](./versions) on every machine that takes part.

Switch it on under [**Settings → General → Experimental**](./settings#experimental), then choose **Set up…**. **Machines → Advanced → Sync settings…** takes you to the same place. For a one-time transfer, use [Copy settings…](./machines#copying-settings) instead.

## Setting it up

Rho UI compares the machines you tick. Settings that match are synced from then on. For each one that differs, choose a value for all the machines, or **Keep separate**. Nothing changes until you confirm the list of changes.

- **A machine that is asleep can't be compared.** Add it later under **Edit…**.
- **A machine with a [restricted link](./machine-access), or none, starts unticked.** Tick it to give it the same settings now. Later changes reach it only once the link lets both sides do everything.

## What syncs

Choose **All machines** in Settings to see only shared settings. Each machine keeps its own shell and [agent budget](./child-session-settings#the-agent-budget). Sign-ins, API keys, MCP servers, hooks, skills, prompts and global instructions don't sync.

Machines pass changes on to each other directly, so they must be [linked](./linked-machines). A change waits for a machine that is asleep. Rho UI doesn't have to be running.

## Changing a setting

A change under **All machines** applies to every machine taking part. Changing a shared setting with one machine selected creates an **override**: that machine keeps it, whatever changes for the others, until you remove it.

When a setting was changed on two machines that couldn't reach each other, that is a **conflict**. Each keeps what it has until you pick a value.

## When a machine doesn't follow

- **Approval required.** A change that lets agents do more, such as a looser permission mode, waits on each other machine until you approve it for that machine.
- **Not signed in.** A model waits until the machine is signed in to its provider.
- **Rho update required.** The machine's Rho is too old for the setting.
- **A setting changed on that machine alone**, as in its `config.toml`, stays as it is there.

## Stopping

The switch is on while machines sync, even if you set them up in another Rho UI. Switching it off stops every machine. Each keeps the settings it has, and the links stay. One that is asleep stops when it wakes, and still counts as syncing until then. If it is gone for good, [unlink it](./linked-machines#unlinking) and remove it from Rho UI.

For seven days after a machine started, **Restore previous settings…** also puts back what it had before. A setting that changed since, or that Rho can't safely put back, stays as it is, and Rho UI names it. A machine that is asleep can't be restored later: it keeps its current settings.
