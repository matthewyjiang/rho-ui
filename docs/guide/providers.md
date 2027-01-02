---
title: Providers and sign-in
---

Sign in under **Settings → Models → Providers**. Sign-ins belong to that machine's Rho and reach its sessions at once.

- **Keys from the environment**, such as `ANTHROPIC_API_KEY`, count as signed in but can't be changed or signed out in Rho UI.
- **Account logins on a remote machine** use a device code, for any browser, where the provider offers one.
- **Sign-ins made in a terminal** show the next time Settings opens.
- **A sign-out made elsewhere** shows only once a turn fails because of it. A session whose model isn't signed in still opens, and a message sent before you sign in fails, saying why.
- **AWS Bedrock's AWS login** needs the AWS CLI on that machine. An expired session still counts as signed in until a turn fails.

## Setting up a provider

Rho checks what you typed when you save, and keeps all of it or nothing.

For a server you run, such as Ollama, CLIProxyAPI or a custom one, enter the full API address, including any `/v1`. `127.0.0.1` means the selected machine. If the server lists no models, name one it serves.

- **A saved key stays with its server.** With another host or port the key isn't sent, and saving without a new one removes it.
- **CLIProxyAPI keeps a key for each address.** Use an API key, not the management key.

## CLIProxyAPI quota

Monitoring requires a separate management key and a trusted v8 service with quota plugins. It can be set up only on the machine running Rho, with the dashboard URL or `/v8/management` root. The test checks advertised coverage, not remaining quota. Monitoring includes future eligible accounts.

Quota comes from the selected machine's monitor, not your sign-in. A machine can share it with a paired device that can use the matching CLIProxyAPI models, even without an API key. Use **Refresh quota** here or **Refresh** in [Limits](./limits). Neither fetches models or changes your selection.

Account numbers distinguish accounts within one reading. The same number can refer to a different account next time. A partial reading can omit accounts, and an unknown amount doesn't mean an exhausted quota.

## Model lists

Rho fetches models at sign-in. For newer models, refresh under **Settings → Models → Shown models** or from an empty search result. A refresh uses the sign-ins of the machine it runs on and also reloads the models.dev catalog of model names and limits. When a provider's fetch fails, Rho keeps the list it had.

## The credential store

Under **Models → Providers**, choose the OS keyring or a file in Rho's home for sign-ins. A daemon started over ssh often can't reach the Secret Service on Linux, so a remote machine may need the file store. `RHO_CREDENTIAL_STORE` in Rho's environment overrides the choice.
