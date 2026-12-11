---
title: What a linked machine may do
---

Each machine decides what each machine [linked](./linked-machines) with it may do **on it**, and enforces it. It reads as a sentence: "mac may start sessions here, up to Bypass, in any folder."

![Each side of a link, in its own column](/shots/machines-link.webp)

- **Start and talk to sessions.** On, the other machine's agents may start sessions here, and prompt, steer, cancel and answer them. Off, they may only list, read and wait for them.
- **Most permissive mode.** A session the other machine starts here opens in the lower of the mode it would otherwise run in and this one.
- **Folders.** Any folder, or only the folders you name, each with everything under it. To stop a machine starting sessions, turn sessions off.

**A new link allows Bypass in any folder, both ways**, so work you hand to another machine never stops for an approval. That trusts the other machine's agents as far as your own: lower it wherever that's too much.

## Where you change it

What a machine allows is kept on it, so Rho UI changes it only while it reaches that machine: not while it is asleep, or before you add it to Rho UI. In a terminal there, `rho machines allow` changes it too.

Each change sets only the part you changed, and leaves the rest as the machine keeps it, including a change made there meanwhile. A mode a newer Rho added shows as set by a newer Rho, and stays as it is while you change the rest.

A change applies to the other machine's next call.

## What it never allows

- **Only sessions.** A link gives no terminal, file, settings, secret or pairing access of its own. But a session it starts runs with this machine's environment and credentials, so its tools reach what yours do. Only a person links, unlinks, renames, or changes what a machine may do.
- **No chains.** A session another machine started here, and the sessions it starts, reach this machine's sessions only.
- **Folders limit where sessions work, not what is read.** The other machine still lists and reads every session here.
- **Raising a session above the cap** keeps the other machine's prompts out until it is lowered, but not yet its steers.

An MCP client of another machine's `rho mcp serve` whose token names this machine reaches it as that machine's agents do, and no further.

An approval a session started from another machine needs waits for a person, in Rho UI or Rho, on the machine it runs on.
