---
title: Kiro
---

[Kiro](https://kiro.dev) is a coding agent that runs on the session's machine. It is a preview, not yet tested with a Kiro account. Until it's tested, don't rely on Plan or Supervised to stop Kiro.

Switch it on under [**Settings → General → Experimental**](./settings#experimental). Install the [Kiro CLI](https://kiro.dev/docs/cli/) on that machine, 3.9.0 or later for Plan and Supervised, and sign in there:

```bash
rho login kiro
```

- **Check that Kiro's terms allow your use.** Its [FAQ](https://kiro.dev/faq/) rules out some third-party tools.
- **Kiro may use your content to improve its service.** Its [data protection page](https://kiro.dev/docs/privacy-and-security/data-protection) says how to opt out.
- **It has no Auto or Allow edits.**
- **Plan and Supervised leave out your Kiro hooks, steering files, skills and MCP servers.** Bypass keeps them.
- **Start your first Kiro session as a new session.** Until one has run on that machine, a running session can't switch to Kiro, and only its default model is listed. Later the list can be out of date.
- **Effort can change only until the first turn**, and needs a model that takes one.
- **The transcript shows the Kiro credits each turn used.** Usage has no tokens or cost for Kiro.
