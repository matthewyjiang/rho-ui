//! What differs between the operating systems rho-ui runs on, in one
//! place: where the user's home, rho-ui's own folders and rho's install
//! folder are, how a setting's `~` reads, how
//! to run a program in the background, how `.` and `..` read in a path,
//! how a path becomes the bytes a
//! database row or a remote shell takes, and how to reach a daemon's local
//! endpoint.
//!
//! The rest of rho-ui, this crate and the app, asks here instead of
//! reading variables or naming an OS itself. Each function says what it
//! does on Unix and on Windows; Unix covers Linux, macOS and the BSDs.

#[cfg(any(local, ssh))]
use std::process::{Command, Stdio};
use std::{
    ffi::{OsStr, OsString},
    fmt,
    io::{self, Write as _},
    path::{Component, Path, PathBuf},
};

/// Writes `line` to stderr, where a launch from a terminal shows it: neither
/// the desktop app nor `rho-ui serve` has a log. Unlike `eprintln!`, it goes
/// on if nobody reads that any more, as once the terminal closed.
pub fn say(line: impl fmt::Display) {
    let _ = writeln!(io::stderr(), "{line}");
}

/// The user's home directory: `$HOME`, else on Windows `%USERPROFILE%`,
/// then `%HOMEDRIVE%%HOMEPATH%`, as rho finds it. An empty variable counts
/// as unset.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    home_dir_from(|name| std::env::var_os(name))
}

fn home_dir_from(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name| var(name).filter(|value| !value.is_empty());
    if let Some(home) = set("HOME") {
        return Some(PathBuf::from(home));
    }
    if cfg!(windows) {
        if let Some(profile) = set("USERPROFILE") {
            return Some(PathBuf::from(profile));
        }
        if let (Some(drive), Some(path)) = (set("HOMEDRIVE"), set("HOMEPATH")) {
            return Some(PathBuf::from(drive).join(path));
        }
    }
    None
}

/// The rho home as `rho` finds it: `$RHO_HOME`, else `.rho` in
/// [`home_dir`]. rho-protocol doesn't export this rule, so it follows
/// rho's `paths::rho_dir`.
#[must_use]
pub fn rho_home() -> Option<PathBuf> {
    rho_home_from(|name| std::env::var_os(name))
}

fn rho_home_from(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    var("RHO_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_dir_from(var).map(|home| home.join(".rho")))
}

/// `path`, a setting, with a leading `~` as `home`, as `sh` reads one: `~`
/// alone is `home`, and `~/x` is `x` in it, as is `~\x` on Windows, where
/// `\` divides a path too. Anything else, `~user` among it, is kept as it
/// is.
#[must_use]
pub fn expand_tilde(path: &Path, home: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) if rest.as_os_str().is_empty() => home.to_path_buf(),
        Ok(rest) => home.join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// Which of rho-ui's own folders [`app_dir`] names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppDir {
    /// The settings the user chooses.
    Config,
    /// What rho-ui remembers between runs.
    State,
    /// What rho-ui can make again, and the system may clear: copies of a
    /// remote machine's files, opened in this machine's apps.
    Cache,
}

/// rho-ui's folder for `which`. On Unix, `rho-ui` in the XDG base
/// directory: `$XDG_CONFIG_HOME` (else `~/.config`), `$XDG_STATE_HOME`
/// (else `~/.local/state`) or `$XDG_CACHE_HOME` (else `~/.cache`), where a
/// relative variable counts as unset, as the spec says. macOS follows XDG
/// too, as rho and most command-line tools there do, so the files are where
/// a Linux user looks. On Windows, `rho-ui\config` or `rho-ui\state` in
/// `%APPDATA%`, the roaming profile, and `rho-ui\cache` in
/// `%LOCALAPPDATA%`, which doesn't roam. `None` when the variables that
/// place it are all unset.
#[must_use]
pub fn app_dir(which: AppDir) -> Option<PathBuf> {
    app_dir_from(which, |name| std::env::var_os(name))
}

fn app_dir_from(which: AppDir, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if cfg!(windows) {
        let (base, leaf) = match which {
            AppDir::Config => ("APPDATA", "config"),
            AppDir::State => ("APPDATA", "state"),
            AppDir::Cache => ("LOCALAPPDATA", "cache"),
        };
        let app_data = var(base)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())?;
        return Some(app_data.join("rho-ui").join(leaf));
    }
    let (variable, fallback) = match which {
        AppDir::Config => ("XDG_CONFIG_HOME", ".config"),
        AppDir::State => ("XDG_STATE_HOME", ".local/state"),
        AppDir::Cache => ("XDG_CACHE_HOME", ".cache"),
    };
    let base = var(variable)
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| home_dir_from(&var).map(|home| home.join(fallback)))?;
    Some(base.join("rho-ui"))
}

