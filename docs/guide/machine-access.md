---
title: What a linked machine may do
---

Each machine decides what each machine [linked](./linked-machines) with it may do **on it**, and enforces it. It reads as a sentence: "mac may start sessions here, up to Bypass, in any folder."

![Each side of a link, in its own column](/shots/machines-link.webp)

- **Start and talk to sessions.** On, the other machine's agents may start sessions here, and prompt, steer, cancel and answer them. Off, they may only list, read and wait for them.
- **Most permissive mode.** A session the other machine starts here opens in the lower of the mode it asked for and this one.
- **Folders.** Any folder, or only the folders you name, each with everything under it. To stop a machine starting sessions, turn sessions off.

**A new link allows Bypass in any folder, both ways**, so work you hand to another machine never stops for an approval. That trusts the other machine's agents as far as your own: lower it wherever that's too much.

## Where you change it

Only the machine that keeps a side can change it. Rho UI shows each side under **On** its keeper, and changes it only while it reaches that machine: not while it is asleep, or before you add it to Rho UI. In a terminal there, `rho machines allow` changes it too.

A change applies to the other machine's next call, and shows on the other side once the two are connected.

## What it never allows

- **Only sessions.** A link never gives terminals, files, settings, secrets or pairing. Only a person links, unlinks, renames, or changes what a machine may do.
- **No chains.** A session another machine started here, and the sessions it starts, reach this machine's sessions only.
- **Folders limit where sessions work, not what is read.** The other machine still lists and reads every session here, and a session's tools aren't fenced into its folders.
- **Raising a session above the cap** keeps the other machine's prompts out until it is lowered, but not yet its steers.

An approval a session started from another machine needs waits for a person on the machine it runs on.
