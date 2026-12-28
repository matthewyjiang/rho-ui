# TestFlight for iPhone

A merge never signs. A full desktop release tag such as `v1.2.3` on a commit in `main` requests an upload for internal testers. A trial tag such as `v1.2.3-test.1` does not. The phone keeps its own version (`0.2.0`), with the workflow run number and attempt as its build number. Desktop releases don't wait for it.

## Set up once

1. In **rho-ui → Settings → Environments**, create `ios-signing`. Under **Selected branches and tags**, add branch `main` and tag `v*`, nothing else. Require the repository owner as the only reviewer. Allow self-review so the owner can start runs, but disable administrator bypass. Leave `IOS_SIGNING_ENABLED` unset.
2. On the Mac used for rho-mobile, unlock the login keychain. Keep `~/Library/Application Support/rho-mobile-signing` intact. Have `gh` signed in as the owner, the Admin team key `AuthKey_<Key ID>.p8` and its Issuer ID (App Store Connect → Users and Access → Integrations → Team Keys). The same development certificate, registered iPhone and both development profiles must still be valid.
3. In a clean checkout of the reviewed `main` commit, run this in a private Terminal window, without `sudo`:

   ```sh
   /usr/bin/python3 -I -B phone/ios/mac_bootstrap.py
   ```

   Enter the Issuer ID and absolute path to the key. The script reads Apple records and packages the saved key with its existing certificate. It doesn't start Xcode, create or renew anything at Apple, or change rho-mobile. Type `STORE` to replace all eight environment secrets in rho-ui. If interrupted, leave signing off and repeat this step. If a key, certificate or profile is missing, stop and check the original setup; don't issue another certificate.
4. After all eight are confirmed, set the **repository** Actions variable `IOS_SIGNING_ENABLED` to `true`. Until then release tags skip signing and manual runs fail on Ubuntu.

## First export and upload

Run from the repository. Wait for each run and approve its deployment in Actions. **Check the workflow, event and exact commit before every approval.** Tags are unprotected. `v*` alone lets a different workflow on an arbitrary tagged commit request these secrets. Approve only TestFlight on reviewed `main` code; for a tag, check the full version and `git fetch origin main && git merge-base --is-ancestor RUN_SHA origin/main` using the run's commit, not the current tag.

```sh
gh workflow run testflight.yml --ref main -f upload=false
```

This signs and exports with Apple but does not upload. After both bundles pass verification, start a new run:

```sh
gh workflow run testflight.yml --ref main -f upload=true
```

To stop, delete the repository variable, cancel pending and running deployments, and reject any outstanding approvals. To remove access altogether, delete the eight environment secrets. Leave the Mac's key and the shared Apple certificate alone.
