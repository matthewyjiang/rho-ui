---
title: Devin
---

Devin runs in Devin Cloud, on your Devin plan. It is a preview, not yet tested with a Devin account. Switch it on under [**Settings → Experimental**](./settings#experimental).

Install the Devin CLI on the session's machine, and sign in there:

```bash
rho login devin
```

- **It runs only in Bypass.** Picking Devin in another mode [offers it](./switching-models#devin-in-bypass).
- **It needs a clean checkout whose branch is pushed.**
- **Your Devin organization must have the repository connected.** To run without one, set `options: {repos: ""}` in an agent definition.
- **Its model list can be out of date** until a Devin session runs on that machine.
- **The platform can change only until the first turn**, and shows once a Devin session has run on that machine.
