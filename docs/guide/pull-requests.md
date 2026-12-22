---
title: Pull requests
---

**Pull requests** covers the session’s branch and links. Working status reflects this session only for PRs its agent linked or watches. Back preserves filters, search, position and a comment you haven’t posted until the tab closes.

![PR board](/shots/pr-overview.webp)

Links to these PRs in the transcript or a lead’s brief, and the title bar’s PR, open detail directly. Other PR links open in your browser.

![A pull request beside its session](/shots/pull-request-pr.webp)

- **The session machine's Rho reads it.** Each machine’s daemon reads and acts on a PR through its own forge for the PR's host, such as a signed-in `gh` for GitHub. See [Source control](./source-control).
- **Other hosts than github.com need an entry.** A session whose `origin` is on another host, GitHub Enterprise included, shows no PR for its branch until that host is in [`[forges]`](./source-control#github-enterprise). Or link one by its URL.
- **Linking** takes a URL, `owner/name#N`, or a number in the session's repository. The session's Rho keeps links, so they follow the session to any Rho UI. The PRs the session's agent links or watches are linked too, marked **watched** while the agent waits on them.
- **Only Unlink unlinks a PR**, and it ends the agent's watch on it. Closing the PR's tab only closes it.
- **Merging is guarded.** A merge only merges the head commit you were shown, so a commit the session pushed since doesn't slip in. It doesn't delete the branch, which the session may still use.
- **A watched PR wakes its session.** While the agent watches a PR, Rho wakes the session when the PR changes, and the session reads **Watching** where it would say Done, unless the turn that ended was one you prompted. See [Done, Waiting and Watching](./session-status).

## How fresh it is

- **An open PR detail refreshes every 30 seconds**, and only while the window has focus. When the account's API limit has 50 points or fewer left, Rho waits for the reset and says so.
- **Marks elsewhere can lag.** In the overview and away from the tab, Rho reads a PR every 5 minutes, so the PR mark on a session's sidebar row and title bar can trail the forge by that long.

## Pictures

- **Profile pictures and images come from the session's machine.** Its Rho fetches each from where GitHub serves it. Images on the PR's own host, such as a private repository's uploads, are fetched signed in with that machine's `gh`. For a profile picture that needs a sign-in, initials show.
- **Only some images load**, since the session's machine may sit in a private network and anyone who comments can link an image. Those are https links on the PR's host and GitHub's own image hosts: PNG, JPEG or GIF, up to 10 MiB each, 32 images and 1 GiB decoded a PR, an animated GIF keeping every frame. Others show as a link to open in the browser, and `data:` images as a note.
- **Refresh**, or a click on one, asks again for the ones that didn't load.
