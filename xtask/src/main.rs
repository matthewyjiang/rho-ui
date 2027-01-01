//! rho-ui's build tasks, run as `cargo xtask TASK`:
//!
//! - `web [--dev]`: the web build, in `target/web`: rho-ui built for
//!   `wasm32-unknown-unknown`, its JS glue, the page, and the fonts it
//!   loads. `rho-ui serve` built without one serves this.
//! - `web --test`: the page the browser test opens (`tests/browser`), in
//!   `target/web-test`; see [`observe_elements`].
//! - `dist`: a release `rho-ui` with the web build in it, gzipped, for
//!   `rho-ui serve` to serve from anywhere. On Windows, where there is no
//!   `rho-ui serve`, just the release `rho-ui`.
//! - `dist-web`: just the gzipped web build for the Unix releases.
//! - `clippy-web`: clippy on the code the web build compiles, as CI runs it.
//! - `check-architecture`: checks production file and view sizes.
//! - `check-buttons`: checks the size of text commands; see [`button_sizes`].
//! - `check-test-timing`: fails on test code that waits on wall-clock
//!   time; see [`test_timing`].
//! - `dev --rho CHECKOUT [-- ARGS]`: rho-ui against a rho checkout's
//!   daemon and rho-protocol, for a change that needs both; see [`dev`].
//!
//! The wasm build needs one thing stable Rust doesn't give:
//! `wasm_thread`, under GPUI's web platform, names a nightly feature even
//! when unused, so these let that one crate build on stable with
//! `RUSTC_BOOTSTRAP=wasm_thread`. proc-macro2's build script reruns when
//! `RUSTC_BOOTSTRAP` changes, which rebuilt every proc macro and all that
//! uses them on each switch between a native build and a web one, so the
//! web build has a target directory of its own ([`wasm_target_dir`]).
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a build tool says what it built, and why it failed, on the terminal"
)]

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

mod architecture;
mod button_sizes;
mod test_timing;

use anyhow::{ensure, Context as _, Result};
use sha2::{Digest as _, Sha256};

const USAGE: &str = "usage: cargo xtask TASK

  web [--dev]   build the web build into target/web (--dev: unoptimized,
                quicker to build); `cargo run -p rho-ui -- serve` serves it
  web --test    build the page the browser test opens into target/web-test
                (tests/browser)
  dist          build target/release/rho-ui with the web build in it
                (on Windows, which has no `rho-ui serve`, without)
  dist-web      build target/web-gz for embedding in a release
  clippy-web    run clippy on the web build's code, as CI does
  check-architecture [--refresh]
                check production file and view sizes; --refresh lowers ceilings
  check-buttons reject extra-small text commands in the app
  check-test-timing
                fail on test code that synchronizes on wall-clock time
  check-panels  check the types and classes of a custom panel's components
                (crates/rho-ui/panel) and that rho-ui.d.ts matches them, with
                nsh's command, which runs on x86-64 Linux
  dev --rho CHECKOUT [-- ARGS]
                run rho-ui with ARGS against the daemon and rho-protocol
                of the rho checkout CHECKOUT, in a rho home of its own";

const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// Noto Sans (notofonts v2.015) and `JetBrainsMono` Nerd Font (Nerd Fonts
/// v3.5.1, with the icons shell prompts draw), both OFL: the default UI
/// and code fonts (`settings.rs`), in the styles rho-ui draws, as the page
/// loads them (`web.rs`). A browser has no fonts GPUI can read.
const FONTS: [(&str, &str); 9] = [
    (NOTO, "f3961a9cde016d41a4879aecda1474d3a36d6bf54fa0e4643de029cc2248b0e8 NotoSans-Regular.ttf"),
    (NOTO, "87cb2d84472a7d66da659ee47b6cdb9552326e8c128245231f191b6ac72529d9 NotoSans-Bold.ttf"),
    (NOTO, "220e74546aee1b9a17cd50025dd917a064d0224e653f562287446c2328e4160b NotoSans-Medium.ttf"),
    (NOTO, "678288f868807d4d64a6f3b51466871d117d915780381ce9d0ed4b3bcbd06d37 NotoSans-Italic.ttf"),
    (NOTO, "3d367743f371f28671d2764e911a53d7c20ec9b6aa8791d059e7090389fc52a5 NotoSans-BoldItalic.ttf"),
    (MONO, "1c680e8cde9fcf8b88a5605ce8d1fb94dd3fb15841f7ca7bf4c55664855e5611 JetBrainsMonoNerdFont-Regular.ttf"),
    (MONO, "e490660ad75e0b152c93b1604c2ea1a4ea675f1b8a3fe0d005b1998568f99f1f JetBrainsMonoNerdFont-Bold.ttf"),
    (MONO, "71d5466cc3ab31bee38b4e2c5cc99c2b41a749c4973ed4579b814ec992b0738e JetBrainsMonoNerdFont-Italic.ttf"),
    (MONO, "19a2e3af8ccf99954941ea07e0a29df27574500f12016d86d6c4c059b825ffe1 JetBrainsMonoNerdFont-BoldItalic.ttf"),
];
const NOTO: &str = "https://raw.githubusercontent.com/notofonts/notofonts.github.io/28b15b4b43b7bed62b5cf6e6b0b5ff5846270535/fonts/NotoSans/unhinted/ttf";
const MONO: &str = "https://raw.githubusercontent.com/ryanoasis/nerd-fonts/v3.5.1/patched-fonts/JetBrainsMono/Ligatures";

