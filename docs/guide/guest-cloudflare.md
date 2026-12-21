---
title: Guest links with Cloudflare Tunnel
---

Use this when guests can sign in through Cloudflare Access but can't join a VPN. The hostname is public. **Protect it before publishing a route.** Cloudflare terminates HTTPS and can see the conversation and link key in requests.

Use a domain on Cloudflare DNS, a Zero Trust account and a login method your guest can use. Reserve a new hostname just for guests. Don't use a Quick Tunnel.

[Install the guest pack](./guest-links#install-or-upgrade-the-pack) on the machine running the session. Run the connector there too.

## Require login first

1. In Zero Trust, go to **Access controls → Applications** and add a [self-hosted application](https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/self-hosted-public-app/).
2. Set the public hostname to your dedicated name, for example `guests.example.com`. Leave the path blank to protect every path. Add only an **Allow** policy with **Include → Emails** listing the intended guest addresses. Save the application. Check for overlapping applications or bypass rules.
3. Bypass caching for this hostname. Disable script injection, request body logging, redirects and rewrites. Preserve `Origin` and don't retry POSTs.

## Connect the host

1. [Create a dedicated tunnel](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/get-started/create-remote-tunnel/) under **Networks → Connectors → Cloudflare Tunnels**. Choose Cloudflared. Follow the dashboard's installation command on the session host itself. Keep the connector token private. Don't add replicas on other hosts.
2. In the session menu, choose **Share session** and enter the exact origin, for example `https://guests.example.com`. Use **Copy link** before closing the dialog and keep the link private for now.
3. In the tunnel's **Routes → Add route → Published application**, use the same hostname, no path, and HTTP service `http://127.0.0.1:8788`. Enable **Protect with Access** for the application you created. Save the route.

## Check both gates

Open `https://guests.example.com/guest` in a signed-out browser. Expect Access login. An unlisted account must not get through. After an allowed login, the page should ask for the original link, not show session text.

Have each guest sign in at `/guest` **without the key** before you send the link. Login redirects can expose the key. Then [verify the full guest link](./guest-links#verify-the-link) in a new tab in the same browser. Repeat this sequence if Access expires.

When done, stop the dedicated connector, revoke sharing from any session on that host and remove the route and its DNS record before removing Access. Remove the dedicated tunnel and connector service if no longer needed.
