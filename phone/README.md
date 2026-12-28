# Rho on Native Shell

`src/lib.rs` mounts the Rust app on NSH 0.11.1. On iPhone the app reads SwiftUI's saved machines and Keychain tokens. Tap a session to follow it. The arrow sends or steers; clear the draft to stop a running turn. The shield beside the arrow opens the session’s mode, reasoning and model. Focus the editor to see all three. A crossed-out shield means Bypass. During a turn, you can cancel a waiting model switch from the same sheet.

Other platforms start unpaired. From this directory on Linux with GTK 4 development libraries:

```sh
cargo run                              # native window
cargo test --locked                    # headless UI with FakeMachine
mise exec -- nsh test --target linux --headless  # empty state pictures in shots/
```

Only tests use the core's `test-support` feature.