/// nsh's player for custom panels in a page (`crates/rho-ui/web/panels.js`),
/// Apache-2.0, of the version that `crates/rho-ui/Cargo.toml` pins: the release
/// has it as part of its playground.
const NSH: &str = "https://github.com/longbridge/nsh/releases/download/v0.11.1/nsh-web-play.tar.gz";
const NSH_SHA256: &str = "2b19a16605e40e69bbb4eefca49cfc5c994b964d06cdf77a8281fb9268d187dd";
/// What of it the page loads. `browser/LICENSES.txt` has the notices of what
/// that has of others.
const NSH_FILES: [&str; 3] = ["./nsh.js", "./nsh.wasm", "./browser"];

/// nsh's command, of the same version.
const NSH_CLI: &str =
    "https://github.com/longbridge/nsh/releases/download/v0.11.1/nsh-linux-x86_64.tar.gz";
const NSH_CLI_SHA256: &str = "2458511b198e31e2c561a5ca4ac34bc84d0f4bcf3359eff6980d3c23385087b5";

/// How the wasm is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Profile {
    Release,
    Dev,
    /// For the browser test: CI's profile, and a page that says where its
    /// elements are.
    Test,
}

fn main() -> ExitCode {
    if std::env::var_os(OBSERVE).is_some() {
        return observe_elements();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ran = match args.as_slice() {
        ["web"] => web(Profile::Release),
        ["web", "--dev"] => web(Profile::Dev),
        ["web", "--test"] => web(Profile::Test),
        ["dist"] => dist(),
        ["dist-web"] => dist_web(),
        ["clippy-web"] => clippy_web(),
        ["check-architecture"] => architecture::check(&root(), architecture::Mode::Check),
        ["check-architecture", "--refresh"] => {
            architecture::check(&root(), architecture::Mode::Refresh)
        }
        ["check-buttons"] => button_sizes::check(&root()),
        ["check-test-timing"] => test_timing::check(&root()),
        ["check-panels"] => check_panels(),
        ["dev", "--rho", checkout] => dev(Path::new(checkout), &[]),
        ["dev", "--rho", checkout, "--", args @ ..] => dev(Path::new(checkout), args),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// The workspace's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits in the workspace")
        .to_owned()
}

/// Whether all of `file` (a `/`-separated path) is test code by its name.
fn is_test_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or_default();
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.starts_with("test_support")
        || file
            .split('/')
            .any(|dir| dir == "tests" || dir == "ui_tests")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            rust_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Where cargo builds: `CARGO_TARGET_DIR`, else the workspace's `target`.
fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root().join("target"), PathBuf::from)
}

/// Where the web build builds: a target directory of its own, inside
/// [`target_dir`], so it never rebuilds the native build's dependencies
/// (see the module docs). Also its build directory, where Cargo keeps what
/// decides a rebuild, in case a configured one is shared.
fn wasm_target_dir() -> PathBuf {
    target_dir().join("wasm")
}

/// `cargo` with `args`, from the workspace's root.
fn cargo(args: &[&str]) -> Command {
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.args(args).current_dir(root());
    command
}

