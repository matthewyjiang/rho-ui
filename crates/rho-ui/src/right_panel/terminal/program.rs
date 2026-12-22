//! What a terminal tells the program it runs, the user's login shell on
//! the session's machine through the machine's daemon, this machine's
//! included ([`rho_ui_core::Shells::open`] says how it runs), and how the
//! shell's ending reads. rho-ui-core's I/O runtime reads, writes and waits
//! for it; the terminal only parses what was read and queues what to write.

use gpui_kit::SharedString;
use rho_ui_core::ShellError;

/// The terminal type the shell is told. Ghostty's own, `xterm-ghostty`,
/// isn't installed on most machines, a remote one least of all.
pub(super) const TERM: &str = "xterm-256color";

/// What the terminal calls itself to the shell, with
/// [`TERM_PROGRAM_VERSION`]: otherwise it would see whatever terminal
/// started the daemon.
const TERM_PROGRAM: &str = "rho-ui";
const TERM_PROGRAM_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The terminal's answer to XTVERSION (`CSI > q`), which reaches a program
/// that reads no `TERM_PROGRAM`, as one over ssh from the shell.
pub(super) const XTVERSION: &str = concat!("rho-ui ", env!("CARGO_PKG_VERSION"));

/// The most reads of the program's output that go in one frame. The
/// screen, not this, sets the pace: in a debug build 40 MB of `yes` took
/// 9.6 s with 1, 9.3 s with 16 and 8.8 s with 64.
pub(super) const OUTPUT_QUEUE: usize = 16;

/// Whether `program`, as the machine names a process, is a shell, which at
/// its prompt loses nothing when its terminal closes. The machine doesn't
/// say which one it started, and one started in another is as idle. A
/// script it runs as `bash build.sh` bears its name too, and can't be told
/// from the prompt.
pub(super) fn is_shell(program: &str) -> bool {
    [
        "sh", "ash", "bash", "csh", "dash", "elvish", "fish", "ksh", "mksh", "nu", "pwsh", "tcsh",
        "xonsh", "zsh",
    ]
    .contains(&program)
}

/// Why the shell ended, for its pane: one that couldn't start, or stopped
/// for another reason than its own.
pub(super) fn why(error: &ShellError) -> SharedString {
    match error {
        ShellError::NotStarted(why) => format!("Couldn't start: {why}"),
        ShellError::Stopped(why) => format!("The shell stopped: {why}"),
    }
    .into()
}

/// What the shell is told besides `TERM`: that the terminal draws true
/// color, what it is, and this machine's [`locale`].
pub(super) fn variables() -> Vec<(String, String)> {
    let mut variables = vec![
        ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ("TERM_PROGRAM".to_owned(), TERM_PROGRAM.to_owned()),
        (
            "TERM_PROGRAM_VERSION".to_owned(),
            TERM_PROGRAM_VERSION.to_owned(),
        ),
    ];
    variables.extend(locale());
    variables
}

/// This machine's locale (`LANG` and `LC_*`), as OpenSSH's `SendEnv LANG
/// LC_*` in Debian's and macOS's `ssh_config` sends to a remote one.
#[cfg(not(target_family = "wasm"))]
fn locale() -> impl Iterator<Item = (String, String)> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| name == "LANG" || name.starts_with("LC_"))
}

/// A browser has no environment, and std panics when asked for it, which
/// would stop the whole page.
#[cfg(target_family = "wasm")]
fn locale() -> impl Iterator<Item = (String, String)> {
    std::iter::empty()
}
