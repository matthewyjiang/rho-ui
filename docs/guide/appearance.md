---
title: Appearance
---

Themes and fonts are in **Settings → Appearance**. Output streaming, sending, smooth scrolling and message markers are in **Settings → General → Conversation**.

## Window position

The desktop app remembers the window's size, whether it was maximized and, where supported, its position. If you disconnect a display, Rho UI fits the window to the available desktop. On Linux, the window manager can override the position. Wayland chooses the position and may report less space at fractional scaling, so a large window can reopen smaller.

## Output streaming

**Live** shows replies and reasoning as they arrive. **Paragraph** shows text through the last blank line, even inside a code block. **Off** waits for the next message boundary: reasoning gives way to an answer, the agent calls a tool, or the response ends. Tools still appear as they run.

Changing modes reveals what has arrived so far, then applies to new text across sessions. It doesn't change generation, saved conversations or Rho's terminal settings. In the Linux and Windows desktop app, **Alt+S** in a session cycles Live → Paragraph → Off without saving. Choosing a mode in Settings replaces the temporary choice.

## Sending

With **Send with** set to <kbd>Ctrl</kbd>+<kbd>Enter</kbd>, <kbd>Enter</kbd> starts a new line, except in an open completion menu. <kbd>Ctrl</kbd>+<kbd>Enter</kbd> sends, or steers a running turn, either way. On a Mac, and in a browser on one, it's <kbd>Cmd</kbd>+<kbd>Enter</kbd>. On a phone, tap Send instead.

## Themes and scrolling

- **A theme for each mode.** Light and Dark each keep their own theme, and **System** shows the one that matches your desktop, switching when it does.
- **Dark by default**, not System. On Linux, Rho UI starts before the desktop says light or dark, and a desktop without a settings portal, such as bare sway or i3, never says.
- **Your own themes** are files: see [Custom themes](./custom-themes).
- **Smooth scrolling** set to **System**, the default, follows your desktop's animation setting. On Windows that's **Settings → Accessibility → Visual effects → Animation effects**. With it off, scrolling jumps until you set Smooth scrolling to **On**.
- **In a browser**, Smooth scrolling is for a mouse wheel; a touchpad scrolls as your browser and system have it. **System** follows the computer the browser is on. A wheel still jumps in Safari and while the browser's zoom isn't 100%.
