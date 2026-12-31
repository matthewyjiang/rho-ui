---
title: Usage limits
---

**Limits** uses each connected machine’s saved credentials, not the current model or project. The list can differ from `/limits` in a terminal where environment variables override those credentials.

Opening the page shows the last readings, then asks every provider for new ones. **Refresh** asks again, for every refreshable source on the selected machines, even in collapsed groups. Filter to one machine first to refresh only that machine. Changing the filter won’t redirect a refresh already underway. Rho may contact the provider, run its installed command or renew a sign-in token. Some sources only report observations and can’t be refreshed.

Percentages are what’s **left** in each window. Times use your local clock. A reading says how old it is once it’s an hour old, or if a refresh failed. A partial reading can omit windows or accounts. An unknown amount isn’t zero, and a rate limit on refreshing doesn’t mean you’ve used up your allowance.

In **All machines**, identical complete readings for a provider share one set of bars. Expand the group to compare when each machine took its reading. A match doesn’t tell you whether the machines share an account or allowance. Don’t add their readings together.

CLIProxyAPI subscriptions stay separate per monitor. Account numbers apply to one reading. Each window counts zero but skips missing percentages. One report stands alone.

With multiple reports, **~** marks a figure worked out from them. It normally weights each percentage by the plan’s relative allowance for that window. If any reporting account’s weight is unknown, Claude’s is a plain average instead, so it doesn’t estimate combined capacity. For other providers, compare individual readings instead.

A paired device can see only the [anonymous monitor readings](./providers#cliproxyapi-quota) that machine shares with it. Rho UI never combines anonymous accounts or windows.

## Usage history

**Usage** counts recorded requests rather than remaining allowance. A directly connected desktop that can start and prompt agents can read that machine’s history, including over SSH or a paired connection. It doesn’t follow links to other machines. The same Rho home counts once even if you connect twice. Separate copies of a home with different identities can overlap.

The last hour shown is the last **completed** one, and **24h** uses your local clock. Longer ranges count UTC days, midnight to midnight, so the last date can be partial. Machines with different boundaries stay out of the sum. Leaving Usage drops its readings. Reopen it for a new snapshot.

Retries, helpers and requests from deleted sessions can count. External runtimes may not record requests. A session that used two providers counts under both, but once in the combined session count. **Other** includes private and custom providers.

Cost combines reported amounts and estimates at each machine’s current cached rates. A borrowed rate comes from another route for the same model. These amounts can change and aren’t subscription charges or an invoice. A plus sign marks a partial subtotal, whose curve shows only what is known. Missing counts aren’t zeros. Uncached input excludes cache reads and writes. The recorded total can include tokens without a breakdown.
