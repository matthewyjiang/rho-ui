---
title: Adding every linked machine
---

In the desktop app, you can add a machine [linked](./linked-machines) with this computer or with a machine you reach over ssh. You don't need a pairing code. Look under **Settings → Machines → Add machine → Linked machines** or select the machine in the graph or list. [In a browser](./browser), add it over SSH instead.

**Adding a machine gives Rho UI full control of it.** A link alone only lets agents work with sessions, within [the access each machine allows](./machine-access). Adding doesn't change that access.

If you're pairing with a machine by one-time code, **Also add the machines … is linked with** is checked by default. This adds its direct links too, not the machines beyond them. A machine added this way can't introduce Rho UI to more machines.

- Each machine makes its own token for this Rho UI. Revoking one token leaves the others alone.
- Both machines must accept connections. If the first doesn't, Rho UI asks before turning this on. It stays on after a restart. Only paired devices and linked machines get in. If the other machine isn't accepting connections, turn them on there, then reopen **Add machine**.
- Rho UI reaches each machine directly, even if you reach the first machine over ssh. If only the linked machines share a network, connect this computer to it too.
- Machines already in Rho UI are left alone.

## When a machine isn't added

- **Asleep, unreachable or connecting**: Rho UI adds the machine when its link comes online. It remembers which machines you're waiting for even if you quit.
- **Update Rho**: update it on the machine named in the message (see [Rho versions](./versions)). Rho UI tries again once the machines reconnect.
- **Limited access** or **devices not accepted**: the machine you're adding restricts the first machine's access or has turned off [vouched devices](./every-linked-machine#vouched-devices). While Rho UI stays open, it tries again if the machine starts accepting devices through that link. To keep the restriction, use a code from the machine you're adding.
- **Code expired**: Rho UI asks for a fresh code once by itself. **Retry** asks again.
