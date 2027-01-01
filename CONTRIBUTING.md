# Contributing

Thanks for contributing.

## Setup

You need Rust and Zig at the versions in [`mise.toml`](mise.toml) (`mise install` gets both), and the build tools and system packages for your OS in GPUI Kit's [installation guide](https://gpui-kit.com/docs/installation/). On Linux and Windows it also needs libclang (`libclang-dev` on Ubuntu and Debian, LLVM on Windows). The README's [Development](README.md#development) section has the commands for the browser and release builds.

From the repo root:

```bash
cargo run -p rho-ui
cargo test
```

Running sessions in the app also needs [Rho](https://github.com/matthewyjiang/rho). The tests don't: they use a fake daemon. On Linux the UI tests draw with Mesa's lavapipe, whatever your GPU (`mesa-vulkan-drivers` on Ubuntu and Debian), and one needs DejaVu Sans Mono (`fonts-dejavu-mono`). One server test there starts a bus of its own with `dbus-daemon`. On Windows they draw with lavapipe too, and fail without it: CI installs it in [`.github/actions/setup/action.yml`](.github/actions/setup/action.yml).

[docs/architecture.md](docs/architecture.md) explains the crates and how the app talks to Rho's daemon. [docs/testing.md](docs/testing.md) explains the tests.

## Phone

For changes only in `phone/`, run the [phone checks](phone/README.md#checks-on-linux) there instead of the root commands. Check the NSH pictures in `phone/shots/`. The GPUI Kit guides, browser and `web_gaps.rs`, `views.json`, desktop UI tests and SQLite rules don't apply to this app.

When changing a shared crate's version or dependencies, run `cargo fetch --manifest-path phone/Cargo.toml` from the root and commit any changes to `phone/Cargo.lock` too.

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

- `cargo xtask check-architecture` checks production Rust files (1,000 lines, including inline tests) and the field counts of `RhoApp` and `SessionView`. Larger files have ceilings in `xtask/architecture.json`. [Move a responsibility with its state](docs/architecture.md#splitting-a-view), not just part of an `impl` into another file. After a split, run `cargo xtask check-architecture --refresh` to lower the ceilings. CI rejects new or raised ceilings.
- CI checks a PR on Linux and Windows, but on macOS only after the merge, about every 8th one. If your change affects macOS, say in the PR whether you tried it there.
- For a UI change, run `RHO_UI_SHOTS=1 cargo test -p rho-ui ui_tests` and look at the screenshots it saves in `target/ui-shots/`.
- Update the README and `docs/` when a change makes them wrong or a user needs to know about it. With Node 22 (22.23.4 or later), `npm ci && npm run docs:dev` previews the docs site.
- Do not commit benchmarks, timing scripts or one-off checks. Put their results in the PR body.
- New or expanded tests follow [`.agents/skills/rho-ui-test-selection/SKILL.md`](.agents/skills/rho-ui-test-selection/SKILL.md). Test a failure mode, not copy. Put headless UI scenarios in the matching feature module under `crates/rho-ui/src/ui_tests/`, or declare a new one in `ui_tests.rs` beside the shared harness.

## What we check before merging

Most review rounds go to these points. Read them before you start, and go through them again before you mark a pull request ready.

**Ask first.** Open an issue with the problem and your idea, a few lines are enough, before you build:

- a setting or flag, a new look, or a new way to do something the app already does
- anything that needs a change in Rho or GPUI Kit: that comes first, there

Look through open and recently merged pull requests as well. If one covers the same ground, build on it or say how yours differs.

**Size**

- One change per pull request. A rule comes first, the places that use it after, in parts that can be reviewed one by one: [#736](https://github.com/matthewyjiang/rho-ui/pull/736) kept only the rule for a phone, and its menus became [#780](https://github.com/matthewyjiang/rho-ui/pull/780).
- It is the smallest version that works. Work a value out where it is used instead of storing a copy, and measure a size instead of writing it down twice.
- For each cache, limit, wrapper and new type, name the case that needs it today. If you can't, leave it out.

**On every screen**

- It works with a finger and with a mouse. A narrow window on a computer gets the phone's layout but has a mouse: all that hovering shows in a wide window can be reached there too.
- Layout goes by the room there is. A side chat can be narrow in a wide window, and a phone's keyboard leaves a short page.
- No control ends up outside the window, and no two areas to tap overlap.
- What waits for the user, such as an approval, is always in sight.
- Nothing moves under the reader when a turn ends, a list loads or a button appears.

**When things go wrong**

- Try it with a slow Rho, one that refuses, one that is gone, and an older one. The app says which of these it is, and goes on by itself when Rho is back.
- An old answer that comes late doesn't undo what the user just did.

**Proof**

- A changed look has pictures from before and after, on a current `main`, in a wide window and at a phone's width (390 px).
- A new test fails without your change, and for the reason its comment gives.
- A pull request for speed has numbers from before and after, how they were measured, and on how much data.
- Say what you ran and what you didn't, such as a real phone or macOS.
- Before you mark it ready, merge `main` if it changed what you touch, and check that it still builds. CI doesn't run again when `main` moves.

**What we don't take**

- a setting for one particular setup, or a second way to do something the app already does
- a workaround here for a fault in Rho or GPUI Kit
- tests that read our own source code, and test tooling that is harder to understand than what it checks

## Code

[AGENTS.md](AGENTS.md) has the full rules, for people as well as agents. The main ones:

- `rho-ui-core` has no GUI code. Views and input go in `rho-ui`.
- Use [GPUI Kit](https://gpui-kit.com/docs/)'s components instead of building an element it already has.
- Fix a lint rather than silencing it.

## License

Rho UI is MIT licensed. Contributions are under the same license.
