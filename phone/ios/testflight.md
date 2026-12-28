# TestFlight for iPhone

Only a manual run on protected `main` can sign. The phone and notification extension use version `0.2.0`. The build number is the workflow run number and attempt, such as `12.1`.

## Set up once

1. In **rho-ui → Settings → Environments**, create `ios-signing`. Under **Selected branches and tags**, add only the branch `main`. Check that there is one rule and no reviewer. Leave the Actions variable `IOS_SIGNING_ENABLED` absent. If the environment already has secrets you didn't put there, stop: you can't recover their values from GitHub.
2. Use the Mac that set up rho-mobile. Unlock the login keychain and keep `~/Library/Application Support/rho-mobile-signing` intact. You need `gh` signed in as the owner, the Admin team key `AuthKey_<Key ID>.p8` and its Issuer ID (App Store Connect → Users and Access → Integrations → Team Keys). The registered iPhone and development certificate must still be active, with over 30 days left on the certificate. In a private Terminal, from a clean checkout of the reviewed `main` commit, run without `sudo`:

   ```sh
   /usr/bin/python3 -I -B phone/ios/mac_bootstrap.py
   ```

   Enter the Issuer ID and absolute key path at the hidden prompts. The script reads the team records and packages the saved key with its existing certificate. If either is missing, stop and check the original setup. Don't make another certificate.
3. If Apple returns both matching managed profiles, skip to `STORE`. Otherwise expect a request to type `XCODE`. This needs Xcode 26 or later, opened once with the iOS platform installed. It can create or renew profiles at Apple. It builds two tiny apps, then signs them again offline. Other processes can see identifiers and the key path in Xcode's arguments, not the key or passwords. If it stops, check the developer portal before retrying. On a repeat attempt, type `EXPECTED` only if you recognize every certificate. Don't revoke anything: rho-mobile uses the same identity.
4. Check that the script lists eight names in `matthewyjiang/rho-ui` → `ios-signing`. Type `STORE` to **replace all eight**. Wait for “All eight secrets are stored. Signing is still off.” If interrupted, keep signing off and repeat from step 2, even after a partial write. A hard shutdown can leave a private `rho-setup-*` folder under `$TMPDIR` with builds, profiles, identifiers, public certificates and encrypted key material. The random passwords aren't saved there. Delete the leftover folder after setup stops; don't share it.
5. After the workflow is merged, enable signing and check that the value reads `true`:

   ```sh
   gh variable set IOS_SIGNING_ENABLED --body true
   gh variable get IOS_SIGNING_ENABLED
   ```

## Export, then upload

From the rho-ui checkout, run:

```sh
gh workflow run testflight.yml --ref main -f upload=false
```

Wait for a green run in Actions with both bundles verified. This signs and exports with Apple, without uploading. If the unsigned archive passed but you see “offline development archive failed” after using downloaded profiles, switch off below, repeat setup with `--xcode` after `mac_bootstrap.py`, then enable and retry export. Only after a successful export, start a fresh run:

```sh
gh workflow run testflight.yml --ref main -f upload=true
```

Check TestFlight for the new internal build. If the upload stops, check whether Apple received it before starting another run.

To switch off, cancel outstanding runs in Actions and run `gh variable delete IOS_SIGNING_ENABLED`. Verify the variable is absent. To undo setup, delete the eight environment secrets and remove the empty environment. Leave rho-mobile, the Mac's saved key and the Apple certificate alone. Switching off doesn't withdraw an uploaded build.

## Still untested on a Mac

- The whole setup in this repository, including the new key-file prompt and read-only selection of an existing identity.
- Downloading and recognizing Xcode-managed profiles through the API; it may return none.
- The opt-in stub builds with this project's entitlements, interruption marker and keychain cleanup.
- Writing or replacing the eight secrets in rho-ui and the first runner archive, export and upload.