/// `cargo SUBCOMMAND` for the web build's target, with what that needs to
/// build on stable (see the module docs) and a C compiler for it, then
/// `args`.
fn wasm_cargo(subcommand: &str, args: &[&str]) -> Result<Command> {
    let mut command = cargo(&[subcommand, "--target", WASM_TARGET]);
    let dir = wasm_target_dir();
    command
        .args(args)
        .env("RUSTC_BOOTSTRAP", "wasm_thread")
        .env("CARGO_TARGET_DIR", &dir)
        .env("CARGO_BUILD_BUILD_DIR", &dir);
    let unset: Vec<_> = [(WASM_CC, "clang"), (WASM_AR, "llvm-ar")]
        .into_iter()
        .filter(|(variable, _)| std::env::var_os(variable).is_none())
        .collect();
    if cfg!(target_os = "macos") && !unset.is_empty() {
        let llvm = homebrew_llvm()?;
        for (variable, tool) in unset {
            command.env(variable, llvm.join("bin").join(tool));
        }
    }
    Ok(command)
}

/// The variables the `cc` crate reads for the web build's C: its SQLite
/// (`sqlite-wasm-rs`).
const WASM_CC: &str = "CC_wasm32_unknown_unknown";
const WASM_AR: &str = "AR_wasm32_unknown_unknown";

/// Homebrew's LLVM, whose clang builds for wasm32, as Apple's can't.
fn homebrew_llvm() -> Result<PathBuf> {
    let missing = || {
        format!(
            "the web build's C needs a clang that builds for wasm32, which Apple's doesn't: \
             `brew install llvm`, or set {WASM_CC} and {WASM_AR} to another LLVM's \
             clang and llvm-ar"
        )
    };
    let prefix = Command::new("brew")
        .args(["--prefix", "llvm"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .with_context(missing)?;
    let llvm = PathBuf::from(String::from_utf8_lossy(&prefix.stdout).trim());
    ensure!(llvm.join("bin/clang").is_file(), "{}", missing());
    Ok(llvm)
}

fn run(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("couldn't run {command:?}"))?;
    ensure!(status.success(), "{command:?} failed: {status}");
    Ok(())
}

/// Runs `command`, a `cargo build` of one program, and returns where cargo
/// put the program. Only cargo knows: its configuration can move the target
/// directory, and some builds of it ignore `CARGO_TARGET_DIR`.
fn build_program(command: &mut Command) -> Result<PathBuf> {
    // Errors and warnings still go to the terminal, as cargo draws them.
    let output = command
        .arg("--message-format=json-render-diagnostics")
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("couldn't run {command:?}"))?;
    ensure!(
        output.status.success(),
        "{command:?} failed: {}",
        output.status
    );
    built_program(&output.stdout).with_context(|| format!("{command:?} named no program it built"))
}

/// The program among `messages`, cargo's JSON messages, one a line.
fn built_program(messages: &[u8]) -> Option<PathBuf> {
    messages
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok())
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
}

/// Set for the `rustc` calls of `web --test`, which run through this
/// program ([`observe_elements`]).
const OBSERVE: &str = "RHO_UI_XTASK_OBSERVE";

/// Runs `rustc` as cargo's `RUSTC_WRAPPER`, turning on `test-support` in
/// Kit's own crates alone. With it, Kit's controls and every
/// `.test_support()` element record where they are drawn, as the headless
/// UI tests read them, and the page tells the browser test
/// (`crates/rho-ui/src/web/seen.rs`).
///
/// Asking cargo for the feature would turn it on in GPUI too, whose
/// `proptest` doesn't build for a browser, and the page would run on
/// another GPUI than the one that ships. Of what the feature brings, Kit's
/// crates need only `image`, which GPUI has built by then.
fn observe_elements() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let rustc = args.next().expect("cargo names rustc first");
    let args: Vec<_> = args.collect();
    let mut command = Command::new(rustc);
    command.args(&args);
    let builds = |name| args.windows(2).any(|pair| pair == ["--crate-name", name]);
    if builds("gpui_base") || builds("gpui_component") {
        command.args(["--cfg", "feature=\"test-support\""]);
    }
    if builds("gpui_base") {
        match built_image(&args) {
            Ok(image) => {
                command.arg("--extern");
                command.arg(format!("image={}", image.display()));
            }
            Err(error) => {
                eprintln!("xtask: {error:#}");
                return ExitCode::FAILURE;
            }
        }
    }
    match command.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("xtask: couldn't run {command:?}: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The `image` crate among the dependencies that the rustc call `args`
/// searches: the newest, as an older build's may lie beside it.
fn built_image(args: &[std::ffi::OsString]) -> Result<PathBuf> {
    let dirs = args
        .iter()
        .filter_map(|arg| arg.to_str()?.strip_prefix("dependency="));
    let mut newest = None;
    for dir in dirs {
        // Cargo also names folders it made nothing in.
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("libimage-") && name.ends_with(".rmeta") {
                newest = newest.max(Some((entry.metadata()?.modified()?, entry.path())));
            }
        }
    }
    let (_, path) = newest
        .context("gpui-base's `test-support` needs the `image` crate, which GPUI hadn't built")?;
    Ok(path)
}

