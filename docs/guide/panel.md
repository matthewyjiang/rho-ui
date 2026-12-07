---
title: The right panel
---

The panel beside the transcript (<kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>B</kbd>) holds a terminal, side chats, the session's files, its diff, its pull request, its agents, its background work, what fills its context, its hooks, the browser its agent drives, and for a lead, its brief (see [Leads](./sessions#leads)). Each session has its own tabs, and they stay alive while you look at another session, terminal shells included, until Rho UI quits. Everything in the panel runs on the session's machine.

In a window too narrow for the sidebar, the panel and the transcript, the sidebar collapses to its rail, then the panel hides; they come back as the window widens. One you open again yourself stays open until the window narrows again.

![A pull request in the panel, beside its session](/shots/pull-request-pr.webp)

## Terminal

- **Where it runs**: your login shell in the session's folder on the session's machine, started by that machine's rho daemon (rho 3.12 or later there), over the same connection as its sessions, whether that is this machine's socket, ssh or the machine's bridge. A shell ends when its connection does: restarting or updating that machine's daemon, this machine's included, ends its terminals, and so does a link that stalls long enough for Rho UI to reconnect. **Restart** opens a new one.
- **Keys**: it uses Ghostty's ([Keyboard shortcuts](./keys#terminal)). It takes <kbd>Tab</kbd> for the shell, and off macOS also <kbd>Ctrl</kbd>+<kbd>B</kbd>, <kbd>Ctrl</kbd>+<kbd>N</kbd> and <kbd>Ctrl</kbd>+<kbd>C</kbd>.
- **Icons**: Nerd Font icons draw in any code font, as in Ghostty. Rho UI bundles JetBrains Mono Nerd Font Mono for the icons your font lacks, and draws powerline separators to fill their cell. In a browser the icons come from the code font alone, which by default is a Nerd Font.
- **Emoji**: on Linux they draw in color from any color emoji font, Fedora's COLRv1 Noto Color Emoji included, and an emoji sequence or a flag takes one cell pair, as in Ghostty.
- **Its environment**: the one the machine's sessions get from Rho UI, which on this machine is Rho UI's own with your login shell's `PATH` folders first, and elsewhere the login one there, with `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=rho-ui`, `TERM_PROGRAM_VERSION`, and this machine's `LANG` and `LC_*`. The terminal answers XTVERSION (`CSI > q`) with `rho-ui` and its version, which a program over ssh from the shell can ask too.
- **Tab names**: a tab is named for the program in its shell's foreground, as the machine names it (rho 3.12 or later there; on Linux cut to 15 characters), or, where it names none, as on Windows, for the title the program sets. It can lag a program that starts other than from <kbd>Enter</kbd> by a couple of seconds.
- **Mouse**: a program that takes the mouse, such as vim or htop, gets your clicks. Hold <kbd>Shift</kbd> to select or paste anyway.
- **Limits**: Rho UI runs at most 10 terminals at once on a machine, counting every session's there, so they leave room on its connection for reading files and diffs. Close one to open another.

## Browser

rho's daemon runs a headless Chrome for the agent's browser tools, one per session, on the session's machine. The panel shows it as the agent drives it, streamed from the daemon, so it works the same for a remote machine. You can start it too.

