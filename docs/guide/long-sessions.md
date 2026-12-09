---
title: Long sessions
---

Rho UI loads a long session in pieces, so opening one stays fast:

- **A session opens at its newest turns**, about 64 KiB of them, and loads older ones as you scroll up.
- **Big output on a remote machine loads when you open it.** A step's output, image or diff of 16 KiB or more comes only once you open the step, and [Find](./find) searches it only after that.
- **Output over about 16.7 MB can't be loaded** from another machine.