/// Builds the web build into `target/web`, or `target/web-test` for the
/// browser test.
fn web(profile: Profile) -> Result<()> {
    let mut build = wasm_cargo("build", &["-p", "rho-ui"])?;
    // Ghostty's Zig, built for Debug, logs through a JS import the page
    // doesn't have; its other modes log nothing. ReleaseSafe keeps its
    // checks.
    let checked = |build: &mut Command| {
        build.env("LIBGHOSTTY_VT_SYS_OPTIMIZE", "ReleaseSafe");
    };
    let out = match profile {
        Profile::Release => {
            // wasm-bindgen reads the features the wasm uses from a section
            // that the profile's `strip` would drop too, and removes the
            // function names itself (below).
            build
                .arg("--release")
                .env("CARGO_PROFILE_RELEASE_STRIP", "debuginfo");
            "target/web"
        }
        Profile::Dev => {
            checked(&mut build);
            "target/web"
        }
        Profile::Test => {
            checked(&mut build);
            // Apart from the other web builds: cargo doesn't know that
            // this one's Kit differs.
            let target = target_dir().join("wasm-test");
            build
                .args(["--profile", "ci", "--features", "browser-test"])
                .env("CARGO_TARGET_DIR", &target)
                .env("CARGO_BUILD_BUILD_DIR", &target)
                .env("RUSTC_WRAPPER", std::env::current_exe()?)
                .env(OBSERVE, "1");
            "target/web-test"
        }
    };
    let wasm = build_program(&mut build)?;

    let out = root().join(out);
    if out.exists() {
        fs::remove_dir_all(&out).with_context(|| format!("couldn't clear {}", out.display()))?;
    }
    wasm_bindgen_cli_support::Bindgen::new()
        .input_path(&wasm)
        .out_name("rho-ui")
        .web(true)?
        .typescript(false)
        // `init()` with no argument fetches `rho-ui_bg.wasm` beside the JS,
        // as the CLI's glue does; the library leaves that out unless told.
        .omit_default_module_path(false)
        // Function names, a quarter of a release's wasm, only name a stack
        // trace's frames.
        .remove_name_section(profile == Profile::Release)
        .generate(&out)
        .with_context(|| format!("wasm-bindgen couldn't make glue for {}", wasm.display()))?;
    fs::write(out.join("index.html"), page(&[])?).context("couldn't write the page")?;
    fonts(&out.join("fonts"))?;
    nsh(&out.join("nsh"))?;
    let web = match profile {
        Profile::Release | Profile::Dev => "",
        Profile::Test => " --web target/web-test",
    };
    println!(
        "built {}; serve it with `cargo run -p rho-ui -- serve{web}`",
        out.display()
    );
    Ok(())
}

/// The page, with the icon it links to inside it, and the names of the packed
/// wasm's `pieces`.
fn page(pieces: &[String]) -> Result<String> {
    const ICON: &str = "assets/icon-small.svg";
    const PIECES: &str = "const pieces = [];";
    let page = fs::read_to_string(root().join("crates/rho-ui/web/index.html"))
        .context("couldn't read the page")?;
    let icon =
        fs::read_to_string(root().join(ICON)).with_context(|| format!("couldn't read {ICON}"))?;
    let link = format!("../../../{ICON}");
    ensure!(page.contains(&link), "the page doesn't link to {link}");
    ensure!(page.contains(PIECES), "the page has no `{PIECES}`");
    Ok(page
        .replace(&link, &svg_url(&icon))
        .replace(PIECES, &format!("const pieces = {pieces:?};")))
}

/// `svg` as a `data:` URL that fits in a double-quoted attribute.
fn svg_url(svg: &str) -> String {
    let words: Vec<&str> = svg.split_whitespace().collect();
    let escaped = words
        .join(" ")
        .replace('%', "%25")
        .replace('#', "%23")
        .replace('"', "'");
    format!("data:image/svg+xml,{escaped}")
}