- **When it opens**: by itself the first time the session's browser runs. Close it and it stays closed for that session, until Rho UI quits or you open it from the panel's **+**.
- **Opening a page yourself**: with no browser running, or after it unloaded or crashed, type an address into the toolbar. That takes the browser over, which starts it, and opens the address in a new tab; you drive until you **Hand back**.
- **`localhost` links of a remote session** open here, since `localhost` there is the session's machine: a click on one, unless the agent drives the browser, or the link's right-click menu. Like a typed address, that takes the browser over.
- **What it shows**: the agent's current tab, following it from tab to tab. While the agent drives, the tabs, the address and the toolbar are read-only.
- **Taking over**: **Take over** hands you the browser, for a login, a captcha, or a page the agent can't get past. Your mouse, wheel and keys go to the page while its frame has focus; <kbd>Esc</kbd> gives the keyboard back to Rho UI. Meanwhile the agent's next browser call waits, and says so in the transcript, until you **Hand back**. Quitting Rho UI or losing the connection hands it back too. Any Rho UI attached to the session can drive once you've taken over. While you drive, the page lays out at the panel's size and follows it as you resize the panel, so a page may rearrange itself; the agent always sees it at 1280×800, so handing back resizes it again. rho before 3.11 keeps it at 1280×800.
- **The transcript's browser calls**: **Show** on a finished call's line shows the tab it acted in, while the agent goes on in another, until the agent moves to a different tab or you click where the status line says it is. A side chat's browser is its own, and the panel shows only the session's, so a side chat's calls have no Show. Over the page, a ring marks the point of the agent's newest click or hover by coordinate, while it runs and once it succeeded, and an outline with its ref marks the element of one by ref. rho measures the element's box just before acting on it, so a page that moved since may have moved it; the mark goes with the agent's next browser call.
- **Close browser**, in the toolbar's menu, closes the session's tabs whoever drives. The agent's next browser call opens a new one.
- **Starting**: the first browser call on a machine downloads chrome-headless-shell, about 133 MB, so it can take a while once.
- **Unloaded**: the daemon closes the browser after a while without use, tabs and all: 5 minutes, unless rho's `[browser] unload_idle_after` says otherwise. The panel watching it counts as use, so a shown tab keeps it open; a hidden panel or closed tab doesn't. The agent's next browser call starts it again.
- **Bandwidth**: the panel asks for frames at the size it draws them and only while it shows. Scrolling a dense page can stream up to about 4 MB/s, which matters over a slow ssh link.
- **Needs**: rho 3.10 or later, built with the browser feature. With another rho, the panel's **+** greys Browser out and says so.

## Side chat

A side chat asks something aside without changing the session. Start one with `/side` or `/btw` and a question in the session's composer, or open **Side chat** in the panel for an empty one. You can have several.

- **It's a fork.** It starts from the session's conversation as rho last saved it, so a turn still under way isn't in it, and works in the same folder as the same agent on the same model. Nothing in it goes back to the session.
- **It asks before it acts.** It opens in Supervised mode, or Plan if the session is in Plan, and rho tells its model it's a side chat that should leave the workspace alone. Change its mode in its footer if you want it to edit.
- **Closing its tab deletes it**, stopping its turn and background work first. The panel's Files and Diff tabs reload when the session's turn ends, not a side chat's. Side chats don't come back after Rho UI quits: rho keeps them, unlisted, until you delete their session, which deletes them too.
- **A session forks once its first message is sent.** A side chat can't start another, and neither can a subagent's session. It needs rho 3.5 or newer; an older rho refuses.

## Agents

**Agents** lists the session's children: the subagents it runs and the sessions it started, not the ones those started. A lead's also lists the workers its orchestrators started. It opens by itself the first time a session has one, and a lead's opens with the lead. Once you close it, it stays closed until you open it again from **+**. Subagents show here, not in **Background work**, which keeps the session's processes and workflow runs.

## Files and Diff

Both read the session's folder on its machine when the turn ends and on **Refresh**, not while the agent works. In a git repository they show what git sees: tracked files, and untracked files `.gitignore` doesn't exclude. Diff compares against `HEAD`, staged or not.

Both need rho 3.11 or later on the session's machine, and so do file links; with an older rho, they say so.

Both have limits: Files won't open a file over 2 MiB or a binary one, and lists at most 8 MiB of paths. Diff shows at most 8 MiB of changes.

