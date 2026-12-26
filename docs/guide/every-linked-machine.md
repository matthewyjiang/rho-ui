---
title: Every linked machine at once
---

From Rho 3.19 on each machine (see [Rho versions](./versions)), what you do on one [linked machine](./linked-machines) can reach every machine it's linked with: a device paired with one is paired with the rest on its word, and a device or a machine can be revoked or removed on all of them at once. It reaches the machines linked with that one, not the machines linked with those.

## Linking a new machine with all of them

Linking a machine that has no links yet with one that has some offers to link it with each of those too. Each link is its own, with the access a new link gets both ways, and is made in full or not at all. A machine that's asleep is linked once it's online while Rho UI is open, even if Rho UI restarted meanwhile; one on an older Rho, or that takes no vouched machine, isn't.

## Vouched devices

When a device pairs with one machine and asks to add the rest (as [Adding every linked machine](./adding-linked-machines) does), that machine vouches for it to each machine it's linked with. Each one that takes the vouch pairs the device with a token of its own, as if you'd paired it there.

A machine takes vouched devices while **Accept devices vouched for by linked machines** is on in its details. Turning it on lets in nothing new: a device paired with a linked machine can already reach this one through that machine's agents, and the setting only skips pairing it again. A machine you lowered a link's access for, in [What a linked machine may do](./machine-access), can't vouch to this one either way.

The devices a machine took on another's word are listed under **Vouched here**, each with the machine that vouched for it. Revoking one there revokes it on that machine only.

## Revoking a device everywhere

A device row's **Revoke ▾** has **Revoke everywhere…**, for a device that told its machine who it is as it paired, as Rho UI does. The machine you revoke it from revokes it at once, then tells each machine it's linked with to revoke it too.

- **A machine that's asleep** revokes it as soon as it wakes. Until then the device stays on the row, marked as pending on that machine, and the machine's card carries a clock.
- **A machine on an older Rho** revokes it once Rho is updated there.
- **A machine unlinked before it revoked it** never hears of it. The row says so until you dismiss it: revoke the device on that machine directly.

## Removing a machine from all of them

**Remove (machine) from all machines…**, in a machine's **⋯** menu, unlinks it on a connected machine linked with it, which tells each machine it's linked with to unlink it too. A machine that's asleep unlinks it as it wakes; until then, the machine that removed it lists it as pending. Nothing is removed from Rho UI itself.
