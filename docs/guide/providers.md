---
title: Providers and sign-in
---

Sign-ins belong to each machine's Rho, and reach its sessions at once.

- **Keys from the environment**, such as `ANTHROPIC_API_KEY`, count as signed in but can't be changed or signed out in Rho UI.
- **Account logins on a remote machine** use a device code, for any browser, where the provider offers one.
- **Sign-ins made in a terminal** show the next time Settings opens.
- **A sign-out made elsewhere** shows only once a turn fails because of it. A session whose model isn't signed in still opens, and a message sent before you sign in fails, saying why.
- **In first-run setup, a server you run**, such as Ollama, is set up by its address and any API key. Rho UI writes the address to that machine's `config.toml` (`[providers.ollama]`) before it asks for its models, and keeps it even if the server didn't answer.
- **AWS Bedrock's AWS login** needs the AWS CLI on that machine. An expired session still counts as signed in until a turn fails.
- **A provider that takes neither a sign-in nor an address** isn't offered in first-run setup. Choose its model in Rho's terminal UI.

## CLIProxyAPI

The address is relative to the selected machine: `127.0.0.1` means that machine. Use the full API base, including any prefix and `/v1`. A blank key keeps the key for that address or uses none. Signing out removes the saved key, not the profile. Existing custom providers keep their own sign-in.

Rho saves the profile before discovering models. A failed discovery or skipped quota setup doesn’t undo the save.

## CLIProxyAPI quota

Monitoring requires a separate management key and a trusted v8 service with quota plugins. Set it up on the machine running Rho, using the dashboard URL or `/v8/management` root. The test checks advertised coverage, not remaining quota. Monitoring includes future eligible accounts.

Quota comes from the selected machine's monitor, not your sign-in. A machine can share it with a paired device that can use the matching CLIProxyAPI models, even without an API key. Use **Refresh quota** here or **Refresh** in [Limits](./limits). Neither fetches models or changes your selection.

Account numbers distinguish accounts within one reading. The same number can refer to a different account next time. A partial reading can omit accounts, and an unknown amount doesn't mean an exhausted quota.

## Model lists

Model lists are fetched when you sign in, so a model released later doesn't show until you refresh them, from **Models** in Settings or from a model search that finds nothing. A refresh uses the sign-ins of the machine it runs on and also reloads the models.dev catalog of model names and limits. When a provider's fetch fails, Rho keeps the list it had.

## The credential store

Rho keeps sign-ins in the OS keyring or in a file in Rho's home, and Settings can switch between them. A daemon started over ssh often can't reach the Secret Service on Linux, so a remote machine may need the file store. `RHO_CREDENTIAL_STORE` in Rho's environment overrides the choice.