/// The `file://` URI of `path`, an absolute path on this machine:
/// `file:///home/me/a.md` on Unix, and on Windows `file:///C:/Users/me/a.md`,
/// with `/` for `\\`, as a URI names a Windows path. Its name is what follows
/// the last `/`.
#[must_use]
pub fn file_uri(path: &Path) -> String {
    if cfg!(windows) {
        format!("file:///{}", path.display().to_string().replace('\\', "/"))
    } else {
        format!("file://{}", path.display())
    }
}

/// The path of a `file://` URI that [`file_uri`] made, or `None` if `uri`
/// isn't one. On Windows, with `\\` again for `/`.
#[must_use]
pub fn file_uri_path(uri: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        let path = uri.strip_prefix("file:///")?;
        Some(PathBuf::from(path.replace('/', "\\")))
    } else {
        uri.strip_prefix("file://").map(PathBuf::from)
    }
}

/// The folder rho's installer puts `rho` in when not told where. On Unix,
/// `~/.local/bin`, as its `install.sh` does. On Windows,
/// `%LOCALAPPDATA%\Programs\rho\bin`, as its `install.ps1` does; that adds
/// the folder to the user's `PATH`, but not to that of programs already
/// running. `None` when the variable that places it is unset.
#[must_use]
pub fn rho_install_dir() -> Option<PathBuf> {
    rho_install_dir_from(|name| std::env::var_os(name))
}

fn rho_install_dir_from(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if cfg!(windows) {
        let local = var("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())?;
        return Some(local.join("Programs").join("rho").join("bin"));
    }
    home_dir_from(var).map(|home| home.join(".local").join("bin"))
}

/// A command for `program` that runs in the background of the app, as
/// `rho` and `curl` do for it: its stdin is empty, and on Windows it opens no
/// console window, which would otherwise flash up for each one a GUI app
/// starts. Only with the `local` or `ssh` feature: nothing else runs a
/// program.
#[cfg(any(local, ssh))]
#[must_use]
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The process creation flag that starts a console program without a
/// console window (`CREATE_NO_WINDOW` in the Win32 API).
#[cfg(all(any(local, ssh), windows))]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `path` resolved, as [`std::fs::canonicalize`] does. On Windows, without
/// the `\\?\` prefix that gives it, where the path reads the same without:
/// git, the shells and the user all take `C:\code`, and few take
/// `\\?\C:\code`. A rho home is the exception: rho names its daemon after
/// the home's path as [`std::fs::canonicalize`] gives it. `clippy.toml`
/// disallows std's, so each call to it says why.
///
/// # Errors
///
/// As [`std::fs::canonicalize`]: if `path` isn't there, or can't be read.
pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// `path` with `.` and `..` taken by name, not through symlinks, as a file
/// chooser's path bar takes them: `..` drops the name before it and stops
/// at the root. By this machine's path rules.
#[must_use]
pub fn lexical_path(path: &Path) -> PathBuf {
    let mut tidy = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                tidy.pop();
            }
            Component::CurDir => {}
            part => tidy.push(part),
        }
    }
    tidy
}

/// `path` as bytes, for a database row or a remote shell. On Unix, the
/// path's own bytes, which needn't be UTF-8. On Windows, its UTF-8, with
/// U+FFFD for an unpaired surrogate, which no file Explorer makes has; in
/// a browser, its UTF-8 too, as the paths there come from the daemon's
/// JSON, which is UTF-8 already.
/// [`path_from_bytes`] reads it back.
#[must_use]
pub fn path_to_bytes(path: &OsStr) -> Vec<u8> {
    imp::path_to_bytes(path)
}

/// The path [`path_to_bytes`] gave `bytes`, or one a remote shell
/// printed. On Windows, bytes that aren't UTF-8 read as U+FFFD.
#[must_use]
pub fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    imp::path_from_bytes(bytes)
}

#[cfg(unix)]
mod imp {
    use std::{
        ffi::{OsStr, OsString},
        os::unix::ffi::{OsStrExt as _, OsStringExt as _},
        path::PathBuf,
    };

    pub(super) fn path_to_bytes(path: &OsStr) -> Vec<u8> {
        path.as_bytes().to_vec()
    }

    pub(super) fn path_from_bytes(bytes: &[u8]) -> PathBuf {
        OsString::from_vec(bytes.to_vec()).into()
    }
}