**File paths in the transcript open in Files.** A path in a message or a tool call links to its file only if it's a file inside the session's folder or one of its added directories (a lead's projects), checked on the session's machine; other paths, folders, and anything in a code block stay plain text. A relative path is looked up in the session's folder first, then in each added directory in the order they were added, and links to the first file it finds. A reply's paths are checked once it's finished, so they turn into links a moment after it ends. `path:42` opens at line 42. Files lists only the session's folder, so a file in an added directory, or one `.gitignore` excludes, still opens, but the tree has no row to select.

**A file link's right-click menu** also opens the file in this machine's app for its kind. A remote session's file opens as a copy, read whole from its machine into Rho UI's cache (`~/.cache/rho-ui/opened` on Linux and macOS, `%LOCALAPPDATA%\rho-ui\cache\opened` on Windows). The copy is read-only, as an edit to it would never reach the machine. Opening the same file again replaces it, and Rho UI deletes a copy a day after it was made.

## Pull request

The GitHub pull request for the session's branch, and any you link to the session.

- **The session machine's rho reads it.** Each machine's rho daemon reads GitHub for its own sessions, with a `gh` it finds on its own, signed in on that machine. It needs a rho newer than 3.3; an older one says to update rho. Comments and merges run Rho UI's `gh` on the session's machine, through its rho, which needs rho 3.11 or later. See [Source control](./settings#source-control).
- **Only github.com origins get a branch PR.** A session whose `origin` is on another host, GitHub Enterprise included, shows none for its branch; link one by its URL instead.
- **Profile pictures come from the session's machine**, whose rho fetches each from where GitHub serves it. For a picture that needs a sign-in, initials show. Refresh asks again for the ones that didn't load.
- **Images in the description and comments come the same way.** Those on the PR's own host, such as a private repository's uploads, are fetched signed in with that machine's `gh`. Only https links on the PR's host and GitHub's own image hosts load, PNG, JPEG, GIF or WebP, up to 10 MiB, 32 images and 1 GiB decoded a PR (an animated GIF keeps every frame): the session's machine may sit in a private network, and anyone who comments can link an image. Others show as a link to open in the browser. Refresh, or a click on one, asks again for those that didn't load.
- **Merging is guarded.** A merge only merges the head commit you were shown, so a commit the session pushed since doesn't slip in. It doesn't delete the branch, which the session may still use.
- **Reading is lazy.** rho reads the PR every 30 seconds, and only while its tab shows and the window has focus. When the account's API limit has 50 points or fewer left, rho waits for the reset and the panel says so.
- **Link** follows other PRs too. Paste a URL, `owner/name#N`, or a number in the session's repository. Links are kept by the session's rho, so they follow the session to any Rho UI. The PRs the session's agent links or watches are linked too, marked **watched** while the agent waits on them.
- **One tab holds all of a session's PRs.** It opens on the branch's PR, or the one linked last when the branch has none, and stays on the PR you're reading until you switch or unlink it, even as the agent links more. The menu on the PR's name switches between them. Closing the tab only closes it. **Unlink** is the only thing that unlinks a PR, and it ends the agent's watch on it.
- **Marks elsewhere can lag.** Away from its tab, rho reads a PR every 5 minutes, so the PR mark on a session's sidebar row and title bar can trail GitHub by that long.
- **A watched PR keeps its session going.** While the agent watches a PR, rho wakes the session when the PR changes: its row says **Watching** where it would say Done, and the title bar's mark says **watched**, or shows an eye where the pane is narrow. See [Sessions](./sessions#pinned-snoozed-and-settled).

## Context

What fills the session's context window, and where automatic compaction starts.

- **It needs rho 3.6 or newer** on the session's machine; an older one says to update rho.
- **It reads between turns.** rho reports on a session only while no turn runs, so the tab reads when it opens, when a turn ends, when the session's model changes, and when you click the context ring. During a turn it keeps the numbers it read before.
- **Left out** means the conversation holds blocks another provider's model wrote, which the session's model can't be sent: its requests leave them out. It offers to compact on the model that wrote them, as the card above the composer does (see [Switching models](./turns#switching-models)).

## Hooks

The hooks the session runs, what each one runs, and their latest runs. Settings → MCP & hooks shows the hooks files themselves.

- **It needs rho 3.8 or newer** on the session's machine: an older rho reloads the hooks to report them, so the tab says to update rho instead.
- **It reads between turns**, as Context does: when it opens, when a turn ends, and after a reload.
- **An edited hooks file doesn't apply by itself.** The session keeps running the hooks it loaded, and the tab marks those the file added (**Not loaded**) and dropped (**Dropped on reload**) until you reload. A reload during a turn is refused; reload once it ends.
- **rho refuses a reload** while a hooks file doesn't validate, keeping the hooks the session ran, and when the file adds a blocking hook to a session that started without one, or an observing hook to one without those: such a hook loads once the session is opened again.
- **Project hooks need trust.** rho skips a project's `.rho/hooks.toml` unless `RHO_TRUST_PROJECT_HOOKS=1` is set where the session's machine gets its environment.

## History

The session's conversation as a tree: each prompt down the current path, and the branches you left, each under the turn it split from. Open a row for what you can do from it: the moves its message offers in the transcript (see [Going back](./turns#going-back)), or, off the current path, switching to that branch.

- **It needs rho 3.9 or newer** on the session's machine; an older one says to update rho.
- **It reads between turns**: when the session is opened, when a turn ends, and after each move. The moves wait while a turn runs.
- **Switching to a branch continues from its newest turn**, not from the row you opened, and, like the other moves, changes no files.
- **A row counts the file changes rho checkpointed** in its turn, and in the turns that carried it on, such as one that delivered background results: a file changed in two of them counts twice. Its "also ran" names the tools whose effects a rewind can't undo. Rewinding goes back past every later turn too (see [Going back](./turns#going-back)).
- **A row shows the start of its prompt**: rho keeps a row's first 200 characters.
