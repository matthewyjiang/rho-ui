---
title: Testing
---

```bash
cargo test
```

CI (`.github/workflows/ci.yml`) runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` on Linux and Windows for every pull request and push to `main`, and on macOS about every 8 merges to `main`, with the toolchain `mise.toml` pins. It builds with the `ci` profile (`--profile ci`), dev without debug info. Windows splits the tests over two jobs: the first runs the tests in `ui_tests`' submodules, the second everything else. A pull request isn't checked on macOS: what breaks there alone turns the next macOS run on `main` red, for a fix PR. The `macOS batch` job of each push to `main` lists the merges since the last macOS run, warns if that run failed, and starts one when there are 8. `gh workflow run ci.yml --ref <branch>` runs every check on a branch, macOS's included; macOS slots are few, so start one only for a change that needs it. CI uploads the full screenshot gallery on Linux. Other platforms save only images read by assertions, timeout diagnostics and, on macOS, terminal icons for manual review because the text system does not report missing glyphs. Look for `ui-shots-<os>` (`ui-shots-windows-2025-1` or `-2` for the Windows shards). A shard with no screenshots uploads no artifact. CI runs every test binary even when one fails (`--no-fail-fast`). On every OS CI has a decoder and sets `RHO_UI_REQUIRE_MEDIA`, so a video test that finds none fails; without it, as on your machine, the test says so and passes. Linux decodes with Ubuntu's FFmpeg 6. The `Media` workflow (`media.yml`) also runs `rho-ui-media`'s tests with FFmpeg 7 on Debian 13 and 9 on Arch, on `main` and for pull requests that change that crate; `gh workflow run media.yml --ref <branch>` runs it on any other branch. A change only to `docs/` or the repository's prose runs the docs build alone.

A test that can't run on Windows says so on the test itself. `#[cfg_attr(windows, ignore = "…")]` means it should run there once its reason is fixed: Rho UI still does the thing with a POSIX `sh` script, or the test scripts one. `#[cfg(unix)]` means it doesn't apply there: symlinks, a Unix socket, and the remote machine's scripts, which a test's fake ssh server runs with `sh`. A feature that reads a machine does so through its daemon's host calls, which the fake daemon serves on the test's own files and repositories, so it runs on Windows too. The check of an installed Rho is the exception: its fake `rho` is an `sh` script; that a missing Rho checks as missing runs everywhere.

