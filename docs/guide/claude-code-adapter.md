---
title: Claude Code's adapter
---

Rho runs Claude Code through its adapter, `claude-agent-acp`, on the session's machine. The adapter needs [Node.js](https://nodejs.org) there.

**Install**, which Rho UI offers in the model picker, in [first-run setup](./getting-started#first-run) and wherever it says that the adapter is missing, puts a copy for Rho alone, about 400 MB, in `~/.rho/runtimes/claude-agent-acp` (in `$RHO_HOME` if you set it). Your own npm packages stay as they are.

- **It isn't on your `PATH`.** To sign in to Claude Code with it by hand, run it from its folder, in a terminal on that machine:

  ```bash
  ~/.rho/runtimes/claude-agent-acp/bin/claude-agent-acp --cli auth login
  ```

  On Windows, it is `claude-agent-acp.cmd`, in the folder itself.
- **An adapter on your `PATH` comes first.** Rho uses its own copy only when there is none.
- **Rho doesn't update its copy.** To get a newer one, delete the folder and install again.
