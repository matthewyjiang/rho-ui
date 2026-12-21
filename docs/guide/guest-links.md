---
title: Guest links
---

On macOS or Linux, you can share one open session from the desktop app. A guest needs a browser and the link, not your Rho credentials. You provide the network access. **Never point a guest at `rho-ui serve`: that gives access to the entire app.**

## Set up a guest address

Choose [Tailscale Serve](./guest-tailscale) for a tailnet, [NetBird or another private network with Caddy](./guest-caddy) for a private address, or [Cloudflare Tunnel with Access](./guest-cloudflare) for browser login.

Run the proxy on the desktop itself, not inside a container with its own loopback. Start sharing before forwarding traffic and stop forwarding when done: another process could take the port after sharing ends.

1. Reserve a dedicated HTTPS origin, for example `https://guests.example.com`. Point your tunnel or reverse proxy at `http://127.0.0.1:8788` on the desktop. Forward the entire site, preserving paths and `Origin`. Don't reuse a site with other apps, scripts or service workers. The listener runs only while sharing. For a local test without a tunnel, use `http://127.0.0.1:8788` as the origin.
2. Keep the address on a private network or require login at the proxy. A private network limits who can reach the address; it doesn't identify guests. Rho UI checks the link, not the proxy's user. Trust the proxy with the conversation and key. Disable request body logging and caching, and don't retry POSTs.
3. In the open session, use **More → Share session** with that origin. Send the copied link privately, including everything after `#`. If login drops that part or the guest reloads the page, open the original link in a new tab after signing in.

## What the link allows

Anyone who can reach the address and has the link can read recent and new user and assistant text. The page polls for updates and shows the newest portion of the loaded conversation, up to about 200 KiB. It omits attachments, thoughts, tool calls and results, approvals and messages marked as coming from Rho or other sessions. **Check the conversation first.** Replies can quote private files, secrets or tool output.

Links are view only unless you enable prompts. **A guest who can prompt can make the agent run commands as you.** Use that option only with people you trust. Prompts arrive as text prefixed with `Guest:`, not an authenticated name. Guests can't answer approvals or steer or stop a running turn.

Only one link can be active at a time. It lasts one hour at most. Revoke it sooner from the same session. Leaving the session, losing its connection or quitting Rho UI ends sharing. Revocation can't take back text already received or stop a prompt already sent to Rho.
