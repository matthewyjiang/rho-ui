---
title: Pull requests
---

**Pull requests** covers the session’s branch and links, and those of every session under it but another lead’s. In a folder that only holds repositories, it also lists their branches’ PRs, which aren’t the session’s until linked. Working status counts only PRs a session’s agent linked or watches. Filters, search, position and unposted comments last until the panel’s tab closes.

![PR board](/shots/pr-overview.webp)

The title bar’s PR and links to any PR the session machine’s Rho can read open there, at the part linked. Opening a PR doesn’t link or list it. PRs on hosts unknown to Rho open in your browser.

![A pull request beside its session](/shots/pull-request-pr.webp)

- **The session machine's Rho reads it** and acts on it, through its forge for the PR's host, such as a signed-in `gh` for GitHub. See [Source control](./source-control).
- **Other hosts than github.com need an entry.** A session whose `origin` is on another host, GitHub Enterprise included, shows no PR for its branch until it's in [`[forges]`](./source-control#github-enterprise).
- **Over several sessions, what needs you comes first**: failing CI, **Conflicts**, drafts with either, **Ready to merge** (checks passed, no conflicts, no review holding it up), other open PRs, then running CI.
- **Linking** takes a URL, `owner/name#N`, or a number in the session's repository. Rho keeps links, so any Rho UI shows them, and those its agent links or watches.
- **Only Unlink unlinks a PR**, ending the agent's watch.
- **Merge shows once nothing holds the PR up**; until then it's under **…**. A merge fails if any repository's head moved since you saw it. It doesn't delete the branch.
- **Changes shows up to 8 MiB of diff**, and names or counts files left out. New commits wait for **Refresh**. Of several repositories, it shows the PR's own.
- **Overview ends with the first 100 GitHub [artifacts](https://docs.github.com/en/pull-requests/reference/pull-request-artifacts).**
- **A watched PR wakes its session** when it changes. The session reads **Watching** instead of Done, unless you prompted the turn that ended. See [status](./session-status).

## How fresh it is

- **An open PR detail refreshes every 30 seconds**, only while the window has focus. With 50 or fewer points of the account's API limit left, Rho waits for the reset.
- **Marks elsewhere can lag.** Outside a PR's detail, Rho reads it every 5 minutes.
- **Finished sessions lag more.** Once an idle child session's PRs have ended, one linked elsewhere takes up to 6 minutes to show, and a reopened one 11.

## Pictures

- **Profile pictures and images come from the session's machine.** Images on the PR's own host are fetched signed in with that machine's `gh`.
- **Only some images load**, since the session's machine may sit in a private network and anyone who comments can link an image. Those are https links on the PR's host and GitHub's image hosts: PNG, JPEG or GIF, up to 10 MiB each, 32 images and 1 GiB decoded a PR, an animated GIF keeping every frame. Others show as a link, and `data:` images as a note.
- **Refresh**, or a click on one, retries failed ones.
