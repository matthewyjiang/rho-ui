---
title: Guest links
---

Run the proxy on the machine running the session.

**Moving from desktop sharing?** Revoke old links, stop the desktop forward and update all managing clients. [Update Rho](./update-rho) on the host if it lacks guest hosting. There's no desktop fallback. Never forward to both machines or to `rho-ui serve`, which exposes the whole app.

## Install or upgrade the pack

Opening **Share session** downloads the page guests see to the host. A newer Rho UI replaces an older one. Active links keep their loaded copy.

If you reach the host through a bridge, install it yourself, on the host and as the user who runs Rho.

Linux or macOS:

```sh
curl -fsSL https://matthewyjiang.github.io/rho-ui/install-guest.sh | sh
```

Windows, in PowerShell:

```powershell
irm https://matthewyjiang.github.io/rho-ui/install-guest.ps1 | iex
```

For an older [release](https://github.com/matthewyjiang/rho-ui/releases), from 0.25.0 on:

```sh
curl -fsSL https://matthewyjiang.github.io/rho-ui/install-guest.sh | RHO_UI_VERSION=0.30.0 sh
```

```powershell
$env:RHO_UI_VERSION = "0.30.0"; irm https://matthewyjiang.github.io/rho-ui/install-guest.ps1 | iex
```

Set `RHO_HOME` if Rho has it set. Without internet there, copy a release's `rho-ui-guest-v1.zip`, still zipped, into `guest` in the Rho home (`~/.rho`).

## Share a session

Reserve a dedicated HTTPS origin without other apps or service workers. Restrict access with [Tailscale Serve](./guest-tailscale), [NetBird and Caddy](./guest-caddy) or [Cloudflare Access](./guest-cloudflare). Trust the proxy with text and keys. Preserve paths and `Origin`. Disable caching, body logging and POST retries.

Choose **Share session**. Enter the host’s dedicated origin without a path. Rho UI remembers it for that machine on success. Copy the link before you close the dialog or, in a browser, reload the page. Lost it? Revoke and recreate.

Forward the whole site to the host's `http://127.0.0.1:8788` only while sharing, from the same machine and network namespace. If busy, resolve the port conflict before forwarding. Another process could take the port afterward.

## Verify the link

Check that outsiders can't connect. If required, have guests sign in at `/guest` without a key first. Expect no conversation. Redirects can leak keys. Send the complete link privately, including the `#` fragment. Confirm live updates in a new tab. Reopen the original link after reload.

## What the link allows

Only native Rho sessions can be shared. Guests see recent and live user and assistant text verified since the session was loaded, not restored history. Tools, thoughts, attachments and internal messages are omitted, but replies can quote secrets.

Links are view only by default. Sessions started by another job or machine are always view only. **Trusted prompts can run commands as you and reach linked machines even while you're offline.** `Guest:` marks plain text, not identity. Guests can't approve or steer. Busy or waiting sessions reject prompts without queueing. Approvals still need an owner. Don't retry uncertain sends.

## Stop sharing

Each daemon allows one active link for up to an hour including sleep. Sharing prevents idle unload. Switching sessions, quitting or disconnecting doesn't revoke it. Keep the [daemon](./machines#what-the-machine-needs) and proxy running.

Stop forwarding and revoke from any session on that host via **Share session**. Reconnect to confirm. Local owners, SSH owners and fully paired devices can manage links, not linked machines alone.

Daemon shutdown or restart, session unload, session or branch replacement, or invalidating the granting device's credentials ends sharing. Revocation can't erase received text or stop accepted turns.
