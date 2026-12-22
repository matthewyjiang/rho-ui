---
title: Guest links
---

Run the proxy on the machine running the session.

**Moving from desktop sharing?** Revoke old links, stop the desktop forward and update all managing clients. [Update Rho](./update-rho) on the host if it lacks guest hosting. There's no desktop fallback. Never forward to both machines or to `rho-ui serve`, which exposes the whole app.

## Install or upgrade the pack

Opening **Share session** downloads the page guests see from Rho UI's GitHub release to the host, checked by SHA-256. A newer Rho UI replaces an older or hand-installed pack. Active links keep their loaded copy.

Install it by hand if the host lacks `curl` or internet access, or you reach it through a bridge. As the daemon user, set `RHO_HOME` to match the daemon. Replace `TAG` with a [release](https://github.com/matthewyjiang/rho-ui/releases) from v0.25.0 on. Don’t unzip it.

Linux or macOS:

```sh
(
  set -eu
  umask 077
  dir="${RHO_HOME:-$HOME/.rho}/guest"
  mkdir -p "$dir"
  cd "$dir"
  stage=$(mktemp -d .stage.XXXXXXXX)
  base=https://github.com/matthewyjiang/rho-ui/releases/download/TAG
  pack=rho-ui-guest-v1.zip
  for file in SHA256SUMS "$pack"; do
    curl -fsSL "$base/$file" -o "$stage/$file"
  done
  expected=$(awk -v p="$pack" '$2 == p {print $1}' "$stage/SHA256SUMS")
  if command -v sha256sum >/dev/null; then
    hash=$(sha256sum "$stage/$pack")
  else
    hash=$(shasum -a 256 "$stage/$pack")
  fi
  [ "${hash%% *}" = "$expected" ] || { echo 'Checksum mismatch' >&2; exit 1; }
  rm -f rho-ui-guest-v1.release
  mv -f "$stage/$pack" "$pack"
  rm "$stage/SHA256SUMS"
  rmdir "$stage"
)
```

Windows PowerShell:

```powershell
& {
  $ErrorActionPreference = 'Stop'
  $root = if ($env:RHO_HOME) { $env:RHO_HOME } else { "$HOME\.rho" }
  $dir = Join-Path $root guest
  $null = New-Item -ItemType Directory -Force -Path $dir
  $stage = (New-Item -ItemType Directory -Path "$dir\$([guid]::NewGuid())").FullName
  $base = 'https://github.com/matthewyjiang/rho-ui/releases/download/TAG'
  $pack = 'rho-ui-guest-v1.zip'
  foreach ($file in 'SHA256SUMS', $pack) {
    Invoke-WebRequest -UseBasicParsing "$base/$file" -OutFile "$stage\$file"
  }
  $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath "$stage\$pack").Hash
  if ((Get-Content -LiteralPath "$stage\SHA256SUMS") -notcontains "$hash  $pack") {
    throw 'Checksum mismatch'
  }
  $record = "$dir\rho-ui-guest-v1.release"
  if (Test-Path -LiteralPath $record) { Remove-Item -Force -LiteralPath $record }
  $target = Join-Path $dir $pack
  if ([IO.File]::Exists($target)) {
    [IO.File]::Replace("$stage\$pack", $target, "$stage\previous.zip")
    Remove-Item -LiteralPath "$stage\previous.zip"
  } else {
    [IO.File]::Move("$stage\$pack", $target)
  }
  Remove-Item -LiteralPath "$stage\SHA256SUMS"
  Remove-Item -LiteralPath $stage
}
```

## Share a session

Reserve a dedicated HTTPS origin without other apps or service workers. Restrict access with [Tailscale Serve](./guest-tailscale), [NetBird and Caddy](./guest-caddy) or [Cloudflare Access](./guest-cloudflare). Trust the proxy with text and keys. Preserve paths and `Origin`. Disable caching, body logging and POST retries.

Choose **Share session** in the desktop app. Enter the host’s dedicated origin without a path. Rho UI remembers the origin locally for that machine only on success. **Copy link** is available only once in the creating dialog. Lost it? Revoke and recreate.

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