#[cfg(not(unix))]
mod imp {
    use std::{ffi::OsStr, path::PathBuf};

    pub(super) fn path_to_bytes(path: &OsStr) -> Vec<u8> {
        path.to_string_lossy().into_owned().into_bytes()
    }

    pub(super) fn path_from_bytes(bytes: &[u8]) -> PathBuf {
        String::from_utf8_lossy(bytes).into_owned().into()
    }
}

/// The daemon's local endpoint: a Unix socket, or on Windows a named pipe.
/// A browser has neither, and reaches the daemon through `rho-ui serve`;
/// nor has a build without `local`, which reaches no daemon on this
/// machine.
#[cfg(local)]
pub(crate) mod endpoint {
    #[cfg(windows)]
    use std::time::{Duration, Instant};
    use std::{
        io,
        path::{Path, PathBuf},
        process::Command,
    };

    #[cfg(windows)]
    use rho_protocol::CloseOnShutdown;
    use rho_protocol::{
        Client, ClientHello, HandshakeOptions, HelloResponse, LocalDaemon, LocalDaemonError,
        Notifications,
    };
    #[cfg(windows)]
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
    #[cfg(unix)]
    use tokio::net::UnixStream;

    use crate::DaemonError;

    /// Connects to the daemon of the rho home `home` as `hello`, first
    /// starting it with `rho daemon start` through `rho` when none runs.
    /// Runs on the I/O runtime, whose timer `LocalDaemon` needs on Windows
    /// to wait out a daemon pipe whose instances are all taken.
    ///
    /// # Errors
    ///
    /// Says why, naming the command or socket that failed.
    pub(crate) async fn connect_or_start(
        home: PathBuf,
        rho: Command,
        hello: ClientHello,
    ) -> Result<(Client, Notifications, HelloResponse), DaemonError> {
        local(home)
            .connect_or_start(rho, hello)
            .await
            .map_err(failure)
    }

    /// The daemon of the rho home `home`, whose setting decides whether the
    /// sessions opened over it trust their projects' hooks.
    fn local(home: PathBuf) -> LocalDaemon {
        let options = HandshakeOptions::default().with_hooks_setting();
        LocalDaemon::new(home).with_handshake_options(options)
    }

    /// Why `LocalDaemon` couldn't connect.
    fn failure(error: LocalDaemonError) -> DaemonError {
        match error {
            LocalDaemonError::Handshake(error) => error.into(),
            // Each names the command or socket that failed, and why.
            other => DaemonError::Unreachable(other.to_string()),
        }
    }

    /// Connects to the daemon of the rho home `home` and completes the
    /// handshake as `hello`, never starting one. Runs on the I/O runtime.
    ///
    /// # Errors
    ///
    /// Fails if no daemon answers there, or the handshake fails.
    pub(crate) async fn connect_running(
        home: PathBuf,
        hello: ClientHello,
    ) -> Result<(Client, Notifications, HelloResponse), DaemonError> {
        local(home.clone())
            .connect(hello)
            .await
            .map_err(failure)?
            .ok_or_else(|| {
                DaemonError::Unreachable(format!("Rho isn't answering for {} yet", home.display()))
            })
    }

    /// Connects to the socket at `path`. Runs on the I/O runtime.
    ///
    /// # Errors
    ///
    /// Fails if nothing listens there.
    #[cfg(unix)]
    pub(crate) async fn connect(path: &Path) -> io::Result<UnixStream> {
        UnixStream::connect(path).await
    }