/// Puts [`FONTS`] in `dir`, each downloaded once into `target/web-fonts`
/// and checked against its hash.
fn fonts(dir: &Path) -> Result<()> {
    let cache = root().join("target/web-fonts");
    fs::create_dir_all(&cache)?;
    fs::create_dir_all(dir)?;
    for (base, pinned) in FONTS {
        let (sum, name) = pinned.split_once(' ').expect("each font is `HASH NAME`");
        let bytes = pinned_file(&cache.join(name), &format!("{base}/{name}"), sum)?;
        fs::write(dir.join(name), bytes)?;
    }
    Ok(())
}

/// The bytes at `url`, whose hash must be `sum`, downloaded once to `file`.
fn pinned_file(file: &Path, url: &str, sum: &str) -> Result<Vec<u8>> {
    // A pin may have changed since the file was kept.
    if !fs::read(file).is_ok_and(|kept| sha256(&kept) == sum) {
        run(Command::new("curl")
            .args(["-sSLf", "--retry", "5", "--retry-all-errors", "-o"])
            .arg(file)
            .arg(url))?;
    }
    let bytes = fs::read(file)?;
    let got = sha256(&bytes);
    ensure!(got == sum, "{url} has SHA-256 {got}, not the pinned {sum}");
    Ok(bytes)
}

/// Puts [`NSH_FILES`] in `dir`.
fn nsh(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    let packed = root().join("target/nsh-web.tar.gz");
    pinned_file(&packed, NSH, NSH_SHA256)?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(&packed)
        .arg("-C")
        .arg(dir)
        .args(NSH_FILES))?;
    fs::copy(
        root().join("crates/rho-ui/themes/gpui-kit/LICENSE-APACHE"),
        dir.join("LICENSE"),
    )?;
    Ok(())
}

/// Has nsh check `crates/rho-ui/panel`, whose `check.ts` compares the source
/// with `rho-ui.d.ts`. nsh only warns of a class it doesn't know, which draws
/// nothing.
fn check_panels() -> Result<()> {
    let packed = root().join("target/nsh-cli.tar.gz");
    fs::create_dir_all(root().join("target"))?;
    pinned_file(&packed, NSH_CLI, NSH_CLI_SHA256)?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(&packed)
        .arg("-C")
        .arg(root().join("target")))?;
    let checked = Command::new(root().join("target/nsh/bin/nsh"))
        .args(["check", "rho-ui.tsx"])
        .current_dir(root().join("crates/rho-ui/panel"))
        .output()
        .context("couldn't run nsh")?;
    let said = [checked.stdout, checked.stderr].concat();
    let said = String::from_utf8_lossy(&said);
    eprint!("{said}");
    ensure!(checked.status.success(), "nsh check: {}", checked.status);
    ensure!(!said.contains("unknown class"), "a class above is unknown");
    Ok(())
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Release builds on Linux and macOS embed the same files.
fn dist_web() -> Result<()> {
    web(Profile::Release)?;
    let gz = root().join("target/web-gz");
    if gz.exists() {
        fs::remove_dir_all(&gz)?;
    }
    gzip_tree(&root().join("target/web"), &gz)?;
    let packed = usize::try_from(fs::metadata(gz.join("rho-ui_bg.wasm"))?.len())?;
    let pieces: Vec<_> = (0..packed)
        .step_by(PIECE)
        .map(|from| format!("{from}-{}", from + PIECE))
        .collect();
    gzip(page(&pieces)?.as_bytes(), &gz.join("index.html"))
}

/// `WebKit`'s cache takes no file over an eighth of its capacity
/// (`NetworkResourceLoader.cpp`), which in an app that embeds `WebKit` is
/// 75 MiB at most (`CacheModel.cpp`), so 9.4 MiB with its headers.
const PIECE: usize = 8 << 20;

/// Builds a release `rho-ui` with the web build in it, gzipped into
/// `target/web-gz`, which its `web` feature builds in. Without `rho-ui
/// serve`, on Windows, the release alone.
fn dist() -> Result<()> {
    // As `mod serve` in crates/rho-ui/src/main.rs.
    let serves = cfg!(unix);
    let mut build = cargo(&["build", "--release", "-p", "rho-ui"]);
    if serves {
        dist_web()?;
        build.args(["--features", "web"]);
    }
    let binary = build_program(&mut build)?;
    let serve = if serves {
        "; run `rho-ui serve` for the browser"
    } else {
        ""
    };
    println!("built {}{serve}", binary.display());
    Ok(())
}

