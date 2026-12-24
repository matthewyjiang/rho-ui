# Contributing

Thanks for contributing. Keep changes small and focused on one concern.

## Setup

You need Rust and Zig at the versions in [`mise.toml`](mise.toml) (`mise install` gets both), and the build tools and system packages for your OS in GPUI Kit's [installation guide](https://gpui-kit.com/docs/installation/). The README's [Development](README.md#development) section has the commands for the browser and release builds.

From the repo root:

```bash
cargo run -p rho-ui
cargo test
```

Running sessions in the app also needs [Rho](https://github.com/matthewyjiang/rho). The tests don't: they use a fake daemon. On Linux the UI tests draw with Mesa's lavapipe, whatever your GPU (`mesa-vulkan-drivers` on Ubuntu and Debian). On Windows they need a Vulkan driver.

[docs/architecture.md](docs/architecture.md) explains the crates and how the app talks to Rho's daemon. [docs/testing.md](docs/testing.md) explains the tests.

## Pull requests

- Use [Conventional Commits](https://www.conventionalcommits.org/) for the PR title and commits: `type(scope): description`, on one line with no body. Types: `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`. Description is imperative and lowercase, with no trailing period.
- Fill in the pull request template. It asks about screenshots, the state database, docs and Rho's terminal UI.
- If an AI made the change, end the PR body with one factual line naming the model and harness. If several models were used, name each one and what it did.
- Before a code PR, run these. Title or body-only updates do not need a rebuild.

  ```bash
  cargo fmt --all
  cargo clippy --all-targets -- -D warnings
  cargo test
  ```

  On Linux, CI also runs `cargo xtask clippy-web` (the browser build) and `cargo xtask check-test-timing` (tests that wait on the clock).

- CI checks a PR on Linux and Windows, but on macOS only after the merge, about every 8th one. If your change affects macOS, say in the PR whether you tried it there.
- For a UI change, run `RHO_UI_SHOTS=1 cargo test -p rho-ui ui_tests` and look at the screenshots it saves in `target/ui-shots/`.
- Update the README and `docs/` when a change makes them wrong or a user needs to know about it. With Node 22 (22.23.4 or later), `npm ci && npm run docs:dev` previews the docs site.
- Do not commit benchmarks, timing scripts or one-off checks. Put their results in the PR body.
- New or expanded tests follow [`.agents/skills/rho-ui-test-selection/SKILL.md`](.agents/skills/rho-ui-test-selection/SKILL.md). Test a failure mode, not copy. Interactive behavior uses the headless UI tests in `crates/rho-ui/src/ui_tests.rs`.

## Code

[AGENTS.md](AGENTS.md) has the full rules, for people as well as agents. The main ones:

- `rho-ui-core` has no GUI code. Views and input go in `rho-ui`.
- Use [GPUI Kit](https://gpui-kit.com/docs/)'s components instead of building an element it already has.
- If `rho-protocol` or `rho-a2ui` lacks something you need, don't work around it. Open an issue or PR in [rho](https://github.com/matthewyjiang/rho) to add it there first.
- Fix a lint rather than silencing it.

## License

Rho UI is MIT licensed. Contributions are under the same license.
