---
title: Usage limits
---

**Limits**, beside Settings in the sidebar, starts with all machines. It uses each connected machine’s saved credentials, not the model or project in your conversation. The list can differ from `/limits` in a terminal where environment variables override those credentials.

Opening Limits, expanding a group or filtering to one machine doesn’t ask providers for new readings. **Refresh** asks every source that supports it on the selected machines, including those in collapsed groups. Filter to one machine first to refresh only that machine. Changing the filter won’t redirect a refresh already underway. Rho may contact the provider, run its installed command or renew a sign-in token. Some sources only report observations and can’t be refreshed.

Percentages are what’s **left** in each window. Reset times and reading times use your local clock. A cached reading keeps its original time if a refresh fails. A partial reading can omit windows or accounts. An unknown amount isn’t zero, and a rate limit on refreshing doesn’t mean you’ve used up your allowance.

In **All machines**, identical complete readings for a provider share one set of bars. Expand the group to compare when each machine took its reading. A match doesn’t tell you whether the machines share an account or allowance. Don’t add their readings together.

A paired device can see only the [anonymous monitor readings](./providers#cliproxyapi-quota) that machine shares with it. Anonymous account and window numbers apply only within one reading, so those readings stay separate.

## Usage history

**Usage** counts recorded requests rather than remaining allowance. A directly connected desktop that can start and prompt agents can read that machine’s history, including over SSH or a paired connection. It doesn’t follow links to other machines. The same Rho home counts once even if you connect twice. Separate copies of a home with different identities can overlap.

The last hour shown is the last **completed** UTC hour. A day spans midnight to midnight UTC, so the last date can be partial. Machines with different boundaries stay out of the sum. Leaving Usage drops its readings. Reopen it for a new snapshot.

Retries, helpers and requests from deleted sessions can count. External runtimes may not record requests. A session that used two providers counts under both, but once in the combined session count. **Other** includes private and custom providers.

Cost combines reported amounts and estimates at each machine’s current cached rates. A borrowed rate comes from another route for the same model. These amounts can change and aren’t subscription charges or an invoice. Incomplete series don’t get a curve. A plus sign marks a partial subtotal. Missing counts aren’t zeros. Uncached input excludes cache reads and writes. The recorded total can include tokens without a breakdown.
