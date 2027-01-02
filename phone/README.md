# Rho on Native Shell

`src/lib.rs` mounts the Rust app on NSH 0.12.0. On iPhone the app reads SwiftUI's saved machines and Keychain tokens. Tap a session to follow it. The arrow sends or steers; clear the draft to stop a running turn. The shield beside the arrow opens the session’s mode, reasoning and model. Focus the editor to see all three. A crossed-out shield means Bypass. During a turn, you can cancel a waiting model switch from the same sheet. While a switch writes its summary, the arrow becomes Stop, which cancels it. An open lead can move to Claude Code from there, and a session on Claude Code back to Rho.

With Rho 3.39 or later, a message sent during a turn stays with the session until the agent reads it. It appears in a faint outline on every phone. Stop puts unread text above your draft. A message sent while a model switch waits for the turn to end still goes to the current turn, as on earlier versions.

Result cards appear where the session sent them. Tap a button to reply. A waiting card above the message box takes you back to the question. Tap Answer to open a form. Use Next to move between fields. Back leaves the form without sending it. Unsent edits stay in memory while the app is open, except for passwords.

Tap the pencil on Home to start a session. Pick a recent project or browse to a folder, then choose whether to work there or in a new worktree. For a goal that spans several projects on the same machine, tap New lead. Send opens the session with your first message.

Tap a picture in a message or a tool result to open it full screen. Pinch to zoom and drag to move around. In a bot chat, tool pictures stay in Details.

Tap Play on a `video` block in a reply to load a relative H.264 MP4 file from the session’s machine (up to 48 MiB and 30 seconds).

Tap the terminal icon in a session to open a shell in its folder. Go back to the session without closing the shell, or tap Terminals to switch shells, start another or close one. Tap the screen to type, tap Ctrl for one key, or hold an arrow to repeat it. Long-press a word and drag the handles to copy text.

With Rho 3.39 or later, the phone reconnects to its shells automatically. After restarting the app, opening a terminal resumes the most recent running shell in that folder. Terminals lists shells across folders on that machine. Tap × to end one. The machine can run ten kept shells and keeps the last 2 MiB of each shell’s output. A line in the terminal marks any missing output.

A shell expires after seven days disconnected. Restarting Rho or revoking the pairing ends it sooner. With older versions of Rho, losing the connection ends the shell. Its last screen stays visible and New shell starts another.

In a bot chat, press and hold a message to copy or select text, copy its ID or see when it was sent. In a private chat with a supported version of Rho, you can also reply to either person’s message or react to a bot message. Tap the quote in a sent reply to go back to the original. Choose **Show details** from the chat menu to see the bot’s notes and steps. **Shared** lists the links, pull requests, pictures, videos and files sent there. Hold one to copy its link or path, or to go to its message. In a channel, the menu also opens Discord. You can answer input cards there, but the message box and its settings are only for ordinary sessions and private chats.

Open a machine in Settings to add a bot there or change one’s name and look: its shape, color, eyes, material and depth. In a bot chat, the chat menu opens the same page. If the bot is on Discord, **Update Discord picture** replaces its picture there too. Older versions of Rho let you rename a bot, and add one with one of six faces.

Other platforms start unpaired. From this directory on Linux with GTK 4 development libraries:

```sh
cargo run                              # native window
cargo test --locked                    # headless UI with FakeMachine
mise exec -- nsh test --target linux --headless  # empty state pictures in shots/
```

Only tests use the core's `test-support` feature.

## Checks on Linux

