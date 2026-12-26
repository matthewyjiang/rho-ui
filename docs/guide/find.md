---
title: Find and search
---

## Find in a session

<kbd>Ctrl</kbd>+<kbd>F</kbd> searches the open session's messages, notices, tool lines and the folded working of finished turns, ignoring case. A match inside a fold opens it, and the fold stays open after you close the bar.

- It doesn't search diffs, forms, images or other sessions.
- In a long session, Find first loads the turns you haven't scrolled to, so it reports no match only once it has reached the first turn.
- A step shows the last 400 lines of a longer output, and Find searches only those. **Copy all**, above them, copies the whole output.
- On a remote machine, a step's output of 16 KiB or more is searched only after you open the step (see [Long sessions](./long-sessions)).

The bar says "hidden output not searched" when either applies.

Where a phone's keyboard leaves too little room, the message box and Stop are hidden while you use Find. Close Find to get them back.

## Search conversations

<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd> finds the saved sessions on every connected machine whose messages or tool output hold all the words you type. It opens the one you pick at its match. A machine that isn't connected isn't searched.

Each machine's Rho searches its own sessions by whole words and their endings: "walk" finds "walks" and "walking". The last word also matches the start of a word, up to where its ending begins, so "deplo" finds "deployment" but "deploym" doesn't. Find matches exact text, so search can list a session in which Find then finds nothing.

**Filter sessions**, in the sidebar, is different. It matches session titles and names.
