---
title: Remote machines
---

Add a machine in **Settings → Machines** by its SSH host, such as a `Host` in `~/.ssh/config`. Rho UI reaches it over ssh, starts its Rho daemon if none runs, and shows its sessions beside this machine's. Its sessions, terminals, files and git all run there, in that machine's login environment.

![Sessions from this machine and a workstation in one list](/shots/machines-listed.webp)

Once a connected machine's Rho can link machines, the page shows them as a **Graph** of your machines, their [links](./linked-machines) and the devices paired with each, or as a **List**. Otherwise it is the list alone.

## Before you add one

**Run `ssh HOST` once in a terminal first.** It should sign in without asking anything, because Rho UI can't ask:

- **No passwords or passphrases.** Rho UI signs in with your key agent's keys and certificates, then with key files that have no passphrase. A key file with a passphrase is skipped, and the error names it: add it to your agent with `ssh-add`.
- **No host-key prompts.** The host's key must already be in `known_hosts`, which Rho UI never writes to. A host vouched for only by an `@cert-authority` line is refused, so add the host's own key.
- **No jump hosts yet.** Hosts reached through `ProxyJump` or `ProxyCommand` aren't supported.

Rho UI has its own ssh client, the same on every OS. It follows your ssh config as `ssh -G` reads it: host name, user, port, `IdentityFile`, `CertificateFile`, `IdentitiesOnly`, `IdentityAgent`, the `known_hosts` options and `RevokedHostKeys`. On Windows it uses OpenSSH's agent; Pageant isn't supported.

## What the machine needs

- **Rho 3.1 or later**, whose `rho daemon status --json` names its socket. Rho UI offers to install Rho where it's missing. Its files, git and `gh` need Rho 3.11 (see [Requirements](./requirements)).
- **Unix socket forwarding in sshd.** `AllowStreamLocalForwarding no` or `DisableForwarding yes` in `sshd_config` blocks Rho UI.
- **A login shell that takes `-l -c`.** bash, zsh, fish and sh do; csh and tcsh may not.
- **Lingering under systemd.** Where `KillUserProcesses=yes`, the daemon dies with Rho UI's ssh connection. Run `loginctl enable-linger` there.
- **`RHO_HOME` where ssh sees it.** If you move Rho's home, set `RHO_HOME` in a file a non-login shell reads, such as `~/.zshenv`.
- **Its own git credentials.** Cloning a project to a machine runs git there without prompts, so a private repository needs that machine's own key.

If `rho` isn't on the `PATH` of an ssh command there, set the machine's Rho path in **Settings → Machines**.

Removing a machine makes Rho UI forget its settings, the projects you added there and your drafts for it. The folders and sessions stay on the machine. If you add it back, its sessions and projects in the clone folder show up again.

## Over its WebSocket bridge

A machine can also be reached over its daemon's WebSocket bridge, where ssh is slow or can't reach. Its connection skips ssh's sign-in, which takes seconds on a slow link. With Rho 3.12 or later there, set it up once, in a terminal:

```bash
rho daemon bridge setup
```

It runs the bridge as a service and prints a pairing string, once: one line that starts with `rho_pair_`. Paste it in **Add machine**, with **WebSocket bridge** chosen. It carries the bridge's address, the machine's name and a token. Running setup again prints a new string and ends the old one: paste the new one in the machine's **Token** row. If its address changed, the machine moves there.

A client already connected to the machine can make a one-time pairing string instead, for Rho UI to trade on the bridge for a token of its own. Paste it the same way; `rho machines pair` on the machine prints one too. It works once, within 10 minutes of being made, and the token it gets is named for this computer's hostname, unless the string chose a name. The bridge itself must run Rho 3.12 or later: after updating Rho there, restart the bridge.

For a bridge you run yourself, as on Windows or before Rho 3.12, paste the token that `rho daemon token rotate rho-ui` prints instead, then type the bridge's address in the field that appears, such as `ws://100.101.102.103:8766`. Keep the bridge running as a service there, from the same Rho as the daemon: a bridge from an older Rho can't relay a newer daemon to Rho UI.

