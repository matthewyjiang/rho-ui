---
title: Linked machines
---

When you run Rho on more than one computer, you can **link** two of them. A link is made once, by a person, and works both ways: each machine keeps a token to reach the other and [what the other may do on it](./machine-access). Agents on either can then [start and talk to sessions on the other](./sessions-on-other-machines).

![Two linked machines on the Machines page](/shots/machines-graph.webp)

Adding a machine to Rho UI [offers to link it](./new-machine); removing one doesn't unlink it. A link lets two machines reach each other, whether Rho UI runs or not.

## Linking

In **Settings → Machines**, **Advanced → Link machines…** picks two machines, or drag from the ring on a machine's edge onto another. Rho UI first shows what each side's agents will be allowed to do.

![What each machine may do, before linking](/shots/machines-link-preview.webp)

- **Both machines must be in Rho UI and connected**, with a Rho that can link (see [Older Rho versions](./versions-older)). Until a connected machine's Rho can, the page is a list, without the graph or **Link machines…**.
- **Linking turns on each machine's bridge** on its Tailscale or NetBird address, unless it already listens. A machine with neither can't link until you connect it to one, or set its bridge up with `rho daemon bridge setup --http <address>`.
- **Keep bridges on a network only your machines reach**, such as your tailnet: a machine trusts the bridge it dials to say which machine it is.
- **Two machines link once.** While either still lists the other, linking again is refused.

For a machine that isn't in Rho UI, run `rho machines link HOST` on the other, which reaches it over ssh once, or trade a link string with `rho machines link` on each. **Add machine** doesn't take a link string.

The graph also shows machines linked with yours that aren't in Rho UI, read-only until you add them. The list leaves links out.

The graph zooms with Ctrl+wheel (Cmd+wheel on macOS) or a pinch; a plain wheel scrolls the page. Drag its empty space to pan it. Drag a machine to move it: where you put each one is kept on this computer only, and isn't synced to other machines.

![The list of machines](/shots/machines-list.webp)

## Renaming

**Rename…** renames a machine in its own Rho and in Rho UI. Machines already linked with it, and their agents, keep its old name.

## Unlinking

**Unlink…**, or `rho machines unlink` on either machine, ends the link at once. Sessions one machine started on the other stay there, [detached](./machine-states#what-happens-to-work).

![Unlinking asks first](/shots/machines-unlink.webp)

When the two aren't connected, as while one sleeps, the other learns of it once they reconnect, and shows the link as unlinked by the machine that unlinked it. Unlink it there too before linking them again.
