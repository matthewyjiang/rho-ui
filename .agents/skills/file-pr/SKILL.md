---
name: file-pr
description: >
  Open, file, create, update, or submit a GitHub PR from the current branch.
  Triggers on "pr this", "open a pr", "file a pr", "make a pr", "ship this",
  or asking for a PR title/body. Prefer over ad-hoc gh pr create.
---

# File a pull request

Ported from rho's `file-pr`. [CONTRIBUTING.md](../../../CONTRIBUTING.md) has the
rules for a pull request here. This skill covers the steps, and the title and
body that usually go wrong.

## Choose the requested action

- A request for a PR title or body means text only. Don't commit, push, or
  touch the PR on GitHub.
- A request to edit a PR's title or body covers that edit, not a rebase or push.
- A request to open, file, submit, or ship a PR means the steps below.

Loading this skill doesn't authorize publishing. Ask if the request is unclear.
Open PRs ready for review, so review bots run, unless a draft was asked for.

## Steps

1. **Look** at the status, the commits ahead of the base, and the diff against
   it. The base is the existing PR's, else `main`.
2. **Update** from `main` if it changed what you touch. Rebase only a branch
   that is yours, with a clean working tree. Leave unrelated changes out.
3. **Check** the change against "What we check before merging" in
   CONTRIBUTING.md, and run the commands it lists under "Pull requests". New or
   grown tests follow `rho-ui-test-selection`.
4. **Take pictures** if the look changed: before and after, on a current `main`,
   in a wide window and at 390 px. Look at them yourself. They go in the PR's
   Artifacts tab once it is open (below), not on its branch.
5. **Push** only the requested work. After a rebase use `--force-with-lease`,
   and never overwrite commits you don't know.
6. **Create or update** the PR. Always pass the body as a file, since a quoted
   `--body` can leave a literal `\n` on GitHub:
   - `gh pr create --title "..." --body-file <tmp.md> --base <base>`
   - `gh pr edit --title "..." --body-file <tmp.md>`
7. **Publish the pictures**, if there are any, as an artifact of the PR.
8. **Return** the PR's URL.

## Pictures

GitHub's [pull request artifacts](https://docs.github.com/en/pull-requests/reference/pull-request-artifacts)
hold them. They need GitHub's own `gh` extension. Install it if
`gh extension list` doesn't show it:

```bash
gh extension install github/gh-pr-artifact
```

Write a short Markdown report that shows each before beside its after, with the
pictures as relative paths, and attach every file it shows:

```bash
gh pr-artifact publish <number> --name screenshots --body-file report.md \
  --attach before-wide.png --attach after-wide.png \
  --attach before-390.png --attach after-390.png
```

- A screen recording (MP4, MOV or WebM) can be attached the same way.
- After a push that changes the look, publish again with the same name. It
  replaces the old report.
- Say in the PR body that the pictures are in the Artifacts tab.
- Artifacts are in public preview, turned on for each account. If publishing
  fails for that reason, put the pictures in the PR body instead.

## Title

It becomes the squash commit, so it is one line of Conventional Commits. Say
what the user gets, not how the code does it.

```text
BAD:  fix(settings): add a timeout to the sync request
GOOD: fix(settings): don't let a machine that hangs block a synced setting

BAD:  fix: update the composer
GOOD: fix(bot): keep running work out of the bot's conversation
```

## Body

Start with the problem as the user meets it, then say briefly what changes for
them. Leave the list of edited code out: reviewers have the diff.

```text
BAD:
Added remove_bot_from_discord to BotClient, a Discord variant to Part, and a
menu item in BotRow that calls delete::ask with it.

GOOD:
Taking a bot off Discord was possible only in the terminal. The app offered only
to delete the whole bot, with its private chat and memory. Its menu now has
Disconnect Discord…, which asks first and says what goes and what stays.
```

Fill in the PR template. Under "Tests", also say what you didn't check, such as
macOS or a real phone. If an AI made the change, end with one factual line
naming each model, what it did, and the harness.