- **The token is you on that machine.** Anyone who holds it and can reach the bridge can do anything you can there, as with an ssh key without a passphrase. Rho UI keeps it only in the OS keychain, never in its settings, and deletes it when you remove the machine. On Linux that needs gnome-keyring or KWallet; without either, Rho UI refuses the machine, and while the keychain is locked it waits for you to unlock it and press **Try again**. Revoke the token there with `rho daemon token revoke rho-ui` to cut Rho UI off, or with the name `rho daemon token list` shows for one from a one-time string.
- **Which addresses take `ws://`.** `ws://` sends the token unencrypted. Rho UI uses it freely to loopback and to Tailscale (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`), whose WireGuard encrypts it. To another private address, such as `192.168.1.20`, it asks whether you trust the network you reach it on, and asks again on any other: it tells networks apart by their gateway's hardware address, so a café's `192.168.1.0/24` isn't your home's. To a public address it refuses `ws://`: put TLS in front of the bridge, such as a tunnel, and use `wss://`. Rho UI checks a `wss://` bridge's certificate as the OS checks a browser's, so a CA you added to the system's trust settings works. A self-signed certificate works only once you trust it there too, as on macOS by setting it to Always Trust in Keychain Access, and only when it names the bridge's name or IP address in its subject alternative names and isn't a CA certificate: `openssl req -x509` makes one unless you pass `-addext basicConstraints=critical,CA:FALSE`. macOS and iOS also refuse a certificate valid for more than 825 days. A refused certificate stops Rho UI reconnecting until you choose Reconnect, even when a network on the way, such as a hotel's sign-in page, answered with its own; a connection that was only stalled is kept, in case it comes back.
- **Names.** The bridge accepts its own address and the loopback names only, and setup adds the machine's Tailscale or NetBird names. To reach it by another name, such as a tunnel's hostname, pass `--allow-host NAME` to setup or the bridge.
- **What runs over it.** Sessions, and with Rho 3.11 or later there, its files, git and pull requests; with Rho 3.12 or later, its terminal too. Installing Rho still needs ssh.
- **Updating Rho.** With Rho 3.11 or later there, **Update** on the machine's **Rho** row in **Settings → Machines** has the daemon update Rho itself, the way it was installed, then restart into it once nothing would be cut short. Before 3.11, update Rho in a terminal there once. With a Rho newer than 3.11.0 there, Rho UI offers **Update** only when the daemon finds a newer Rho out, which it looks up on GitHub from that machine. A 3.11.0 daemon can't tell, so its row always offers **Update**. If the daemon doesn't come back after the update, as when the bridge's service stopped, restart the bridge there.

## Phones and other devices

A phone, or another Rho UI, reaches a machine over its bridge as a **device**, with access of its own. **Pair device…** in **Settings → Machines** pairs one with the machine selected, or this machine when no machine is; `rho machines pair` in a terminal there does the same. It shows a one-time pairing string, as a QR code to scan with Rho on the phone, and as text to paste. The string works once, within 10 minutes of being made, and the new device shows under the machine as it redeems it. Closing the pairing doesn't end its code: it still works until it expires, so if someone else may have seen it, revoke whatever device redeems it.

- **The machine needs its bridge running**, set up with Rho 3.12 or later there by `rho daemon bridge setup`, or turned on by `rho machines pair` or by linking it with another machine. Where none is set up, **Pair device…** offers to turn one on, on the machine's Tailscale or NetBird address, port 8766. It offers the same for a stopped bridge set up on an IPv4 address of theirs or on loopback. One set up anywhere else, such as on a LAN address or behind a proxy, you start there yourself. A bridge turned on starts again after a reboot, until you run `rho daemon bridge remove` there. Under systemd, Rho also turns on lingering for your user, which `remove` leaves on. Without the bridge no device reaches the machine, but their tokens work again if a bridge runs there later. A linked machine can stay connected without it: unlink it to end its access.
- **A linked machine isn't a device.** It reaches the machine with sessions only, and isn't listed among its devices: see [What a linked machine may do](./machine-access).
- **Every device has full control of the machine**, as the bridge's own pairing string gives: it can do anything you can there.
- **Revoke** ends the device's access within seconds, its open connections included. Revoking the device Rho UI itself reaches the machine through cuts Rho UI off it too, until you pair it again. With an older Rho there, whose bridge may keep its devices elsewhere, a revoked device may keep access until Rho is updated on that machine. To revoke a device on every linked machine at once, see [Every linked machine at once](./every-linked-machine).

## Connections

Rho UI keeps one ssh connection to each machine, for its daemon, reads and terminals. It stays open for 10 minutes after Rho UI last used it, so a reconnect doesn't ask your agent again. With 1Password's agent, you approve the key once.

What a machine's daemon sends comes compressed, from Rho 3.11 on there, over ssh or its bridge. [In a browser](./browser), so does what the daemon on `rho-ui serve`'s machine sends. In principle, compressed sizes can give away text a session's tools read to someone who can both watch the network and put text in front of those tools, such as a web page one fetches. Where that matters, start Rho UI with `RHO_PROTOCOL_COMPRESSION=off`: it then compresses nothing on the link. A browser can't be told that, so for one, run the machine's daemon with it instead.

**A machine Rho UI can't reach when it opens**, as before the VPN is up, is tried again by itself, at first after a second and then less and less often, up to 3 minutes apart. **Reconnect** tries at once. What trying again can't fix waits for **Reconnect**: a refused key or token, an unknown host key, or Rho missing there.

**A machine whose SSH host changes** keeps its name, drafts and settings: edit **SSH host** in **Settings → Machines**. Its open sessions close, and its list then shows the sessions on the new host.

Open sessions stay open while their machine's connection comes and goes:

- **When the link stalls or drops**, as on a plane's wifi or when a laptop sleeps, Rho UI notices within about 5 seconds of nothing arriving, and connects again by itself for as long as the network is down; **Reconnect** tries at once. A link that only stalled stays meanwhile: whichever comes back first carries on. Open sessions say they are reconnecting; a message you send then waits, and goes once the machine is back. It runs once. A session picks up where it left off only if the daemon still holds it, which Rho does for a minute or two after the last client lets it go; one away longer replays whole. So past a minute, a laptop's sleep included, a session says it reloads rather than picks up. Over emulated plane wifi, a link dark for a few seconds carried on 1 to 4 seconds after it came back; one dark for longer took 9 to 17 seconds over ssh, most of it signing in again, and about 4.5 seconds over a bridge.

- **When the daemon restarts in place**, as it does to upgrade, Rho UI reconnects by itself, and open sessions with it. What you typed stays, and a message sent as it went is sent again once it's back. It runs once. If the daemon hasn't answered after 15 seconds, **Updates** says it didn't come back, with **Reconnect**.
- **When another Rho takes the daemon's place**, as `rho update` does when it installs Rho somewhere else, Rho UI waits 10 seconds for the new daemon, then starts one.
- **When the daemon stops**, as with `rho daemon stop` in a terminal, the machine shows as stopped, with **Start**. Rho UI never starts it by itself.
- **When the daemon exits unexpectedly**, as when it crashes, open sessions keep what they showed and wait for **Reconnect**.
- **A daemon older than Rho 3.8** doesn't say how it ends. Rho UI reconnects to it by itself only when it knows of the restart: an open session heard of it, an upgrade was waiting, or Rho UI is updating Rho there. Otherwise it waits for **Reconnect**, since it can't tell a restart from a stop.

## Syncing settings

**Sync settings**, in **Settings → Machines**, copies Rho's settings, model aliases and favorites, provider profiles, API keys, MCP servers, your hooks file, your [global instructions and prompt templates](./prompts) and your plugins from one machine to another, once. It doesn't keep them in step afterwards.

- **What can't be copied.** A plugin syncs only when it came from git, since the target fetches it again with its own `git` and credentials, on the same branch and folder. A plugin copied from a folder or linked to one names a folder on the source machine, so it can't be copied: install it on the target from git, or link a folder there. A setting the target's Rho doesn't have, or a value it doesn't take, such as a choice an older Rho lacks or [no cap on concurrent agents](./child-session-settings#the-agent-budget), can't be copied either. Project plugins aren't synced.
- **Secrets never pass through Rho UI.** API keys and MCP servers' header, environment and stored values go sealed from one daemon to the other: the target hands out a one-time key, the source seals its values to it, and only the target can open them. The page compares them the same way, so it can say whether the target already holds the same key without either side showing it. A secret the target already holds the same is left as it is. An MCP server's URL and command arguments aren't treated as secrets: they show on the page and in what Rho UI keeps for Revert, so keep tokens in its headers or environment.
- **An MCP server's stored secrets come with it.** They are the ones its `env_from_secret` and `headers_from_secret` name. Both machines need Rho 3.28 or later. When a secret can't come, because a Rho is older or the source has no value stored for it, the server is still copied, and the page says which secret is missing and on which machine to set it. The target then keeps any value it already has stored under that name for that server. If the server now points somewhere else, that value goes there, so the row starts unchecked when it replaces a server on the target.
- **Sign-ins.** A login, such as a subscription you sign in to in the browser, isn't copied: its row signs the target in instead. A key that comes from an environment variable on the source has no saved value to send, so it can't be copied: set it on the target. A key only the target has stays; a sync never removes one.
- **Hooks come without their scripts.** The hooks file is copied whole, but the programs its hooks run aren't: put them on the target first. If a hook names a program by a full path the target doesn't have, the target refuses the file. Replacing the file also drops the target's own hooks.
- **Prompt templates go by name.** `Review.md` and `review.txt` are the same template, so the target's own file gets the new text and keeps its name. Where a machine has two files of one name, the one its Rho uses counts. Files the source's Rho skips aren't copied, nor are the templates in its `config.toml`.
- **The order it writes in.** Provider profiles go first, then API keys, then model aliases and favorites, then MCP servers, then Rho's settings, then the hooks file, so nothing names a provider the target doesn't have yet. Each of these but the keys is written all at once. Keys are saved one by one, so one the target refuses shows why with Retry and the rest still go. If one changed on the target since the page read it, the sync stops there: what was written before it stays, and Revert undoes it, but nothing after it is written, plugins and prompts included. Check what differs now and sync again. If the target refuses one for what it holds, its rows show why with Retry, and the rest still go. Plugins, then instructions and prompt templates, come last, each on its own, so one that fails shows Retry and the rest still land. Instructions or a template that changed on the target since the page read it stays as it is there, even with Retry. The page then lists it again as it is now, for you to check. Syncing it then counts as a new sync, so Revert no longer undoes the earlier one. Revert writes these parts in the reverse order, plugins and prompts still last.
- **Not Rho UI's own settings.** A machine's icon and the list of machines itself belong to this Rho UI, and its name to that machine, so a sync doesn't copy them, and another Rho UI keeps its own list.
- **Rows that start unchecked.** Something only the target has would be removed from it, so it syncs only if you check it. So does a setting that Rho marks as belonging to one machine, such as the shell, and so do instructions or a prompt template that would replace the target's own.
- **Older Rho.** A target whose Rho can't write provider profiles, models, the hooks file, or instructions and prompt templates shows those rows as can't-copy. Update its Rho to copy them.
- **Settings that need a restart.** Some of Rho's settings apply on the target only once its Rho restarts; after a sync that wrote one, the page offers the restart.
- **A setting at its default** on the source resets it on the target, so the target follows its own default, unless that default differs.
- **Revert** puts back what the target had before the last sync to it, for 7 days after it. It stays with the computer the sync wrote to: point the machine at another one and Revert isn't offered there, but is again once a machine reaches the first. Rho before 3.16 doesn't say which computer it is, so there its address decides. Revert first reads the target again. Anything that changed there since the sync is left as it is now, unless you check it. A plugin replaced since by a copy of a folder can't be reverted, since Revert couldn't bring it back. A prompt template it removed comes back as `.md`, even if it was `.txt`, and removed instructions or templates that were links come back as plain files. Where Revert couldn't put a template back, as beside another file of its name, the sync doesn't take it. Rho UI keeps the old text of your hooks file, instructions and templates on this computer for Revert, so a token written in one is kept too. It keeps no API keys or MCP secrets: the target keeps the keys and MCP servers a sync replaced, with the stored secrets the sync wrote over, for 7 days, and puts them back itself. A server and its stored secrets go back together, and count as changed once either did. A newer sync to the same machine replaces the last one, and the target forgets what it kept of it. If Rho UI quits during a sync, the next one continues it instead, and Revert undoes both.
