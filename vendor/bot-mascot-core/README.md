# bot-mascot-core

`src/` comes from `crates/bot-mascot-core` in [bot-mascot](https://github.com/orbiq-one/bot-mascot), at the SHA-256 commit in `Cargo.toml`. The only change to the Rust source is formatting: `cargo fmt --all` follows path dependencies. Rho UI uses the animator and prepared frames with the [flat renderer](../bot-mascot-render); update both together. The standalone manifest expands the inherited package and dependency values, drops publishing metadata and the workspace README link, and disables publication.

Keep both MIT notices: [bot-mascot](LICENSE) and [Open Bot Avatar](LICENSE-open-bot-avatar), the [original project](https://github.com/DominikScholz/open-bot-avatar) credited upstream.

To update, check out the new revision directly with Git and verify `git rev-parse HEAD` and a clean tree. Copy that crate's `src/` to a staging directory and run `rustfmt --edition 2024 src/lib.rs` there with the repo toolchain. Replace the vendored `src/` and compare with `diff -r` against the formatted copy. Review both manifests and notices, update the pin, refresh the workspace lockfile and run the bot UI tests and web Clippy.
