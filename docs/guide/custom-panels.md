---
title: Custom panels
---

A custom panel shows data that a program of yours gives, such as your team's tickets, in a tab of the right panel. Open it from the list in an empty panel or from **+**.

A panel is a folder in `panels` beside the settings file: `~/.config/rho-ui/panels/<name>/` (`$XDG_CONFIG_HOME/rho-ui/panels/<name>/`) on Linux and macOS, `%APPDATA%\rho-ui\config\panels\<name>\` on Windows. It holds two files:

- **`panel.json`** names the panel and its program:

  ```json
  {
    "title": "Tickets",
    "command": ["python3", "tickets.py"],
    "icon": "ticket",
    "components": 1
  }
  ```

  `command` is the program and its arguments. No shell reads it. `./tickets` is a program in the panel's folder. `icon`, `$schema` and `components`, the version of Rho UI's components it is made for (now 1), are optional.
- **`view.tsx`** draws the data. It can be up to 1 MiB, and imports what it draws with from `rho-ui`.

Rho UI follows the folder, so a saved edit counts at once. Only add panels you trust: a panel's program runs as you. A project or a session can't add one.

## The program

Rho UI runs the program once for each call, in the panel's folder, with the call's name as the last argument and one line of JSON on stdin. The program prints its answer as JSON and exits.

| Call | When | stdin | Time limit |
| --- | --- | --- | --- |
| `show` | While the panel is on screen, 5 seconds after the last answer | `{}` | 20 s |
| `read` | The view asks for the details of one thing | `{"name": …, "args": …}` | 20 s |
| `act` | You do something in the panel | `{"name": …, "args": …}` | 60 s |

- **An answer** is `{"data": …}`, up to 2 MiB. The panel's data comes from `show` alone, which runs again right after each `act`.
- **An error** is `{"error": "…"}`, in words for you. A program that exits with another status than 0 fails with its last line on stderr.
- **An `act` is never sent twice.** If its answer gets lost, the panel says that it isn't known whether it was done.

If a call takes too long, prints too much or nobody waits for it any more, Rho UI ends the program and what it started (on Windows, only the program). A program that exits may leave something running, such as a browser it opened. Give that an output of its own, or the call takes a second longer. If the app quits during a call, the program finishes by itself.

[The example](https://github.com/matthewyjiang/rho-ui/tree/main/examples/panels/tickets) lists tickets, and its program, in Python, keeps a note for each.

## In a browser

With [`rho-ui serve`](./browser), panels come from the folder on the server's machine, and their programs run there. When the page closes, `show` and `read` end, and an `act` goes on until it is done or its time is over. What you choose in a panel, such as a filter, is kept with the server's Rho UI. If the app there is open too, each shows the other's choices once it starts again, and the last one counts. A page opened from a [guest link](./guest-links) has no custom panels.
