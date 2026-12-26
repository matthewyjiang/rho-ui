# AGENTS.md

Rho UI is the desktop app for Rho. See docs/architecture.md for the crate layout, docs/guide/ for behavior, and docs/testing.md for tests.

Every pull request follows [CONTRIBUTING.md](CONTRIBUTING.md). Read its "What we check before merging" before you plan a change: it says what to ask first and what we don't take.

In prose (the docs site and README) write "Rho UI" and "Rho". Keep `rho-ui` and `rho` lowercase in code and for commands, crates, repos and paths.

`docs/` is also the docs site, built with Astro and Starlight and published to GitHub Pages from main (`npm run docs:dev` to preview). `docs/old-urls.txt` lists every URL the site has served: keep each one working, with a page or a redirect, and add to the list rather than remove from it. A page takes its title from its `title:` frontmatter, not a `#` heading. The homepage is `docs/src/pages/index.astro`, the top bar `docs/src/site.ts` and the sidebar `docs/src/nav.ts`. `docs/src/theme/` is a copy of rho's docs theme, shared by both sites: don't edit it here; change it in rho, then run `docs/sync-theme.sh`. `docs/guide/` is the user guide. It covers what a user can't learn by using the app: setup, requirements, concepts, limits, and behavior that would surprise them. Don't narrate the UI (what a button does, what a row shows); the app shows that itself. Each guide page is one concept, named for the concept rather than where it sits in the window, and stays within 500 words (`docs/check-guide.mjs`); a Rho version a feature needs goes in `guide/versions.md`, not inline. When a change alters any of those, update the guide. Its screenshots come from the headless UI tests through `uv run docs/shots.py`.

In chat, keep Markdown link labels short. Write `Merged [#451](url)` rather than `[Merged PR #451](url)`. Use a short hash for a commit and the repo name for a repository.

## Skills

Repo skills live in `.agents/skills`:

- `rust-best-practices`: load it before writing or changing any Rust here. Follow it.
- `rust-review`: use it to review Rust changes before you hand them back.
- `rust-port`: for porting code from another language to Rust.
- `rho-ui-test-selection`: load it before adding, growing, reviewing, or deleting tests. Every test needs a failure mode, one owner layer, and a gap. Ported from rho's `rho-test-selection`; edit it here.

The three Rust skills come from [BeautifulRust](https://github.com/morganlinton/BeautifulRust) (MIT, commit `edd3e86`). Update them by copying the skill folders again; don't edit them in place.

For UI work in `crates/rho-ui`, follow GPUI Kit's own guides: https://gpui-kit.com/docs/coding-guides.md and https://gpui-kit.com/docs/design-guides.md. Never invent a GPUI or GPUI Kit API. Check the source of the exact version in `Cargo.lock`.

Use GPUI Kit's components (`gpui_kit::component`, `gpui_kit::base`); don't build an element Kit already has. `gpui_kit` also re-exports raw GPUI: use that only for layout, or with a comment saying Kit lacks the element.

## Rules

- `rho-ui-core` has no GUI code. It talks to the rho daemon through `rho-protocol`, and draws the `ui` tool's surfaces with `rho-a2ui`, rho's A2UI core; it uses nothing else of rho's: never depend on `rho-sdk`. Its one Tokio runtime is for the daemon socket and the ssh connection that carries a remote one only, because `rho-protocol`'s client and russh need it. Keep everything else off it: the public API is plain futures that the UI awaits on GPUI's executors.
- Use crates.io for `rho-protocol` and `rho-a2ui`. For unreleased work, pin only what you need to a full SHA merged into Rho's `main`. Restore crates.io in the Rho UI release PR (see [Releases](docs/architecture.md#releases)). Don't work around something it lacks: say what is missing, so it can be added in rho.
- Lints are set once in the root `Cargo.toml` (`[workspace.lints]`, from BeautifulRust's `lints.toml`) and `clippy.toml`. Every crate opts in with `[lints] workspace = true`. Fix a lint rather than silencing it. When one is wrong for an item, use `#[expect(clippy::name, reason = "...")]` on that item.
- Nothing here is published to crates.io (`publish = false`).
- rho-ui is released, but writes no migrations and keeps no compatibility code for old formats. Its state database keeps users' data across updates by growing additively (below).
- rho-ui keeps the settings the user chooses in a text file (`settings.rs`, in the config directory), and everything it remembers between runs in one SQLite database (`store::StateDb`, schema in `store.rs`). New state gets a table there, or a `store::Key` in its `kv` table; never a file of its own. A new table goes in `store::ADDED`, made where missing on every open, with no `SCHEMA_VERSION` bump, so existing databases keep their data. Changing or removing a table still bumps `SCHEMA_VERSION`: a database of another version starts over empty.
- SQL in rho-ui goes through `StateDb` and finds its rows by the primary key or a `UNIQUE` one: it runs on the UI thread, some of it as the user types. Read a whole table only where a person makes its rows by hand, and then once, at start. A table that gains a row for each session needs a cap and something that removes rows, and stays out of the image a page loads (`store::image`).
- Don't commit probes: measurement tests, timing scripts, one-off checks. Run them locally, put the numbers they give in the comment or PR body that needs them, and delete them before you hand back.
- Commit messages are one-line [Conventional Commits](https://www.conventionalcommits.org): `type(scope): summary`, e.g. `fix(transcript): keep the scroll position on resize`. No body.
- UI copy is opt-in: omit descriptions, hints, footers, tooltips, and empty-state subtitles unless the text changes what the user does or warns of a surprise (irreversible loss, a non-obvious side effect, or a concrete constraint/error). Don't restate the label, narrate adjacent buttons/shortcuts, explain expected behavior (e.g. live reload, keeping the old version on failure, reconnecting), or leak internal plumbing (config paths, lookup order, protocol/library names like GPUI Kit or A2UI).
- UI copy uses one name for each thing. The app is "Rho UI" (`rho-ui` only for the command and package), its daemon "Rho", or "Rho on <machine>", never "daemon". "Search conversations" searches what was said; "Filter sessions" narrows the sidebar.
- One word per command: **Refresh** reads again what is shown, **Retry** repeats what failed, **Reconnect** is for a connection, **Reload** changes what runs (hooks, servers, sessions) or loads a web page anew. The label of a button or menu item that opens a dialog before it acts ends in "…".
- Text keeps its font weight whatever its state (selected, hovered, open, running, unread): show the state with color, a background or an icon.
- A feature works in the desktop app and in the browser, or its PR adds a gap to `web_gaps.rs` that says why not. A new gap is Matt's decision, not the author's: ask him before the PR merges. A control that can't work in the page stays there only if nothing else in the page does its job, and then a click says why.
- A PR that adds a view, a menu or a dialog adds its line to `tests/browser/views.json`.
- Check UI changes with the headless UI tests in `crates/rho-ui/src/ui_tests.rs`, and look at the screenshots in `target/ui-shots/`. Don't drive the user's live desktop with `wtype` or screenshots of their screen: they may be using it.
- A UI test finds elements by `ElementId` (GPUI Kit controls register themselves; custom elements need `.test_support()`). Assert both what the user sees and the session state.

## Before you hand back

```bash
cargo fmt --all
cargo clippy -j 12 --all-targets -- -D warnings
cargo test -j 12
```

Send build and test output to a temp file and read only the parts you need.
