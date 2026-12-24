---
title: Taking over the browser
---

**Take over** hands you the [agent's browser](./agent-browser), for a login, a captcha, or a page the agent can't get past.

- **The agent waits.** Its next browser call waits, and says so in the transcript, until you **Hand back**. Quitting Rho UI or losing the connection hands it back too.
- **Your mouse, wheel and keys go to the page** while it has focus, which a thicker ring shows. <kbd>Esc</kbd> gives the keyboard back to Rho UI.
- **On a phone, the keyboard waits for its button.** Rho UI can't tell whether a tap landed on a field, so tap the field, then the keyboard button in the toolbar.
- **Any Rho UI attached to the session can drive** once you've taken over.
- **The page resizes.** While you drive, the page lays out at the panel's size and follows it as you resize the panel, so a page may rearrange itself. The agent always sees it at 1280×800, so handing back resizes it again.
- **Typing an address takes the browser over.** With no browser running, or after it unloaded or crashed, an address typed into the toolbar starts it and opens the address in a new tab.
- **A remote session's `localhost` links open in it**, since `localhost` there is the session's machine. A click on one does this unless the agent drives the browser, and so does the link's right-click menu. Either takes the browser over. [In a browser tab](./browser), every session is remote, and these links open nowhere else.
