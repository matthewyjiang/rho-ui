---
title: Guest links with NetBird and Caddy
---

Caddy can serve a [guest link](./guest-links) over NetBird or another private VPN. Run Caddy directly on the session host. The guest needs a connected VPN client and a browser that trusts your HTTPS certificate.

[Install the guest pack](./guest-links#install-or-upgrade-the-pack) on the machine running the session.

## Restrict the network first

For NetBird, use an account with restricted [groups and policies](https://docs.netbird.io/manage/access-control). The Default policy allows all peers to communicate. **Don't enroll a guest until the administrator has ruled out broader access**, including through other groups and routes.

1. Connect both devices to NetBird. In **Peers**, note the host's NetBird IPv4 address.
2. Create separate groups containing only the guest device and only the host. Under **Access Control**, add a one-way policy from the guest group to the host group for TCP port `8443` only.

For another VPN, use its equivalent restriction and the host's VPN address. In either case, use the host firewall to block this port outside the VPN. Don't forward router ports.

## Bind Caddy to that address

Use a dedicated name in private DNS pointing to that IP. Obtain a certificate chain and matching key for the name from your administrator. Keep the key private on the host. Never bypass browser warnings.

Use a fresh Caddy instance with an unused port, not an existing server. Save this as `Guest.Caddyfile`, replacing the name, VPN IP and paths:

```text
{
    admin off
    auto_https off
    servers {
        protocols h1 h2
    }
}

https://guests.example.com:8443 {
    bind 100.90.80.70
    tls /secure/fullchain.pem /secure/guest.key
    reverse_proxy http://127.0.0.1:8788
}
```

The explicit [bind](https://caddyserver.com/docs/caddyfile/directives/bind) avoids listening on every interface. The [global options](https://caddyserver.com/docs/caddyfile/options) disable the admin API, automatic certificates and HTTP redirects. The [proxy](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy) forwards every path.

## Share and check

In the session menu, choose **Share session** and enter your actual origin including the port, for example `https://guests.example.com:8443`. Use **Copy link** before closing the dialog and keep the link private. Start Caddy:

```sh
caddy run --config Guest.Caddyfile --adapter caddyfile
```

An excluded device shouldn't connect. From the guest device, open the origin plus `/guest` without a key. Expect a request for the original link, not session text. Then [verify the full guest link](./guest-links#verify-the-link) with the guest.

Press Ctrl+C to stop Caddy, revoke the link from any session on that host and remove temporary network access.
