---
title: Active, snoozed and settled
---

Each machine's Rho daemon keeps whether a session is pinned, snoozed or settled, so every Rho UI connected to it shows the same. Another Rho UI shows a change at once when the session is on its screen or working there. Otherwise it shows the change when it next reads the machine's sessions: when its window comes to the front, when a session's work there starts or ends, and about once a minute while the window is visible, less often over a slow connection or with more than 1,000 sessions. A hidden window catches up when you return to it.

When you open Rho UI or reload its page, the sidebar shows each machine's last session list as soon as the machine connects, until Rho there lists its sessions again. A session deleted elsewhere since then shows until that list comes, and one without a title of its own shows as Untitled.

- **A week of quiet settles a session.** A session you haven't marked is active for a week after its last activity, then settled, so the sidebar doesn't fill with old history. This goes by the daemon's record of the session, so every Rho UI agrees. A session with work under way always shows as active.
- **A session you settled comes back** when it has new activity. Restoring or unpinning a session, or a snooze that ends, keeps it active for a week from then.
- **A merged pull request settles its session.** Rho settles a session itself when the last of the pull requests linked to it merges, whether its agent watched it or not. It leaves the session alone when you pinned it, it is still snoozed, or you restored it since the merge. A session with another linked pull request that hasn't merged stays where it is.
- **The active list is an inbox.** Pinned sessions stay on top. Under them come the sessions that need you, then those that failed, then the Done ones, then the idle ones, and last those working, waiting on their own background work, or watching a pull request. A session sinks when you send it a prompt and rises when its turn ends.

A session and the sessions it started move as one family: see [Families in the session list](./session-families).
