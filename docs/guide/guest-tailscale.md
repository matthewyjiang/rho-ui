---
title: Guest links with Tailscale Serve
---

Use [Serve](https://tailscale.com/docs/reference/tailscale-cli/serve), not Funnel. Serve keeps the address inside your tailnet. Funnel publishes it to the internet.

[Install the guest pack](./guest-links#install-or-upgrade-the-pack) on the machine running the session. Run Serve there too.

## Check the tailnet first

Both devices need Tailscale connected, with MagicDNS and HTTPS enabled for the tailnet. Certificate issuance makes the host's DNS name public, not its contents.

Have the administrator check [access rules](https://tailscale.com/docs/features/access-control/grants). Allow the guest to reach only TCP 443 on this host. A narrow grant doesn't cancel broader rules. Don't invite anyone into an unrestricted tailnet for this.

On the session host, run:

```sh
tailscale serve status
tailscale funnel status
```

Use a host with no existing Serve or Funnel configuration and a free tailnet port 443. Don't reset another service or reuse a hostname that hosted other apps.

## Start a private share

1. Find the host's full DNS name in the Tailscale admin console. In the session menu, choose **Share session** and enter its HTTPS origin, for example `https://studio.example-tailnet.ts.net`. Use **Copy link** before closing the dialog and keep the link private for now.
2. On that host, run the proxy in the foreground:

   ```sh
   tailscale serve --https=443 http://127.0.0.1:8788
   ```

3. Check that Serve reports the same HTTPS address, available only within your tailnet. From the allowed device, open that address with `/guest` appended, without a key. Expect a request for the original link, not session text. An excluded device shouldn't connect.
4. [Verify the full guest link](./guest-links#verify-the-link) with the guest. Tailnet access alone doesn't grant session access.

Press Ctrl+C to stop Serve and revoke the link from any session on that host. Check `tailscale serve status` again and remove any temporary grant.
