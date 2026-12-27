---
title: Triggers
---

A trigger sends a prompt to a session by itself: every day, every so often, once, or only when you run it. Each one belongs to a machine, and that machine's Rho runs it, whether or not Rho UI is open. **Settings → Triggers** adds and edits them. Agents can add them too.

- **Rho has to be running.** Whatever came due while it was off runs once when Rho is back.
- **Each run starts a new session, or goes to one you pick.** A run waits while its session is busy. Deleting the session deletes the triggers that run in it.
- **Daily times are the machine's.** **Every day** goes by the clock of the machine the trigger is on. A date you pick for a one-time trigger goes by the clock of the device you pick it on.
- **A name stays.** To rename a trigger, add it again and delete the old one.
- **There are limits.** A machine holds 25 triggers. Each runs at most once a minute, and 50 times in 24 hours unless you set its daily limit.

## Checks

A check is a shell command that Rho runs first. Only the lines it hasn't printed before go to the session with the prompt. When there are none, nothing is sent.

- **Print one line for each thing worth telling**, with an ID or a URL in it. A line with the current time in it is always new.
- **What it prints when you add it counts as seen.** The trigger starts with what is new from then on.
- **It has to exit with 0**, also when there is nothing to say. Rho runs a new check before it saves the trigger, for up to 60 seconds, and doesn't save one whose check fails.
- **It runs in the session's or project's folder**, on the trigger's machine.

## Triggers that run once

**Once, when a check finds something** repeats its check until that prints anything, sends the result, and is gone. Here, what the check prints at first counts as found, so it may run right away. Set **Check from** under **Advanced** to start later; Rho then doesn't try the check before it saves the trigger.

Running a one-time trigger yourself uses it up.

## Triggers an agent added

The new sessions of an agent's trigger never get a more permissive mode than that agent's session had. When you edit and save the trigger, it becomes yours and that limit is gone. Choose **Permissions** under **Advanced** to set a mode for its sessions.

An agent that a project defines itself can't be chosen for a trigger.
