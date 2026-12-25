---
title: What a browser can't do
---

Rho UI [in a browser](./browser) has the desktop app's views and controls, except for these.

## Only in the desktop app

- PDF previews work only in the desktop app.
- Machines reached over a [WebSocket bridge](./machines#over-its-websocket-bridge) work only in the desktop app, which keeps their tokens in your keychain.
- Change a WebSocket bridge's address in the desktop app on the server's machine.
- A browser can't open files in your computer's apps or folders. [Download](./file-links#opening-in-another-app) the file instead.
- A browser can add a [custom theme](./custom-themes), but to change or remove one, use the themes folder on the server's machine.
- Scrolling follows your browser and system, so Settings has no Smooth scrolling.

## What the browser limits

- [Browsers on iPhone and Chrome on Android](./notifications#in-a-browser) don't let a page send notifications.
- The browser keeps [some shortcuts](./browser#keyboard) for itself.
- On an address that is neither https nor localhost, Paste in a menu doesn't work, but the keyboard's does.
- On an address that is neither https nor localhost, only Chrome and Edge can copy an image.
- An animated WebP shows only its first frame.
- Which [videos in replies](./attachments#videos-in-replies) play depends on the browser, so the page and the desktop app may not play the same ones.
- On a phone, [signing in to an MCP server](./mcp-sign-in) fails if the phone closes the connection while you approve. Finish it on a computer.

## Text and touch

- Screen readers can't read the page.
- Chinese, Japanese, Korean, Arabic, Hebrew, Hindi and Thai text shows as boxes.
- An input method's list of words opens in the window's top left corner, not at the cursor.
- On a touch screen, you can't drag the edge of the sidebar or the right panel, or zoom a picture with two fingers.
