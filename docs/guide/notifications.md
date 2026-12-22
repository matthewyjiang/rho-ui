---
title: Notifications
---

While Rho UI's window doesn't have the focus, a session sends a desktop notification when it starts to need you, for a question or an approval, and when a turn you wait on ends. Nothing is sent while the window has the focus.

- You wait on a turn you prompted, steered or answered a request of, in any session, a [child session](./child-sessions) too. A turn that ends with a process or subagent still running notifies once that work is done.
- A child session's turn that only agents prompted doesn't notify. Its starter reads the result.
- A main session, one listed directly in the sidebar, also notifies when a turn that only a child session's report or a watched pull request started ends, if no session under it still works, waits or watches a pull request, or if the turn failed.
- When a child session needs you, its main session notifies, and clicking opens the session that asks. A [question its starter can answer](./child-session-questions) waits until it passes to you. A lead that another session started is a main session, so it notifies for itself.
- Sessions that notify within two seconds of each other share one notification. Clicking it opens the session, the ones that need you first.
- Sessions on remote machines notify the same way.
- The window's title counts the main sessions that want you for any of these, or have a child session that does, as `(2) Rho`, so a taskbar or window switcher shows it. On macOS the count also shows on the Dock icon, and the icon bounces once with each notification. On Windows the taskbar button flashes, and on X11 the window is marked urgent until you focus it.
- **Settings → Notifications** turns them off, or keeps them to sessions that need you.

## What each OS allows

- **macOS** shows notifications only for the installed `Rho.app`, not a binary run from a terminal, and asks you to allow them the first time.
- **Linux** sends them to your desktop's notification server over D-Bus, on Wayland and X11 alike. Whether clicking one also raises the window is up to the compositor. On Wayland, GNOME and KDE may only mark Rho UI as wanting attention, but the session is open when you switch to it.

## In a browser

A [page](./browser) sends the same notifications through the browser, once you allow them in **Settings → Notifications**. The browser keeps that permission for the page's address; which sessions notify is a setting the page shares with the desktop app.

- Browsers allow notifications only over https or on `localhost`. A page opened over plain http from another address can't send any, but its tab's title still counts the sessions that want you. An [ssh tunnel](./browser-remote#an-ssh-tunnel) makes the page a `localhost` one.
- With the page open in several tabs, only the tab you used last sends them.
- Nothing comes once the page is closed, or while the browser has put its tab to sleep to save memory or power.
- Chrome on Android and browsers on iPhone don't let a page send notifications.
