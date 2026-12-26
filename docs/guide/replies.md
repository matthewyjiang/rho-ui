---
title: Images, diagrams and forms
---

Rho UI draws these in a reply:

- **Images by path**, as in `![The loss curve](out/loss.png)`, draw in place. Rho UI reads them from the session's machine, relative to the session's folder. It draws PNG, JPEG, GIF and WebP up to 32 MiB and 4096 px a side, and doesn't fetch web links or load an address that names another computer, such as `\\server\share\loss.png`.
- **` ```mermaid ` blocks draw as diagrams.** A diagram that takes over 1 s or 64 MiB to draw stays as code.
- **`$$ ... $$` and `$ ... $` draw as formulas.**
- **Forms from Rho's `ui` tool.** The tool can put a form or a small panel in the transcript. Its body text supports the same headings, diagrams, formulas and copyable code blocks as a reply. Open a wide diagram to read it at full size. Inside a dialog, Mermaid stays as code. A form draws images from files, under the same rules as a reply, and from `data:` URLs; a web link opens in your browser. It reads a file only once you open the section or tab that holds the image, and again when Rho updates the form. Opening a section in place sends nothing to Rho. It stays open through updates until you close it, the section goes away or you restart the app.

While something in a form waits for you out of view, a button above the composer goes to it. One in older messages that aren't loaded yet gets no button (see [Long sessions](./long-sessions)).

An empty required field can block submission before you touch it. Its hint becomes an error if you leave it empty. A button sends what you entered to the agent, which reads it at its next step. Until then [it's kept](./sessions#things-to-know), unless the agent changes that field, takes it away or makes the form again. A check marks your answer. Its group of buttons stays locked until the agent updates the form, or that section if it is in one, or finishes the turn that took your answer. If a button slides under the pointer, move the pointer before clicking. On a touchscreen, let the form settle before tapping.

A form's list of 20 rows or more has a search. It also finds words in closed sections, and what you type isn't sent. A list whose rows hold choices or other input fields has no search, because it could hide a question that is still open.

A long reply is drawn in parts of about 2,000 characters, so <kbd>Ctrl</kbd>+<kbd>A</kbd> selects the part you clicked in. The reply's Copy button takes all of it, as Markdown.

On a phone, tap the end of a reply for that button. To select text there, press and hold it once the page is still: a finger that lands while the page moves only stops it.
