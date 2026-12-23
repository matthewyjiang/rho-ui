---
title: The browser from another machine
---

Whoever reaches `rho-ui serve` can run anything as its user, which is why it listens on localhost. To use it from another machine, take one of these three ways.

## An ssh tunnel

```bash
ssh -L 8765:127.0.0.1:8765 HOST
```

Then open the printed URL on your machine.

## Another address

`--bind` listens on another address instead, but unencrypted: others on that network could read the token and run commands as you. Only bind to an address on a network that encrypts, such as the machine's Tailscale address.

## An https proxy

A proxy in front works too, and gives the browser what it allows on https alone, such as copying from a phone. Leave the server on localhost, point the proxy at it, and open the proxy's address with the printed `/#token=…` after it. With Tailscale:

```bash
tailscale serve 8765
```

Another proxy must pass on WebSockets, and the `Host` header as the browser sent it, or the page loads but can't connect. Caddy does both; nginx needs `proxy_set_header Host $http_host;` and [its WebSocket settings](https://nginx.org/en/docs/http/websocket.html).

A proxy or tunnel that passes on a `Host` of its own instead needs the page's address named, exactly as the browser shows it:

```bash
rho-ui serve --allow-origin https://rho.example
```

It must be https, or http on localhost. Repeat the flag for each address. The page still needs the token: if the proxy's sign-in drops the `/#token=…` from the address, the page asks for the printed URL once, and the tab keeps it.
