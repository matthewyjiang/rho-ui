---
title: A panel's program
---

Rho UI runs a [custom panel](./custom-panels)'s program once for each call. The call is the last argument, and one line of JSON comes on stdin, in UTF-8 and with no newline at its end. The program prints its answer as JSON and exits.

| Call | When | stdin | Time limit |
| --- | --- | --- | --- |
| `show` | While the panel is on screen, 5 seconds after the last answer | `{}` | 20 s |
| `read` | The view asks for the details of one thing | `{"name": …, "args": …}` | 20 s |
| `act` | You do something in the panel | `{"name": …, "args": …}` | 60 s |

You can try it without Rho UI:

```bash
echo '{"name": "add", "args": {"title": "Water the plants"}}' | python3 todo.py act
```

## The answer

- **An answer** is `{"data": …}`, up to 2 MiB. The panel's data comes from `show` alone, which runs again right after each `act`. The other answers go to the view that asked.
- **An error** is `{"error": "…"}`, in words for whoever reads the panel. A program that exits with another status than 0 fails with its last line on stderr.
- **An `act` is never sent twice.** If its answer gets lost, the panel says that it isn't known whether it was done.

A whole program, in a shell script:

```bash
#!/bin/sh
printf '{"data": {"free": "%s"}}\n' "$(df -h / | awk 'NR == 2 { print $4 }')"
```

## Start a session

Run `rho run --detach "…"` with an empty stdin, such as `stdin=subprocess.DEVNULL` in Python or `< /dev/null` in a shell. With the call's own it refuses to start. It prints the session's id, which the view can give to [`openSession`](./panel-view#links-sessions-and-the-clipboard).

## When a call ends

- **The program exits.** What it started goes on, such as a service it keeps. Give that an output of its own, or the call takes a second longer.
- **Its time is over, or it prints too much.** Rho UI ends the program and what it started, such as `ssh`.
- **The panel is hidden.** A `show` ends the same way.
- **The panel is closed.** So does a `read`. An `act` goes on until it is done or its time is over.
- **The app quits.** The program finishes by itself.

## Windows

- `python3` is often called `py` there. Name the program for Windows in `"windows"`.
- A `.cmd` file in the panel's folder is `"windows": ["./builds.cmd"]`. The call is its `%1`.
- No console window opens.

## From another computer

The program can ask another computer over SSH: `"command": ["ssh", "robot", "panel/battery"]`. Use a key that needs no password, as nobody can type one.