Use `mise install` here (not at the repository root). Install `libgtk-4-dev` and `xvfb` on Ubuntu. In a shell with the tools from `mise.toml`:

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
mkdir -p shots
xvfb-run -a nsh test --target linux --headless
```

In **Settings → Theme**, choose a light theme and a dark theme. **System** follows the phone and lets you preview either theme without switching the whole app. **Light** and **Dark** keep one appearance until you choose another. Choices stay on this phone.

From the repository root, `RHO_UPDATE_PHONE_THEMES=1 cargo test -p rho-ui phone_catalog_matches_bundled_themes` refreshes `catalog.json` from Rho UI’s bundled themes. The Android package and emulator run in [Phone CI](../.github/workflows/phone.yml).

## Install on Android

On an arm64 phone, open [Releases](https://github.com/matthewyjiang/rho-ui/releases), find the newest `phone-v` release and open `rho-phone-<version>-arm64.apk`. If Android asks, allow your browser to install apps. Open the next APK the same way to update without losing your machines.

To get updates with [Obtainium](https://obtainium.imranr.dev), open this link on the phone: [Add Rho to Obtainium](https://apps.obtainium.imranr.dev/redirect?r=obtainium://app/%7B%22id%22%3A%22com.matthewyjiang.rho%22%2C%22url%22%3A%22https%3A%2F%2Fgithub.com%2Fmatthewyjiang%2Frho-ui%22%2C%22author%22%3A%22matthewyjiang%22%2C%22name%22%3A%22Rho%22%2C%22additionalSettings%22%3A%22%7B%5C%22filterReleaseTitlesByRegEx%5C%22%3A%5C%22%5Ephone-v%5C%22%2C%5C%22versionExtractionRegEx%5C%22%3A%5C%22%5B0-9.%5D%2B%24%5C%22%7D%22%7D). It follows only the `phone-v` releases, not Rho UI’s desktop ones.

To refresh the Android icon from the iPhone artwork, run `ffmpeg -i ios/Rho/Resources/AppIcon.icon/Assets/rho.svg -vf 'scale=320:320,pad=432:432:-1:-1:color=black@0' -frames:v 1 assets/rho.png` here.

### Publish an APK

Once, outside the repository, generate a signing key. Back up the keystore and password securely. Losing either means users must uninstall Rho and pair again to use a new key.

```sh
keytool -genkeypair -storetype PKCS12 -keystore rho.p12 -alias rho -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Rho"
```

Create the `android-signing` GitHub environment. Under **Deployment branches and tags**, choose **Selected branches and tags** and add only the branch `main`, no tags. Add two secrets to this environment, not the repository: `ANDROID_KEYSTORE_BASE64` (base64 of `rho.p12`) and `ANDROID_KEYSTORE_PASSWORD` (the same password for the store and key).

Print the certificate fingerprint and copy the `SHA256` value into the repository variable when prompted:

```sh
keytool -list -v -keystore rho.p12 -alias rho
gh variable set ANDROID_CERT_SHA256 --repo matthewyjiang/rho-ui
```

In **Actions → Phone release → Run workflow**, select `main` and enter the full TestFlight commit SHA. Leave **Publish a GitHub release** off to download a signed APK and checksum from the run. Turn it on to publish `phone-v<MARKETING_VERSION>` from [ios/project.yml](ios/project.yml). Use a new version for each release. To retry publication, start a new run for a fresh Android versionCode rather than rerunning failed jobs. If GitHub [refuses to tag an older commit](https://github.com/cli/cli/issues/9514) with HTTP 403 because workflows changed, build both platforms from the current `main` tip instead. If a tag or draft already exists, bump the version first.

Keep desktop updates on the desktop release. Edit phone releases only with `gh release edit phone-v<version> --latest=false`. If you delete the newest desktop release, run `gh release edit v<version> --latest` on the newest remaining desktop release.

## Link for iPhone on Linux

Use Rust's `aarch64-apple-ios` target, Swift 6.4.0 in mise and a Darwin Swift SDK with iPhoneOS 27.0 and `ld64.lld` at `~/.swiftpm/swift-sdks/darwin.artifactbundle` (see the paths in `ios/build.py`). From this directory:

```sh
python3 ios/build.py
file "${CARGO_TARGET_DIR:-target}/aarch64-apple-ios/release/rho"
```

This checks and builds the Rust library, copies the NSH resources and links `Rho/main.c` to the library. It doesn't build the Swift notification extension or run the app. `ios/project.yml` is the XcodeGen spec for `ios/Rho.xcodeproj`.
