---
title: Where things are kept
---

## Rho UI

| What | Linux and macOS | Windows |
| --- | --- | --- |
| Settings | `~/.config/rho-ui/settings` | `%APPDATA%\rho-ui\config\settings` |
| [Custom themes](./custom-themes) | `~/.config/rho-ui/themes/` | `%APPDATA%\rho-ui\config\themes\` |
| [Custom panels](./custom-panels) | `~/.config/rho-ui/panels/` | `%APPDATA%\rho-ui\config\panels\` |
| What it remembers: projects, the sidebar's layout and filter | `~/.local/state/rho-ui/state.sqlite3` | `%APPDATA%\rho-ui\state\state.sqlite3` |
| Copies of remote files opened in a local app, deleted after a day | `~/.cache/rho-ui/opened/` | `%LOCALAPPDATA%\rho-ui\cache\opened\` |

On Linux and macOS these follow `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and `XDG_CACHE_HOME` when set. Pinned, settled and snoozed marks aren't here: each machine's Rho daemon keeps them.

## Rho, on each machine

Sessions are Rho's, kept in Rho's home, `~/.rho` unless `RHO_HOME` says otherwise.

| What | Where |
| --- | --- |
| Rho's settings | `~/.rho/config.toml` |
| Credential file, when Rho uses one | `~/.rho/credentials/secrets.json` |
| Your hooks | `~/.rho/hooks.toml`; a project's in its `.rho/hooks.toml` |
| Your plugins | `~/.agents/plugins`; a project's in its `.agents/plugins` |
| Clone folder for projects | `~/.rho/projects`, unless set in **Settings → Machines** |
| A lead's folder | `~/.rho/leads/<name>/` |
| A **No project** session's folder | `~/.rho/scratch/<name>/` |
