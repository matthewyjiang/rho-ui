---
title: Active, snoozed and settled
---

Each machine's Rho daemon keeps whether a session is pinned, snoozed or settled, and your order, so every Rho UI connected to it agrees. Another Rho UI shows a change at once when the session is on its screen or working there. Otherwise it shows the change when it next reads the machine's sessions: when its window comes to the front, when work there starts or ends, and about once a minute while visible, less often over a slow connection or with more than 1,000 sessions.

- **A week of quiet settles a session.** A session you haven't marked is active for a week after its last activity, then settled, so old history doesn't fill the sidebar. This goes by the daemon's record of the session, so every Rho UI agrees. A session with work under way always shows as active.
- **A session you settled comes back** when it has new activity. Restoring or unpinning a session, or a snooze that ends, keeps it active for a week from then.
- **A merged pull request settles its session.** Rho settles a session itself when the last of the pull requests linked to it merges, whether its agent watched it or not. It leaves the session alone when you pinned it, it is still snoozed, or you restored it since the merge. A session with another linked pull request that hasn't merged stays where it is.
- **Drag a row to order the list.** With a finger, press and hold first. Leads and bots go in any order and stay put; new ones appear at the top. A session dragged into the pinned ones is pinned; dragged below them, it is unpinned. Meanwhile, other changes wait.
- **Active sessions are an inbox.** Under the pinned sessions come those that need you, then the failed ones, the Done ones, the idle ones, and last those watching a pull request.
- **A session at work moves out of the way.** Once its turn has run for 20 seconds, its row moves to **Working**, at the end of the list. Work without a turn, such as a background task, moves it at once. It comes back when it needs you or its work ends. The session you have open stays where it is until you open another, and pinned sessions and leads always do.
- **A row leaves out what is as usual.** It names its machine only with several set up or when another machine started the session, and its pull request only while checks fail. A bot’s chat and channels show no pull request, even on the card. The chat names its machine in the title bar instead. Rest the pointer on a row or stop there with the arrow keys for its card. On a narrow screen the card heads the row’s menu, which a long press opens.

A session and the sessions it started move as one family: see [Families in the session list](./session-families).
