---
title: Working with a turn
---

## Steering

Pressing <kbd>Enter</kbd> while a turn runs doesn't queue your message: it steers the turn, joining the turn's next model request, attachments and all. Until the model reads it, it waits above the composer and you can take it back. A message the turn can't take goes as the next prompt once the turn ends: one sent while the turn waits on you, one to a Claude Code or Antigravity session, or one with attachments to Rho 3.10 or older, which steers with text alone.

## Going back

A session's conversation is a tree. Asking a message again, or continuing from an earlier reply, starts a new branch and keeps the old one, so a message asked more than once switches between its versions. These moves need Rho 3.9; with an older Rho, messages don't offer them. They aren't offered while a turn runs. The panel's History tab shows the whole tree, the branches you left included (see [History](./panel#history)).

- **Moving the conversation changes no files.** Editing a message, continuing from a reply, or switching versions leaves your files as the later turns left them.
- **Rewind puts files back too**, from the checkpoints Rho takes each turn: what the message's turn and every turn after it changed. It can't undo what commands, subagents or other tools did; the dialog names those. Rewound files can't be brought back.
- **A file that changed since the turns stays as it is**, whoever changed it, and then the conversation stays where it was too, though the other files go back.
- **If the conversation moves on before you confirm**, as when another client's turn ends, Rho UI asks again with the rewind as it then stands.
- **Edit puts back the message's text**, not its attachments.

## Questions with a deadline

When the agent gives a question fallback answers, it continues with them after a timeout, 5 minutes by default, and the conversation notes what it went with. A question that waits behind an earlier one gets its whole timeout once the earlier ones close; until then it shows what the agent will continue with, but no countdown. Your first key, paste or click in the question stops that, and the question waits for you. Setting Rho's `[questionnaire] timeout_seconds` to `0` turns the timeout off. The timeout runs on this machine's clock, so a remote machine whose clock is off shifts it.

## Secrets for MCP servers

The agent can ask you for a secret one of Rho's MCP servers reads, such as an API key. It needs Rho 3.9 or newer on the session's machine; an older Rho's agent can't ask.

- **Check where it goes.** The request names the command Rho starts with the secret, or the URL it's sent to as a header. The agent may have written that server's config itself.
- **Where it's kept.** The daemon on the session's machine saves the value in Rho's credential store there (the OS keyring, or `~/.rho/credentials/secrets.json`, as its `behavior.credential_store` says), as `rho mcp secret set` does. Change or remove it with `rho mcp secret set` and `rho mcp secret delete` on that machine. The value never reaches the agent, the conversation, or other windows.
- **Answering.** The request never times out, and only you can answer it. <kbd>Escape</kbd> in it declines, rather than stopping the turn. If the daemon refuses the value, type it again: Rho UI doesn't keep it. If the request closes elsewhere while you type, as when another window answers it, the keyboard goes nowhere rather than to the message box, so the rest of the secret can't reach the agent; click the message box to type again.

## Background work

Processes, workflow runs and subagents a turn starts can outlive the turn. When one finishes, the daemon starts a turn of its own to give the model the result. Rho keeps each session's ended work, the newest 1,000 per session, so the history includes work that ended while Rho UI was closed. Work that was still running when Rho stopped shows as **Ended**: how it ended is unknown. With a Rho older than 3.14, the history holds only what Rho UI saw end since it opened the session.

A subagent's session is read-only while its run is under way: only the subagent writes to it, and its questions come to the session that started it. Once a run on Rho's own loop ends, you can follow it up there. Watching the session holds nothing, so until you send a message, the session that started the subagent can still follow it up itself. Once you send one, the session is yours: its questions come to you, and the parent can't follow it up while it's on your screen. A message sent while the parent is following it up waits: the session shows the parent's run, and your message is back in the box once that run ends, to send then. A subagent on Claude Code or Antigravity can't be continued.

A process's output opens in the panel's Background tab.

- **It's read, not pushed.** Rho UI asks the daemon for new output every half second while the output is on screen, and for each process's time every second while one runs. It stops asking once nothing runs.
- **Rho keeps only so much of it.** Past its output budget, the oldest output goes first, so a long-running process's output may start partway through.
- **A side chat's processes** show their time, but their output doesn't open: the side chat is already in the panel.

## Other sessions

When the agent starts, prompts, waits on or otherwise acts on another session, as a lead does with its workers, the step names that session as a link: click it to open the session. Beside the link is what the session is doing now, as its row in the sidebar shows. The turn's summary counts these steps by session: "Worked with 2 sessions". A Rho older than 3.7 doesn't say which session a step acted on, so the step is plain text.

## Signing in

A session whose model isn't signed in still opens, with a card above the composer to sign in. A message sent before you do fails, saying why. Rho doesn't report a sign-out made elsewhere until a turn fails because of it.

## Switching models

A model switch applies at once. A model can't be sent the reasoning another provider's model wrote, so after a switch, or when you open a session whose model can't read its reasoning, a card above the composer says how many blocks its requests leave out. It offers to switch back, or to compact on the model that wrote them first: Rho UI moves the session back to that model and runs `/compact` there, so the summary carries the reasoning, then Rho moves the session to the model you picked.

- **Rho moves it on only if the compaction shortened the conversation.** One that removes nothing, fails, or that you stop leaves the session on the model that wrote the reasoning. The move happens in Rho, so it happens even if you close Rho UI meanwhile.
- **Closing the card continues without the blocks**, as does switching on from the card that says the session stayed. The card comes back only for blocks you haven't gone without, until Rho UI restarts.
- **Compacting doesn't reach every block.** Blocks in the turns the compaction keeps are still left out. The card doesn't offer again for them, but the panel's Context tab still counts them.

## Replies

- **Images by path**, as in `![The loss curve](out/loss.png)`, are drawn in place, read from the session's machine relative to its folder. Rho UI draws PNG, JPEG, GIF and WebP images up to 32 MiB and 4096 px a side. It doesn't fetch web links.
- **Diagrams and formulas**: ` ```mermaid ` blocks draw as diagrams and `$$ … $$` or `$ … $` as formulas. A diagram that takes over 1 s or 64 MiB to draw stays as code.
- **Long replies** are drawn in parts of about 2,000 characters, so <kbd>Ctrl</kbd>+<kbd>A</kbd> selects the part you clicked in, not the whole reply.
- **Long sessions** open at their newest turns, about 64 KiB of them, and load older ones as you scroll up. A Rho that predates this sends the whole session when it opens.
- **Big tool output on another machine**: a step's output, image or diff of 16 KiB or more comes only once you open the step, and Find searches it only once it has come. Output over about 16.7 MB can't be loaded from another machine.
- **Find** (<kbd>Ctrl</kbd>+<kbd>F</kbd>) searches the open session's messages, notices, tool lines and the folded working of finished turns, ignoring case. A match inside a fold opens it, and the fold stays open after you close the bar. Diffs, forms and images aren't searched, nor are other sessions. In a long session, Find first loads the turns you haven't scrolled to, so it says there's no match only once it has reached the first.
- **Search sessions** (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd>) finds the saved sessions on every connected machine whose messages or tool output hold all the words you type, newest first, and opens the one you pick with Find on its match. Each machine's Rho searches its own sessions, matching whole words and their endings ("walk" finds "walks" and "walking"). The last word also matches the start of a word, up to where its ending begins: "deplo" finds "deployment", but "deploym" doesn't. So a session can be listed that Find, which matches the exact text, then finds nothing in; it opens at the message that matched. The sidebar's search, which matches titles and names, offers it for the same words. A machine whose Rho predates search says so under the list.

## Times

Rho records when everything happened, so a conversation opened again later, or what came while Rho UI was disconnected, shows the times they happened, to the second, and how long each turn worked. An older Rho records none: there, only what Rho UI saw arrive while it followed the session has a time.

## Cards between replies

A card takes a row for each event it tells of. Past the first four rows of cards in a row, the cards that don't need you, such as routine pull request news, fold behind one row that says what they hold. A card folds whole, so one that starts within those four rows shows all of its own. A card with a failure or a question waiting on you never folds, nor do the routine events it also tells of. Rho says which is which; an older Rho doesn't, and Rho UI goes by each card's color instead, so a peer's question can fold there.

A message another session sent, as a worker does to its lead, sits among the cards rather than as one of yours. So does one Rho wrote itself, as when it continues a turn a restart cut short. Neither folds, and neither can be edited, as you didn't write it, but you can still rewind to before it. Only a Rho that says who wrote a message tells them apart; an older one shows them all as yours.

## Forms

Rho's `ui` tool can show you a form or a small panel in the transcript. A button sends what you entered back to the agent, which reads it at its next step. Rho UI draws images in a form only from `data:` URLs; other links open in your browser.
