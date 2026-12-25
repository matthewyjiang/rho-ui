---
title: In a browser
---

Rho UI also runs in a browser tab. `rho-ui serve` runs on the machine you want to reach and does there what a browser can't: open the daemon's socket and run programs. It shows that machine's sessions and your remote machines', the same views, terminal included, and the same settings and state, shared with the desktop app.

## Start it

A Rho UI [release](./install) for Linux or macOS has the web app inside it:

```bash
rho-ui serve [--port PORT] [--bind ADDRESS]
```

On macOS, the install script links `rho-ui` into `~/.local/bin`; in an app you installed by hand it is `/Applications/Rho.app/Contents/MacOS/rho-ui`. A build from source needs `cargo xtask dist` for this (see [Other platforms](./install#from-source)).

The server listens on `127.0.0.1:8765` unless told otherwise. Open the URL it prints. The URL holds a token, and the server only talks to a page that has it. Each start by hand makes a new one: open the URL it prints. An [update](./update-rho-ui#in-a-browser) keeps it. Bound to an address other devices can reach (not loopback or `0.0.0.0`), it prints a QR code of the URL, for a phone's camera.

## From another machine

The server listens on localhost, as whoever has its URL can run anything as its user. To open it from a laptop or a phone, see [The browser from another machine](./browser-remote).

## What differs from the desktop

- `rho-ui serve` runs on Linux and macOS, not Windows.
- Some things [work only in the desktop app](./browser-limits).
- The server's keychain keeps the token of a machine you add by [pairing code](./machines#over-its-websocket-bridge), not the page. Without one, add it over SSH.
- An open desktop app shows bridge machines at once, the rest once restarted.
- Files you attach [upload](./attachments#files-on-another-machine), even to the server’s machine. Closing the page loses unsent ones, so the browser asks first. A reload keeps pictures and text files, up to about 3 MB together.
- Notifications need your permission, and https or `localhost` ([Notifications](./notifications#in-a-browser)).
- On a phone, and in a window under 720 px, the sidebar and the right panel open over the page. Which of them is open isn't shared with the desktop app or other tabs.
- With a finger, hold where a mouse would right-click, as on a session for its menu.
- On a Linux server without a desktop, `rho-ui` needs the desktop's `libxcb`, `libxkbcommon` and `libxkbcommon-x11` libraries to start: `sudo apt install libxcb1 libxkbcommon0 libxkbcommon-x11-0` on Debian or Ubuntu, `sudo dnf install libxcb libxkbcommon libxkbcommon-x11` on Fedora or Amazon Linux 2023.

## Keyboard

[Shortcuts](./keys) follow the computer the browser runs on, not the server: <kbd>Cmd</kbd> on a Mac or iPad, <kbd>Ctrl</kbd> elsewhere. The browser keeps these:

- <kbd>Ctrl</kbd> or <kbd>Cmd</kbd> with <kbd>K</kbd>, <kbd>P</kbd>, <kbd>L</kbd> or <kbd>Q</kbd>, and the shortcut for going back from a child session. The command palette opens from the sidebar instead.
- In a tab, the shortcuts for a new session, for a new terminal tab, for closing a pane and for changing tabs, and on a Mac <kbd>Cmd</kbd>+<kbd>Alt</kbd>+<kbd>Left</kbd> and <kbd>Right</kbd>. Installed as an app from the browser's menu, the page has these too.
