---
title: Notifications
---

While Rho UI's window doesn't have the focus, a session sends a desktop notification when it starts to need you, for a question or an approval, and when its turn ends. Nothing is sent while the window has the focus.

- Sessions that notify within two seconds of each other share one notification. Clicking it opens the session, the ones that need you first.
- Sessions on remote machines notify the same way.
- The window's title counts the sessions that need you or are Done, as `(2) Rho`, so a taskbar or window switcher shows it. On macOS the count also shows on the Dock icon, and the icon bounces once with each notification. On X11 the window is marked urgent until you focus it.
- **Settings → Notifications** turns them off, or keeps them to sessions that need you.

## What each OS allows

- **macOS** shows notifications only for the installed `Rho.app`, not a binary run from a terminal, and asks you to allow them the first time.
- **Linux** sends them to your desktop's notification server over D-Bus, on Wayland and X11 alike. Whether clicking one also raises the window is up to the compositor. On Wayland, GNOME and KDE may only mark Rho UI as wanting attention, but the session is open when you switch to it.
