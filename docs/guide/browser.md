---
title: In a browser
---

Rho UI also runs in a browser tab. `rho-ui serve` runs on the machine you want to reach and does there what a browser can't: open the daemon's socket and run programs. The page works as the desktop app on that machine would. It shows that machine's sessions and your remote machines', the same views, terminal included, and the same settings and state, shared with the desktop app.

## Start it

A Rho UI [release](./install) for Linux or macOS has the web app inside it:

```bash
rho-ui serve [--port PORT] [--bind ADDRESS]
```

On macOS, the install script links `rho-ui` into `~/.local/bin`; for an app you installed by hand, run the one inside it: `/Applications/Rho.app/Contents/MacOS/rho-ui serve`. A build from source needs `cargo xtask dist` for this (see [Other platforms](./install#from-source)).

The server listens on `127.0.0.1:8765` unless told otherwise. Open the URL it prints. The URL holds a token, and the server only talks to a page that has it. Each start makes a new one, so after a restart open the URL it prints then. Bound to an address other devices can reach (not loopback or `0.0.0.0`), it prints a QR code of the URL too, for a phone's camera.

## From another machine

Whoever reaches `rho-ui serve` can run anything as its user, which is why it listens on localhost. To use it from another machine, tunnel to it:

```bash
ssh -L 8765:127.0.0.1:8765 HOST
```

Then open the printed URL on your machine.

`--bind` listens on another address instead, but unencrypted: others on that network could read the token and run commands as you. Only bind to an address on a network that encrypts, such as the machine's Tailscale address.

An https proxy in front works too, and gives the browser what it allows on https alone, such as copying from a phone. Leave the server on localhost, point the proxy at it, and open the proxy's address with the printed `/#token=…` after it. With Tailscale:

```bash
tailscale serve 8765
```

Another proxy must pass on WebSockets, and the `Host` header as the browser sent it, or the page loads but can't connect. Caddy does both; nginx needs `proxy_set_header Host $http_host;` and [its WebSocket settings](https://nginx.org/en/docs/http/websocket.html).

## What differs from the desktop

- `rho-ui serve` runs on Linux and macOS, not Windows.
- The composer has no attach button, but takes a pasted image.
- Scrolling follows your browser and system, so Settings has no **Smooth scrolling**.
- In a window narrower than 720 px, as on a phone, the sidebar and the right panel open over the page. Which of them is open there isn't shared with the desktop app or other tabs.
- On a Linux server without a desktop, `rho-ui` still needs the desktop's `libxcb`, `libxkbcommon` and `libxkbcommon-x11` libraries installed to start: `sudo apt install libxcb1 libxkbcommon0 libxkbcommon-x11-0` on Debian or Ubuntu, `sudo dnf install libxcb libxkbcommon libxkbcommon-x11` on Fedora.

## Keyboard

[Shortcuts](./keys) follow the computer the browser runs on, not the server: <kbd>Cmd</kbd> on a Mac or iPad, <kbd>Ctrl</kbd> elsewhere. The browser keeps these:

- <kbd>Ctrl</kbd> or <kbd>Cmd</kbd> with <kbd>K</kbd>, <kbd>P</kbd>, <kbd>L</kbd> or <kbd>Q</kbd>, and the shortcut for going back from a child session.
- In a tab, the shortcuts for a new session, for a new terminal tab, for closing a pane and for changing tabs, and on a Mac <kbd>Cmd</kbd>+<kbd>Alt</kbd>+<kbd>Left</kbd> and <kbd>Right</kbd>. Installed as an app from the browser's menu, the page has these too.

On an address that is neither `https` nor localhost, a browser lets a page paste only with the keyboard, so a menu's **Paste** can't.