    /// Connects to the named pipe at `path`, waiting while every instance
    /// is taken, as when two clients open it at once. Runs on the I/O
    /// runtime. A pipe can't close one direction alone, so the client's
    /// shutdown closes it whole, as rho's own client does; else a dropped
    /// client and the daemon would each wait for the other.
    ///
    /// The wait copies rho-protocol's for a rho home's pipe
    /// (`local_daemon_pipe::open`), which it doesn't offer for a path:
    /// delete this one when it does.
    ///
    /// # Errors
    ///
    /// Fails if nothing listens there, or every instance stays taken for
    /// `PIPE_BUSY_TIMEOUT`.
    #[cfg(windows)]
    pub(crate) async fn connect(path: &Path) -> io::Result<CloseOnShutdown<NamedPipeClient>> {
        // `ERROR_PIPE_BUSY` in winerror.h.
        const ERROR_PIPE_BUSY: i32 = 231;
        // rho-protocol's: the server makes the next instance as soon as one
        // is taken, so the wait is a task wake-up; measured there at 324 ms
        // at most with 256 clients at once on 16 loaded cores.
        const PIPE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);
        // Each attempt is one `CreateFile` on a local pipe.
        const PIPE_BUSY_POLL_INTERVAL: Duration = Duration::from_millis(5);
        let started = Instant::now();
        loop {
            match ClientOptions::new().open(path) {
                Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY) => {}
                opened => return opened.map(CloseOnShutdown::new),
            }
            let elapsed = started.elapsed();
            if elapsed >= PIPE_BUSY_TIMEOUT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "every instance of {} stayed taken for PIPE_BUSY_TIMEOUT ({PIPE_BUSY_TIMEOUT:?}; waited {elapsed:?})",
                        path.display()
                    ),
                ));
            }
            tokio::time::sleep(PIPE_BUSY_POLL_INTERVAL).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        |name| {
            vars.iter()
                .find(|(set, _)| *set == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn the_rho_home_is_rho_home_else_dot_rho_in_home() {
        let both = [("RHO_HOME", "/srv/rho"), ("HOME", "/home/me")];
        assert_eq!(rho_home_from(env(&both)), Some(PathBuf::from("/srv/rho")));
        let empty = [("RHO_HOME", ""), ("HOME", "/home/me")];
        assert_eq!(
            rho_home_from(env(&empty)),
            Some(PathBuf::from("/home/me/.rho"))
        );
        assert_eq!(rho_home_from(env(&[("HOME", "")])), None);
    }

    /// A leading `~` is the home directory, alone or as a path's first
    /// part; `~user` and a `~` further in are kept.
    #[test]
    fn a_leading_tilde_is_home() {
        let home = Path::new("/home/me");
        let expand = |path: &str| expand_tilde(Path::new(path), home);
        assert_eq!(expand("~"), home);
        assert_eq!(expand("~/"), home);
        assert_eq!(expand("~/code"), home.join("code"));
        assert_eq!(expand("~me/code"), Path::new("~me/code"));
        assert_eq!(expand("code/~"), Path::new("code/~"));
        assert_eq!(expand("/srv/code"), Path::new("/srv/code"));
        #[cfg(windows)]
        assert_eq!(expand(r"~\code"), home.join("code"));
    }

    #[cfg(unix)]
    #[test]
    fn unix_app_dirs_follow_xdg_and_take_no_relative_base() {
        let set = [("XDG_STATE_HOME", "/x/state"), ("HOME", "/home/me")];
        assert_eq!(
            app_dir_from(AppDir::State, env(&set)),
            Some(PathBuf::from("/x/state/rho-ui"))
        );
        let relative = [("XDG_CONFIG_HOME", "rel"), ("HOME", "/home/me")];
        assert_eq!(
            app_dir_from(AppDir::Config, env(&relative)),
            Some(PathBuf::from("/home/me/.config/rho-ui"))
        );
        assert_eq!(
            app_dir_from(AppDir::Cache, env(&relative)),
            Some(PathBuf::from("/home/me/.cache/rho-ui"))
        );
        assert_eq!(app_dir_from(AppDir::Config, env(&[])), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_finds_home_app_data_and_the_rho_install_dir() {
        let profile = [
            ("USERPROFILE", r"C:\Users\me"),
            ("APPDATA", r"C:\Users\me\AppData\Roaming"),
        ];
        assert_eq!(
            home_dir_from(env(&profile)),
            Some(PathBuf::from(r"C:\Users\me"))
        );
        assert_eq!(
            app_dir_from(AppDir::State, env(&profile)),
            Some(PathBuf::from(r"C:\Users\me\AppData\Roaming\rho-ui\state"))
        );
        let local = [("LOCALAPPDATA", r"C:\Users\me\AppData\Local")];
        assert_eq!(
            app_dir_from(AppDir::Cache, env(&local)),
            Some(PathBuf::from(r"C:\Users\me\AppData\Local\rho-ui\cache"))
        );
        assert_eq!(
            rho_install_dir_from(env(&local)),
            Some(PathBuf::from(r"C:\Users\me\AppData\Local\Programs\rho\bin"))
        );
    }

    /// A path that isn't UTF-8 keeps its bytes there and back, so a project
    /// saved with one reads back as the same folder.
    #[cfg(unix)]
    #[test]
    fn path_bytes_round_trip_what_isnt_utf8() {
        let bytes = b"/w/\xff";
        assert_eq!(path_to_bytes(path_from_bytes(bytes).as_os_str()), bytes);
    }
}
