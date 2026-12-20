---
title: Questions with a timeout
---

When the agent asks a question with fallback answers, it goes on with them after a timeout, 5 minutes by default. The conversation notes what it went with.

- Your first key, paste or click in the question stops the countdown. Minimizing the questionnaire counts, too. The question then waits for you, with any answers you’ve entered.
- A question queued behind another gets its whole timeout once the earlier ones close. Until then it shows what the agent will go on with, but no countdown.
- Setting `timeout_seconds = 0` under `[questionnaire]` in Rho's `config.toml` turns the timeout off.
- The countdown runs on this computer's clock, so a remote machine whose clock is off shifts it.

A question from a session that another session started may go to that session first. See [Questions from child sessions](./child-session-questions).