/// Copies every file under `from` to the same place under `to`, gzipped.
fn gzip_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            gzip_tree(&source, &target)?;
        } else {
            gzip(&fs::read(&source)?, &target)?;
        }
    }
    Ok(())
}

fn gzip(bytes: &[u8], target: &Path) -> Result<()> {
    let mut gz =
        flate2::write::GzEncoder::new(fs::File::create(target)?, flate2::Compression::best());
    gz.write_all(bytes)?;
    gz.finish()?;
    Ok(())
}

/// Clippy on what the web build compiles, warnings as errors.
fn clippy_web() -> Result<()> {
    let config = clippy_web_config()?;
    run(wasm_cargo(
        "clippy",
        &[
            "--locked",
            "-p",
            "rho-ui-core",
            "-p",
            "rho-ui-mascot",
            "-p",
            "rho-ui",
            "--",
            "-D",
            "warnings",
        ],
    )?
    .env("CLIPPY_CONF_DIR", config))
}

/// The std calls rho-ui might make that compile for a browser but panic
/// there, which freezes the page; ones that only return an error are left
/// out. They are only banned for the web build: elsewhere they work, and
/// `web_time`, which has the clocks that don't panic, is std's own.
const BROWSER_PANICS: &str = r#"
    { path = "std::time::Instant::now", reason = "panics in a browser: use web_time::Instant" },
    { path = "std::time::SystemTime::now", reason = "panics in a browser: use web_time::SystemTime" },
    { path = "std::env::vars", reason = "panics in a browser, which has no environment" },
    { path = "std::env::vars_os", reason = "panics in a browser, which has no environment" },
    { path = "std::env::split_paths", reason = "panics in a browser, which has no PATH" },
    { path = "std::env::temp_dir", reason = "panics in a browser, which has no filesystem" },
    { path = "std::process::id", reason = "panics in a browser, which has no processes" },
    { path = "std::thread::sleep", reason = "panics in a browser: await a timer" },
    { path = "std::thread::spawn", reason = "panics in a browser: use GPUI's executors" },"#;

/// A folder holding the workspace's `clippy.toml` with [`BROWSER_PANICS`]
/// added to its `disallowed-methods`, for clippy on the web build.
fn clippy_web_config() -> Result<PathBuf> {
    let base =
        fs::read_to_string(root().join("clippy.toml")).context("couldn't read clippy.toml")?;
    let list = "disallowed-methods = [";
    ensure!(
        base.contains(list),
        "clippy.toml has no `{list}` for xtask to add the browser's bans to"
    );
    let dir = target_dir().join("clippy-web");
    fs::create_dir_all(&dir).with_context(|| format!("couldn't make {}", dir.display()))?;
    fs::write(
        dir.join("clippy.toml"),
        base.replacen(list, &format!("{list}{BROWSER_PANICS}"), 1),
    )
    .context("couldn't write the web build's clippy.toml")?;
    Ok(dir)
}

