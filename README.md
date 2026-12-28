<img src="assets/icon.svg" width="64" height="64" alt="">

# Rho UI

The desktop app for [Rho](https://github.com/matthewyjiang/rho). Run Rho's coding-agent sessions in a window, on this machine and on any machine you reach over ssh. Sessions live in the Rho daemon, so they keep running after you close the window, and sessions started in Rho's terminal UI show up here too.

![A session in Rho UI fixing a bug: the turn's tool calls and reply, beside its change in the Changes panel](docs/public/shots/work-steps.webp)

## Install

On Linux (x86_64) or macOS (Apple silicon):

```bash
curl -fsSL https://matthewyjiang.github.io/rho-ui/install.sh | sh
```

On Windows (x86_64), in PowerShell:

```powershell
irm https://matthewyjiang.github.io/rho-ui/install.ps1 | iex
```

The script installs the [latest release](https://github.com/matthewyjiang/rho-ui/releases/latest) after checking its checksum. Then open **Rho** from your app menu, or run `rho-ui`.

- **Rho:** Rho UI needs [Rho](https://github.com/matthewyjiang/rho) 3 or later to run your sessions, and offers to install it on a machine without it. A remote machine, reached over ssh, needs Rho 3.1 or later: see [Remote machines](https://matthewyjiang.github.io/rho-ui/guide/machines).
- **Linux:** glibc 2.28 or later. The desktop window also needs Wayland or X11 and a recent enough graphics driver; Ubuntu 20.04's own software driver is too old. [Requirements](https://matthewyjiang.github.io/rho-ui/guide/requirements) lists the systems tried.
- **Updating:** Rho UI offers **Update** when a release is out. Running the script again updates it too.

[Install](https://matthewyjiang.github.io/rho-ui/guide/install) has where each OS's install goes and what to do on other platforms, and [Install by hand](https://matthewyjiang.github.io/rho-ui/guide/install-by-hand) how to install a release yourself (none of the builds is signed yet).

## Docs

The [user guide](https://matthewyjiang.github.io/rho-ui/) has [Getting started](https://matthewyjiang.github.io/rho-ui/guide/getting-started), and covers [sessions](https://matthewyjiang.github.io/rho-ui/guide/sessions), [guest links](https://matthewyjiang.github.io/rho-ui/guide/guest-links), [remote machines](https://matthewyjiang.github.io/rho-ui/guide/machines), [running it in a browser](https://matthewyjiang.github.io/rho-ui/guide/browser) and the [keyboard shortcuts](https://matthewyjiang.github.io/rho-ui/guide/keys).

For [guest links](https://matthewyjiang.github.io/rho-ui/guide/guest-links), run the HTTPS proxy on the machine running the session, not the viewing desktop. Quitting Rho UI doesn’t revoke a link.

## Development

Build and run it from a checkout with Rust and Zig at the versions `mise.toml` pins (`mise install`), and the build tools and system packages for your OS in GPUI Kit's [installation guide](https://gpui-kit.com/docs/installation/). On Linux and Windows it also needs libclang (`libclang-dev` on Ubuntu and Debian, LLVM on Windows):

```bash
cargo run -p rho-ui -- [DIR] [--rho PROGRAM]
cargo xtask web && cargo run -p rho-ui -- serve   # the browser build
cargo xtask dist                                  # a release build, web build inside
```

[docs/architecture.md](docs/architecture.md) explains the crate layout and how Rho UI talks to the daemon, and [docs/testing.md](docs/testing.md) the tests. Contributions are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md) for the guidelines, and [AGENTS.md](AGENTS.md) for the full rules for changes. The docs site's source is [docs/](docs/) (`npm run docs:dev` to preview).
