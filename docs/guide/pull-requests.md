---
title: Pull requests
---

A session shows the GitHub pull request for its branch, and any you link to it.

![A pull request beside its session](/shots/pull-request-pr.webp)

- **The session machine's Rho reads it.** Each machine's Rho daemon reads GitHub for its own sessions, with a `gh` signed in on that machine. Comments and merges run that machine's `gh` through its Rho too. See [GitHub and gh](./github).
- **Only github.com origins get a branch PR.** A session whose `origin` is on another host, GitHub Enterprise included, shows none for its branch. Link one by its URL instead.
- **Linking** takes a URL, `owner/name#N`, or a number in the session's repository. The session's Rho keeps links, so they follow the session to any Rho UI. The PRs the session's agent links or watches are linked too.
- **Only Unlink unlinks a PR**, and it ends the agent's watch on it. Closing the PR's tab only closes it.
- **Merging is guarded.** A merge only merges the head commit you were shown, so a commit the session pushed since doesn't slip in. It doesn't delete the branch, which the session may still use.
- **A watched PR keeps its session going.** While the agent watches a PR, Rho wakes the session when the PR changes, and it reads **Watching** where it would say Done. See [Done, Waiting and Watching](./session-status).

## How fresh it is

- **An open PR refreshes every 30 seconds**, and only while it shows and the window has focus. When the account's API limit has 50 points or fewer left, Rho waits for the reset and says so.
- **Marks elsewhere can lag.** Away from its tab, Rho reads a PR every 5 minutes, so the PR mark on a session's sidebar row and title bar can trail GitHub by that long.

## Pictures

- **Profile pictures and images come from the session's machine.** Its Rho fetches each from where GitHub serves it. Images on the PR's own host, such as a private repository's uploads, are fetched signed in with that machine's `gh`. For a profile picture that needs a sign-in, initials show.
- **Only some images load**, since the session's machine may sit in a private network and anyone who comments can link an image. Those are https links on the PR's host and GitHub's own image hosts: PNG, JPEG, GIF or WebP, up to 10 MiB each, 32 images and 1 GiB decoded a PR, an animated GIF keeping every frame. Others show as a link to open in the browser.
- **Refresh**, or a click on one, asks again for the ones that didn't load.
