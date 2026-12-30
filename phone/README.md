# Rho on Native Shell

`src/lib.rs` mounts the Rust app on NSH 0.11.1. On iPhone the app reads SwiftUI's saved machines and Keychain tokens. Tap a session to follow it. The arrow sends or steers; clear the draft to stop a running turn. The shield beside the arrow opens the session’s mode, reasoning and model. Focus the editor to see all three. A crossed-out shield means Bypass. During a turn, you can cancel a waiting model switch from the same sheet.

With Rho 3.39 or later, a message sent during a turn stays with the session until the agent reads it. It appears in a faint outline on every phone. Stop puts unread text above your draft. A message sent while a model switch waits for the turn to end still goes to the current turn, as on earlier versions.

Result cards appear where the session sent them. Tap a button to reply. A waiting card above the message box takes you back to the question. Tap Answer to open a form. Use Next to move between fields. Back leaves the form without sending it. Unsent edits stay in memory while the app is open, except for passwords.

Tap the pencil on Home to start a session. Pick a recent project or browse to a folder, then choose whether to work there or in a new worktree. For a goal that spans several projects on the same machine, tap New lead. Send opens the session with your first message.

Tap a picture in a message or a tool result to open it full screen. Pinch to zoom and drag to move around. In a bot chat, tool pictures stay in Details.

Tap the terminal icon in a session to open a shell in its folder. Go back to the session without closing the shell, or tap Terminals to switch shells, start another or close one. Tap the screen to type, tap Ctrl for one key, or hold an arrow to repeat it. Long-press a word and drag the handles to copy text.

With Rho 3.39 or later, the phone reconnects to its shells automatically. After restarting the app, opening a terminal resumes the most recent running shell in that folder. Terminals lists shells across folders on that machine. Tap × to end one. The machine can run ten kept shells and keeps the last 2 MiB of each shell’s output. A line in the terminal marks any missing output.

A shell expires after seven days disconnected. Restarting Rho or revoking the pairing ends it sooner. With older versions of Rho, losing the connection ends the shell. Its last screen stays visible and New shell starts another.

In a bot chat, tap a message to copy it or see when it was sent. Choose **Show details** from the chat menu to see the bot’s notes and steps. In a channel, the menu also opens Discord. You can answer input cards there, but the message box and its settings are only for ordinary sessions and private chats.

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

## Link for iPhone on Linux

Use Rust's `aarch64-apple-ios` target, Swift 6.4.0 in mise and a Darwin Swift SDK with iPhoneOS 27.0 and `ld64.lld` at `~/.swiftpm/swift-sdks/darwin.artifactbundle` (see the paths in `ios/build.py`). From this directory:

```sh
python3 ios/build.py
file "${CARGO_TARGET_DIR:-target}/aarch64-apple-ios/release/rho"
```

This checks and builds the Rust library, copies the NSH resources and links `Rho/main.c` to the library. It doesn't build the Swift notification extension or run the app. `ios/project.yml` is the XcodeGen spec for `ios/Rho.xcodeproj`.
