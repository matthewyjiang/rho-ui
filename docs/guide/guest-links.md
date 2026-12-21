---
title: Guest links
---

On macOS or Linux, you can share one open session from the desktop app. A guest needs a browser and the link, not your Rho credentials. You provide the network access. **Never point a guest at `rho-ui serve`: that gives access to the entire app.**

## Set up a guest address

Choose [Tailscale Serve](./guest-tailscale) for a tailnet, [NetBird or another private network with Caddy](./guest-caddy) for a private address, or [Cloudflare Tunnel with Access](./guest-cloudflare) for browser login.

1. Reserve a dedicated HTTPS origin, for example `https://guests.example.com`. Don't reuse a site with other apps, scripts or service workers. For a local test without a proxy, use `http://127.0.0.1:8788`.
2. Restrict access to a private network or require login. Rho UI checks the link, not the proxy's user. Trust the proxy with the conversation and key. Disable request body logging and caching, and don't retry POSTs.
3. In the open session, use **More → Share session** with that origin. Keep the copied link private.
4. Forward the entire site to `http://127.0.0.1:8788`, preserving paths and `Origin`. Run the proxy on the desktop itself, not in a container with its own loopback. Check the access restrictions before sending the link.

## Verify the link

If login is required, have the guest sign in at `/guest` without a key first. Login redirects can expose the key. Then send the complete link privately, including everything after `#`. Ask the guest to open it in a new tab in the same browser and confirm the conversation loads and updates. Opening `/guest` alone doesn't test the feed. After a reload, reopen the original link.

Stop forwarding when sharing ends. The listener runs only while sharing. Another process could take its port afterward.

## What the link allows

Anyone who can reach the address and has the link can read recent and new user and assistant text. The page polls for updates and shows the newest portion of the loaded conversation, up to about 200 KiB. It omits attachments, thoughts, tool calls and results, approvals and messages marked as coming from Rho or other sessions. **Check the conversation first.** Replies can quote private files, secrets or tool output.

Links are view only unless you enable prompts. **A guest who can prompt can make the agent run commands as you.** Use that option only with people you trust. Prompts arrive as text prefixed with `Guest:`, not an authenticated name. Guests can't answer approvals or steer or stop a running turn.

Only one link can be active at a time. It lasts one hour at most. Revoke it sooner from the same session. Leaving the session, losing its connection or quitting Rho UI ends sharing. Revocation can't take back text already received or stop a prompt already sent to Rho.
