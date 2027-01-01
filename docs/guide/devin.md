---
title: Devin
---

Devin runs in Devin Cloud, on your Devin plan. It is a preview, not yet tested with a Devin account. Switch it on under [**Settings → General → Experimental**](./settings#experimental).

Install the Devin CLI on the session's machine, and sign in there:

```bash
rho login devin
```

- **It runs only in Bypass.** Picking Devin in another mode [offers it](./switching-models#devin-in-bypass).
- **It needs a clean checkout whose branch is pushed.**
- **Your Devin organization must have the repository connected.** To run without one, set `options: {repos: ""}` in an agent definition.
- **Start your first Devin session as a new session.** Until one has run on that machine, a running session can't switch to Devin, and only its default model is listed. Later the list can be out of date.
- **The platform can change only until the first turn**, and shows once a Devin session has run on that machine.
