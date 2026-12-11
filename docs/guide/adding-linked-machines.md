---
title: Adding every linked machine
---

Pairing Rho UI with one machine can add the machines it's [linked](./linked-machines) with too. When you paste a one-time pairing string in **Add machine**, **Also add the machines … is linked with** is checked: once the pairing works, the machine you paired with vouches for this Rho UI to each machine it's linked with, and Rho UI pairs with each one at its own bridge.

- **Each machine makes its own key for this Rho UI.** None of them shares the pairing string's token, so removing one machine, or revoking its token, leaves the others as they are.
- **Rho UI reaches each one directly**, at the bridge address that machine gives. A machine whose bridge this computer can't reach, such as one on a network only the linked machines share, isn't added.
- **Machines Rho UI already has** are left as they are.

## When a machine isn't added

- **Asleep**: it's added when it wakes, as long as Rho UI is open. Rho UI remembers the machines still to add when you quit, and goes on the next time.
- **Needs an update**: the machine you paired with and each other machine need a Rho that vouches (see [Rho versions](./versions)). Once a machine's Rho is updated, it's added at the next check.
- **Pair directly**: the machine doesn't take a device on another machine's word, or its link doesn't let the machine you paired with vouch for you. Pair with it by its own pairing string.
- **Its code expired**: Rho UI asks for a new one once by itself; **Try again** asks again.
