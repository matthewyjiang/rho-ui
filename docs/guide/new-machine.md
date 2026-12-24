---
title: Setting up a new machine
---

Once **Add machine** connects to a machine, it offers to link it with your others and to copy your settings to it. Do both, one or neither, or leave: what isn't finished waits on the machine's page in **Settings → Machines**, also after Rho UI restarts.

It takes another connected machine to copy from and link with: this one, or in [a browser](./browser) the server's.

## Links

The new machine is [linked](./linked-machines) with that machine first, then with each machine it's linked with and the others in Rho UI. Agents on two linked machines get full access to each other: they can start sessions there in any folder, without asking. Change it afterwards, in [What a linked machine may do](./machine-access).

- **A restricted machine isn't linked.** If you lowered what one machine may do on another, the new machine isn't linked past that. Link the two yourself if you want them to reach each other.
- **A machine that's asleep** is linked once it's awake while Rho UI is open.
- **A machine without Tailscale or NetBird** can't be linked until it's on one of them.
- **Unlinking the new machine** from the one it was linked with first ends what was still to come.

## Settings

The copy is the one [Copy settings…](./machines#copying-settings) makes, once, with the same limits. Some items start unchecked, in **Choose items…**:

- What would let agents on the new machine do more without asking: a more permissive permission mode, or another model to decide in Auto.
- What belongs to one machine, such as the shell.
- What would remove something from the new machine, or replace its own instructions or prompt templates.

If the copy stops part way, what was copied stays, and **Retry** copies the rest. **Revert**, in **Copy settings…**, undoes it.

A login, or a key that comes from an environment variable, can't be copied. Sign in on the new machine instead, from the list at the end.