/// Runs rho-ui against an unreleased rho: the daemon built from the rho
/// checkout `checkout`, and rho-protocol from its source, so a change that
/// spans both can be tried before rho releases it. `args` go to rho-ui.
///
/// Everything stays apart from your own rho and rho-ui:
///
/// - The daemon runs in the rho home `target/dev/rho-home`, which gets a
///   daemon of its own, as each rho home does, so yours and its sessions
///   carry on untouched. A dev daemon from an earlier run is stopped
///   first, so rho-ui starts the one just built. It keeps running after
///   rho-ui quits, until the next run.
/// - rho-ui remembers things in `target/dev/state`, so a dev build that
///   bumps the state database's schema doesn't empty yours (not on
///   Windows, where that folder follows `%APPDATA%`). Its settings are
///   yours.
/// - Cargo takes rho-protocol from the checkout through `--config`, and
///   `Cargo.lock`, which that rewrites, is put back after the build.
fn dev(checkout: &Path, args: &[&str]) -> Result<()> {
    let checkout = std::path::absolute(checkout)
        .with_context(|| format!("couldn't find the rho checkout {}", checkout.display()))?;
    let protocol = checkout.join("crates/rho-protocol");
    ensure!(
        protocol.join("Cargo.toml").is_file(),
        "{} isn't a rho checkout: it has no crates/rho-protocol",
        checkout.display()
    );

    let rho = build_program(cargo(&["build", "--bin", "rho"]).current_dir(&checkout))?;

    let dev = root().join("target/dev");
    let home = dev.join("rho-home");
    seed(&home)?;
    let daemon = |verb: &str| {
        let mut command = Command::new(&rho);
        command.args(["daemon", verb]).env("RHO_HOME", &home);
        command
    };
    let running = daemon("status")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if running {
        run(&mut daemon("stop"))?;
    }

    let lock_file = root().join("Cargo.lock");
    let lock = fs::read(&lock_file).context("couldn't read Cargo.lock")?;
    // Patch the source the workspace takes rho-protocol from: the git
    // repository its line in Cargo.toml names, before a release has the
    // commit it needs, else crates.io.
    let manifest =
        fs::read_to_string(root().join("Cargo.toml")).context("couldn't read Cargo.toml")?;
    let source = manifest
        .lines()
        .find(|line| line.starts_with("rho-protocol"))
        .and_then(|line| line.split("git = \"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .map_or_else(|| "crates-io".to_owned(), |url| format!("'{url}'"));
    let built = build_program(cargo(&["build", "-p", "rho-ui", "--config"]).arg(format!(
        "patch.{source}.rho-protocol.path='{}'",
        protocol.display()
    )));
    if fs::read(&lock_file).ok().as_ref() != Some(&lock) {
        fs::write(&lock_file, &lock).context("couldn't put Cargo.lock back")?;
    }
    let rho_ui = built?;

    if cfg!(windows) {
        eprintln!("xtask: rho-ui's state in %APPDATA% is your installed rho-ui's too");
    }
    run(Command::new(rho_ui)
        .arg("--rho")
        .arg(&rho)
        .args(args)
        .env("RHO_HOME", &home)
        .env("XDG_STATE_HOME", dev.join("state")))
}

/// Gives the dev rho home `home` what it lacks of your rho home: a copy of
/// its settings, to change freely there, and a link to its credentials,
/// so a provider token that one daemon refreshes stays good for the other.
fn seed(home: &Path) -> Result<()> {
    let yours = your_rho_home()
        .context("couldn't find your rho home to seed the dev one: set RHO_HOME or HOME")?;
    fs::create_dir_all(home).with_context(|| format!("couldn't make {}", home.display()))?;
    let config = home.join("config.toml");
    if !config.exists() && yours.join("config.toml").is_file() {
        fs::copy(yours.join("config.toml"), &config).context("couldn't copy your rho settings")?;
    }
    let credentials = home.join("credentials");
    if credentials.symlink_metadata().is_err() && yours.join("credentials").is_dir() {
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(yours.join("credentials"), &credentials);
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(yours.join("credentials"), &credentials);
        linked.context("couldn't link your rho credentials")?;
    }
    Ok(())
}

/// The rho home `rho` uses: `$RHO_HOME`, else `.rho` in `$HOME` (on
/// Windows, else in `%USERPROFILE%`).
fn your_rho_home() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(home) = set("RHO_HOME") {
        return Some(PathBuf::from(home));
    }
    let home = set("HOME").or_else(|| set("USERPROFILE").filter(|_| cfg!(windows)))?;
    Some(PathBuf::from(home).join(".rho"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cargo names libraries and build scripts as it names the program,
    /// and only its `executable` tells them apart.
    #[test]
    fn the_program_is_found_among_what_cargo_built() {
        let messages = br#"{"reason":"compiler-artifact","target":{"kind":["custom-build"],"name":"build-script-build"},"filenames":["/t/debug/build/rho-ui-1/build-script-build"],"executable":null,"fresh":true}
{"reason":"build-script-executed","out_dir":"/t/debug/build/rho-ui-2/out"}
{"reason":"compiler-artifact","target":{"kind":["lib"],"name":"rho_ui_core"},"filenames":["/t/debug/librho_ui_core.rlib"],"executable":null,"fresh":false}
{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"rho-ui"},"filenames":["/t/wasm32-unknown-unknown/ci/rho-ui.wasm"],"executable":"/t/wasm32-unknown-unknown/ci/rho-ui.wasm","fresh":true}
{"reason":"build-finished","success":true}
"#;
        assert_eq!(
            built_program(messages),
            Some(PathBuf::from("/t/wasm32-unknown-unknown/ci/rho-ui.wasm"))
        );
    }
}