On Linux, CI also runs clippy on the web build, for `wasm32-unknown-unknown` (`cargo xtask clippy-web`; see [In a browser](architecture.md#in-a-browser)). `crates/rho-ui/tests/serve.rs` runs `rho-ui serve` as a program in a temporary home, with a fake daemon behind a fake `rho`, and reaches it with rho-ui-core's own server link, as the page does: the daemon and scripts; the desktop app's settings and state database, shared; a remote machine, which `fake_sshd` plays and the server reaches through an ssh config that a wrapper `ssh` on its `PATH` hands `ssh -G`; and that only a page holding the token gets through. The browser test, below, opens the page itself.

The `web page in Chromium` job opens the web build in a headless Chromium, on `rho-ui serve` in front of the fake daemon (`tests/browser`), and fails on any panic, uncaught exception or error in the console, or a page that stopped. Run it with [uv](https://docs.astral.sh/uv/), on Linux or macOS; a change to the page needs only the first command and the last:

```bash
cargo xtask web --test
cargo build --profile ci --bin rho-ui --example browser-test-daemon
cd tests/browser
uv run playwright install chromium --no-shell
uv run pytest               # one step: uv run pytest -k terminal
```

A view that only has to open and draw is a line in `tests/browser/views.json` (below). Any other step is a function in `test_page.py`. Each has a page, a machine and a daemon of its own. To add one, do what the user does, then wait for its effect, never for a time:

```python
def test_enter_sends_a_prompt_once(page, daemon):
    open_session(page)
    page.type("list the files")
    page.press("Enter")
    page.click("approval-allow-once")
    page.wait("the reply", lambda: page.says("you chose"))
    assert daemon.prompts("tally") == 1
```

- `page` finds elements by the `ElementId` the headless UI tests use, not by position (`page.py`). An element that isn't one of Kit's controls needs `.test_support()`.
- `page.says` finds text on screen, `daemon` what the daemon got, such as `daemon.prompts("tally")`, and `machine.folder` the session's files. Something new to ask the daemon, or have it do, is a line in `daemon.rs`.
- `@on_each_computer` runs a step twice, with the browser saying it is on Linux and on a Mac; `page.press("Mod+c")` presses Ctrl or Cmd to match. `@on_a_phone` gives it a phone's page, 390 px wide, which takes a finger (`page.tap`).
- `second_page` is another tab of the same browser. `page.leave()` puts an empty tab in front instead, so the page isn't the one in use.
- `network` is a way to the server that a step can lose (`network.py`): open `network.url`, and nothing gets through within `with network.lost():`.

The `same controls on the web` job fails if the desktop app draws a control that the page lacks or has disabled. Both open the views in `tests/browser/views.json` on the same fake daemon (`FakeDaemon::start_with_tally`), the desktop in `ui_tests/same_controls.rs` and the page in `test_views.py`, and `compare_views.py` compares the elements by id and label. A control the page leaves out on purpose is in `LEFT_OUT` in `web_gaps.rs`, and the job also fails once the page has it. One that is there but hidden counts as drawn. A PR that adds a view, a menu or a dialog adds its line there: the view it opens from, what to click there (`open`, by id or label), what to right-click then (`menu`), and the last element to show once it has loaded (`shows`, and `within` what, if the window has another). That element has to come with the daemon's last answer, and not be in the view before. Opening a view from another, rather than from `start`, saves a page. A `window` gives a phone's size. The desktop's half runs on Linux only. After the build above, run both and compare them:

```bash
cargo test -p rho-ui same_controls
(cd tests/browser && uv run pytest test_views.py)
python3 tests/browser/compare_views.py target/views-desktop target/views-page
```

A step leaves its last screenshot, the console, and the server's and daemon's output in `target/browser-test/`, which CI uploads as `browser-test` when one fails. The page is built with CI's profile and says where its elements are (`crates/rho-ui/src/web/seen.rs`); no other build does. It draws in software, in Chromium alone, so check Safari, Firefox and a real GPU by hand, with `cargo xtask web` and `cargo run -p rho-ui -- serve`.

CI also builds `rho-ui-core` as the iOS app does, without its default features (see [Dependencies](architecture.md#dependencies)). The `rho-ui-core (bridge only)` job runs on Linux for every pull request: clippy on the library and on its tests, then its unit tests and `tests/bridge.rs`, which cover what only that build does, a bridge's token handed in with no keychain built and `ws://` without LAN trust. The tests build with `test-support`, which turns `local` back on for the fake daemon, so in that job only the library's clippy covers a build without `local`. The macOS job checks the same build for iOS (`cargo check --target aarch64-apple-ios`), where code and dependencies gated on the OS build differently; like the rest of macOS, it runs only in dispatched runs: those the `macOS batch` job starts on `main`, and those started by hand. The `rho-ui-core (bridge only)` job also checks the build for Android (`cargo check --target aarch64-linux-android`), with `test-support` and without, as the Android app's tests run the fake daemon on the phone.

Before adding or growing a test, load the `rho-ui-test-selection` skill (`.agents/skills`): every test needs a failure mode, one owner layer, and a gap.

- `rho-ui-core` has a scripted daemon for tests (`fake_daemon`, behind the `test-support` feature): `rho-protocol`'s real server side, listening where Rho's daemon would (a Unix socket, or on Windows a named pipe), with no model or network. `tests/fixtures/bash_turn.jsonl` is a recorded turn from a real daemon, and `tests/fixtures/tool_cards.jsonl` holds tool calls a Rho 3 daemon sent with their cards, streamed and finished, and `tests/fixtures/ui_surface.jsonl`, written by hand, holds `ui` calls with their surfaces as Rho's protocol sends them. The fake's prompts "ui" and "gallery" show a form and every component of the A2UI basic catalog, and "widen" changes the form (`fake_daemon/surface.rs`). The prompt "move" moves a file with `apply_patch`, reported as Rho reports a move: the source deleted, the new file, and the move. The prompt "sessions" makes a `sessions` call of each kind a lead makes, with the cards Rho draws for them (`fake_daemon/sessions.rs`); the ones that acted on a session name `WORKER`, which a test starts first with `start_session`. A cancel closes the `ls` an approval waits on as cancelled, with its status alone, as Rho does. `expire_input` lets a timed question's deadline pass, as the daemon answers it with the fallback. The prompt "questions queued" asks a timed question whose clock is queued, as behind an older request the fake doesn't show, until `start_input_clock` starts it with the whole timeout; its queued deadline is only a minute out, so a test can tell a countdown from it apart. Its commands include `/agent:worker`, which only orchestration tools list. UI tests name a surface's elements with `surface_view::element_id`, as the panel does. It also serves a session's pull requests (`fake_daemon/pull_requests.rs`): every session answers no git repository and no links until a test gives its branch a PR (`open_pull_request`) or edits its set (`edit_pull_requests`), which sends the `pull_requests` event as Rho's daemon does; `Script::pull_requests` makes it a daemon from before pull requests, which answers `MethodNotFound`. Every session reports three MCP servers (`fake_daemon/mcp.rs`): two connected and one disabled; with `Script::mcp` the first is connecting and the second has timed out until `finish_mcp_startup`. The docs server offers prompts and resources to the composer: a page it reads, one whose read fails, a template, and a prompt whose argument values it suggests. `fail_mcp_catalog` makes its listing fail, and `mcp_catalog_reads` counts the requests it answered. Session reports (`fake_daemon/reports.rs`) grow with the conversation and refuse a session nothing follows (`SessionNotLoaded`) or one in a turn (`SessionBusy`), as Rho's do. A test holds answers to control when they go out (`fake_daemon/hold.rs`): `hold(Answers::…)` makes the MCP listing (`McpCatalog`), resource reads (`McpReads`), session reports (`Reports`), session lists (`SessionLists`), attaches (`Attaches`), settings changes (`Configures`) or prompts (`Prompts`) wait until `release`, as a slow server's, a busy daemon's or a slow link's, and `waiting` counts the answers waiting, so a test can wait for a request to reach the daemon. A report or a session list is read when asked and answered on release, so it says what was so then; the MCP answers, attaches, settings changes and prompts are made on release, so an attach's replay holds what the session published while it waited. A release frees every answer waiting then, even if a hold follows at once (`crates/rho-ui-core/src/hold.rs`, which `fake_sshd`'s `hold_sessions` uses too). A restart or stop lifts every hold and ends the answers waiting with `DaemonStopping`, so their connections close as Rho's would. It also lists what its configuration sets up (`fake_daemon/configured.rs`): five MCP servers from its `config.toml` and a plugin, one disabled and one invalid, and the user's hooks file, with a project's given a workspace, trusted as the client's environment says, except `INVALID_HOOKS_WORKSPACE`, whose file doesn't parse; `configured_reads` lists the workspace each request named, and `Script::configured` makes it a daemon from before those listings. Its agents (`fake_daemon/agents.rs`) are one of each kind `/agents` shows, with a skipped file, and a project agent given a workspace, shaped as a Rho 3.15 daemon in a home of its own listed and refused them: the user's `reviewer` hides Rho's built-in one, which a delete reveals, and a file names its agent only by its file name; `Script::agents` makes it a daemon from before `rho/agents/*`. Its global instructions, prompt templates and per-model prompts (`fake_daemon/global_files.rs`) are in memory, never your `~/.rho`: a test edits them by hand (`edit_instructions_file`, `edit_prompt_file`, `edit_model_prompt_file`), has another rho hold their locks (`set_other_writer`), or starts with none or a daemon from before them, or from before per-model prompts alone (`Script::global_files`). The folders of its worktree directory (`fake_daemon/worktrees.rs`) are in memory too: a test puts each there as the list shows it (`put_worktree_folder`), puts it again to change it, and reads what each delete asked for (`worktree_deletes`); `Script::worktrees` makes it a daemon that only prunes. Its skills (`fake_daemon/skills.rs`) are in memory too, one of each kind Settings → Skills tells apart, with a project's given a workspace, and `rho/fs/read` serves their files: a test edits, links or removes the user's by hand (`edit_skill_file`, `link_skill`, `remove_skill`), has a delete stop halfway (`stop_next_skill_delete_halfway`), or starts a daemon from before them (`Script::skills`). `FakeDaemon::replaying` serves a `Recording` instead (`fake_daemon/recorded.rs`): what a real Rho daemon sent, as `Recorder` recorded it, with that daemon's version, its saved sessions, and every event of the one turn it followed, cards and diffs as they streamed.
- `rho-ui` UI tests (`crates/rho-ui/src/ui_tests.rs`) open the real app in an offscreen window, click and type through GPUI Kit's test helpers, and talk to the same fake daemon. A test reaches a remote machine through another fake daemon's socket in place of ssh, by giving `LaunchConfig::remote` its own resolver, and the harness has this machine's fake daemon name a Rho home that isn't there, or a temporary one (`FakeDaemon::set_rho_home`), so a lead never makes folders in your Rho home. The fake daemon runs a terminal's shell under a real pseudo-terminal (`portable-pty`), as Rho does, and `crates/rho-ui-core/tests/host.rs` tests `Shells::open` against it. `crates/rho-ui-core/tests/ssh.rs` runs the ssh path against `fake_sshd` (behind the same feature, with `ssh`): russh's server side on 127.0.0.1 in the test's process, with a host key and a client key of its own. It runs each command with this machine's `sh` in a temporary home that plays the remote machine, and forwards the daemon's channel to a fake daemon's socket. Its targets pick the `known_hosts` file (the server's key, none, or another key) and the key files to sign in with, and use no key agent, so the tests never touch your ssh setup. It counts the keys clients offer and the times they sign in, so a test can tell one shared connection from several. The ones that stop before running a command, at the host key or signing in, run on Windows too. A connection counts as stalled only when a test says so (`FakeSshd::stall`, `FakeBridge::stall`): its heartbeat runs on a `HeartbeatClock` that otherwise stands still, so a slow machine can't stall one. On Linux they render on Mesa lavapipe, Vulkan in software (`mesa-vulkan-drivers` on Debian and Ubuntu), whatever GPU the machine has, so screenshots match across machines; set `VK_LOADER_DRIVERS_SELECT` to pick another driver. On macOS they render on Metal, with the text system GPUI's Mac platform uses, built alone because the platform must be made on the main thread. GPUI has no offscreen renderer for Windows, so there they render with its wgpu one, on Vulkan: a Windows machine needs a Vulkan driver, and CI installs the Vulkan loader and Mesa lavapipe. Shortcuts are pressed as `secondary-…`, so they test whichever modifier the platform binds. The terminal tests run `/bin/sh` through `crates/rho-ui/tests/fixtures/sh`, which gives it dash's `$ ` prompt, the one they wait for, where it is bash, as on macOS. Set `RHO_UI_FAKE_PROMPT_DELAY_MS=300` to have the fake daemon answer each prompt that long after its turn began, as over a slow link: a test that then fails takes a turn on screen for an answered prompt. Set `RHO_UI_SHOTS=1` to save the review gallery in `target/ui-shots/`. Screenshots needed for assertions or timeout diagnostics are saved even without it.
- `rho-ui-widgets` tests each component on its own, with no app or daemon. `crates/rho-ui-widgets/tests/graph.rs` draws a fixture graph in GPUI's test window, which has no renderer but hit-tests as a real one does, and clicks, drags and presses keys on it through GPUI Kit's test helpers. It asserts what the owner was asked to select or connect, and what each item shows. The graph's layout and arrow navigation have unit tests of their own (`graph/layout.rs`, `graph/nav.rs`).
- The fake daemon also holds renames and marks (`hold(Answers::SessionChanges)`). They are saved on release, so a session list read meanwhile says what was saved before.

A change that needs a new rho-protocol needs Rho's daemon from the same branch. `cargo xtask dev` builds Rho in a rho checkout, builds Rho UI with rho-protocol from that checkout's source, and opens Rho UI on that Rho's daemon; anything after `--` goes to `rho-ui`:

```bash
cargo xtask dev --rho ../rho [-- DIR]
```

The daemon runs in a Rho home of its own, `target/dev/rho-home`, so your daemon and its sessions carry on untouched. That home starts with a copy of your Rho home's `config.toml`, which you can change there, and a link to its `credentials`. Each run stops the dev daemon an earlier run left, so Rho UI starts the one just built; it keeps running after Rho UI quits. Rho UI remembers things in `target/dev/state`, so a dev build that changes the state database's schema doesn't empty yours, except on Windows, where that database is in `%APPDATA%`. Your settings are shared. Cargo takes rho-protocol from the checkout through `--config`, which rewrites `Cargo.lock`, and the task puts `Cargo.lock` back after the build. Remote machines and `rho-ui serve` still reach the Rho installed there.

`live_daemon`, `live_background` and `live_lead` check Rho UI against a real daemon and model. They run in the Rho home `RHO_UI_LIVE_HOME` names and stop at once without it. They never fall back to `RHO_HOME` or `HOME`, because a shell Rho opens for an agent has `RHO_HOME` set to your own home. Make one for them once, with its sign-in kept in a file there and not in the OS keyring, which every home shares:

```bash
mkdir -p /path/to/home
printf '[behavior]\ncredential_store = "file"\npermission_mode = "supervised"\n' > /path/to/home/config.toml
RHO_HOME=/path/to/home /path/to/rho login PROVIDER
```

Choose a model there too, by starting `RHO_HOME=/path/to/home /path/to/rho` once. That home's daemon keeps running afterwards, and the tests use the one that runs, whatever `RHO_UI_LIVE_RHO` names. So use the same Rho throughout, and before you test another, stop it with `RHO_HOME=/path/to/home /path/to/rho daemon stop`. Rho reads your own instructions and skills from `~/.rho` and `~/.agents` in any home.

`live_daemon` starts the daemon, runs a turn through an approval, and saves screenshots. It needs `supervised`, as a new Rho home starts in `bypass`, which asks for no approvals:

```bash
RHO_UI_SHOTS=1 RHO_UI_LIVE_HOME=/path/to/home RHO_UI_LIVE_RHO=/path/to/rho cargo test -p rho-ui live_daemon -- --ignored --nocapture
```

Set `RHO_UI_LIVE_ATTACH` to the ID of a session whose turn waits on an approval, such as one you started in Rho's terminal UI with that home, and the test also opens that session, answers the approval, and steers the turn; without it, the test says it skipped that half. Give that turn a command that runs for several seconds, such as `sleep 8`, so the steer arrives while it runs.

`live_background` checks background work the same way: a turn starts two background processes and ends while they run, one is stopped from the list, and the other exits by itself. The daemon's own turn tells the model of the stop, and the test sends a message during it; after the exit, the test prints the daemon's turns and its last reply for you to check. It takes a few minutes:

```bash
RHO_UI_LIVE_HOME=/path/to/home RHO_UI_LIVE_RHO=/path/to/rho cargo test -p rho-ui live_background -- --ignored --nocapture
```

`live_lead` checks a lead the same way, with a Rho that has the `lead` agent: a lead started from the sidebar starts one worker in the git repository `RHO_UI_LIVE_REPO` names and ends its turn while the worker sleeps; the daemon's own turn then tells it the worker is done. The test prints both turns' entries and the lead's reply for you to check. The repository needs one commit and no remote. The run leaves a saved lead session, its folder under `leads/` and the worker's worktree in the Rho home. Set that home's `permission_mode` to `bypass` for it:

```bash
RHO_UI_LIVE_HOME=/path/to/home RHO_UI_LIVE_RHO=/path/to/rho RHO_UI_LIVE_REPO=/path/to/repo cargo test -p rho-ui live_lead -- --ignored --nocapture
```

`live_sessions` checks a lead's `sessions` calls without a model: Rho's fixture model (`RHO_TUI_TEST_MODE=matrix`) has a session started from the sidebar start a worker, wait on it, prompt it and wait again through Rho's real `sessions` tool. Every step must name the worker, and the prompt step's link must open it. The test gives the daemon a Rho home and a workspace of its own and stops the daemon at the end, so it needs only a debug build of Rho 3.7 or later: Rho builds its fixture model only into debug builds. Hold a build lock with `flock -o`: the daemon it starts would otherwise keep the lock after the test ends.

```bash
RHO_UI_LIVE_RHO=/path/to/rho cargo test -p rho-ui live_sessions -- --ignored --nocapture
```

`live_agents` checks a session's agents the same way, with an agent budget of one (`behavior.agent_concurrency`): one turn runs two subagents through Rho's real `agent` tool, so one waits for a slot, listed by its task in the Agents tab, and each result wakes the session in a turn of its own; a `sessions` call then starts a session that starts a subagent of its own, so the session's turn waits for the slot again before its next model request, and ends up finished; last, the first subagent is opened from the Agents tab and followed up. It needs a debug build of rho from e3b7aa32c or later, which titles a queued subagent by its task (rho #2186) and has a started session's turn take a slot before each model request (#2181), and takes about 20 seconds:

```bash
RHO_UI_LIVE_RHO=/path/to/rho cargo test -p rho-ui live_agents -- --ignored --nocapture
```

`a_live_daemon_over_ssh` reaches the daemon on an ssh host with your own ssh setup, twice, and prints how long each connect took; the second rides the first's connection. The host must have Rho installed and its key in `known_hosts`. Set `RHO_UI_LIVE_SSH_RHO` when Rho is not on the PATH of a non-interactive ssh command there. To point it at `localhost` with a `known_hosts` of its own, give it a `Host` entry in `~/.ssh/config` with `HostName localhost` and `UserKnownHostsFile`:

```bash
RHO_UI_LIVE_SSH=workstation cargo test -p rho-ui-core --test ssh -- --ignored --nocapture
```

The docs' README and Machines screenshots are of a real session: `crates/rho-ui/tests/fixtures/recorded/` holds what a Rho 3.8 daemon sent for one turn of its default model, fixing a bug in a small CLI, beside the sessions it and a second machine's daemon listed. `a_recorded_session_replays_with_its_work` replays them through the fake daemon, and lays the session's folder out with the file its turn changed, before and after, as the recorded edits' diffs have it, for the Diff panel, so the shots are the same on every run, and `uv run docs/shots.py` takes them as for any other test. After a UI change, run `RHO_UI_SHOTS=1 cargo test -p rho-ui ui_tests` before `uv run docs/shots.py` to refresh the gallery. The recording stays.

To record it again, which runs the model and changes every word, `record_the_docs_session` drives the app on a real daemon, follows the new session from a second connection while the prompt runs, and writes both files. Give it a Rho home of its own with a signed-in default model and no personal paths in its sessions: the recording keeps the workspace paths, commands and output as they were. Of the session's options it keeps only the model in use, with no auth profile, as the shots show no model picker. `RHO_UI_RECORD_WORKSTATION` names a second Rho home whose daemon runs, whose saved sessions the sidebar lists as a workstation's:

```bash
RHO_UI_RECORD_HOME=/path/to/home RHO_UI_RECORD_RHO=/path/to/rho \
RHO_UI_RECORD_WORKSPACE=/path/to/tally RHO_UI_RECORD_WORKSTATION=/path/to/other-home \
RHO_UI_RECORD_PROMPT="Words with the same count come out in a different order on every run of \`tally --top 5 notes.md\`. Make ties alphabetical and add a test." \
cargo test -p rho-ui record_the_docs_session -- --ignored --nocapture
```

The model chip shows a custom provider's model by its catalog name, such as Claude Opus 5.5, only once Rho has downloaded its models.dev catalog, which any `rho run` does: run one first, then restart the daemon.
