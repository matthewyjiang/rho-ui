//! How the server becomes the program an update installed, in place: the
//! same process, on the same port, with the same key, so a tab, a bookmark,
//! a terminal and systemd all go on with it.
//!
//! Once it tried the new program (`trial.rs`), the old server replaces
//! itself with it ([`hand_over`]) and passes on two open descriptors, named
//! in [`HANDOVER`]: the listening socket, so no connection is refused
//! meanwhile, and a pipe that holds the key. So the key is never on disk, on
//! a command line or in an environment. The new program takes both
//! ([`handed_over`]) before it starts a thread or another program, which
//! could else inherit them.

use std::{
    convert::Infallible,
    fs::File,
    io::{self, Read as _, Write as _},
    net::TcpListener,
    os::{
        fd::{AsFd, AsRawFd as _, FromRawFd as _, OwnedFd, RawFd},
        unix::{fs::FileTypeExt as _, process::CommandExt as _},
    },
    process::Command,
    time::{Duration, Instant},
};

use rho_ui_core::release::ProgramFile;

use super::{
    auth::Token,
    trial::{Failure, Program},
};

/// The variable that names what the old server hands the new, as
/// `SOCKET:KEY`: the numbers of two open descriptors.
const HANDOVER: &str = "RHO_UI_SERVE_HANDOVER";

/// How long the children that the server's end killed may take to go. A
/// whole restart with one to kill took 12 to 24 ms here.
const CHILDREN_LIMIT: Duration = Duration::from_millis(500);

/// Replaces this process with `program`, if its file is still the
/// `tried_file` that passed the trial, handing it `listener` and `token`.
/// Call it once nothing else runs in this process: it collects every child
/// that ended.
///
/// Returns only if that failed, and says why; this process then goes on as
/// before.
pub(super) fn hand_over(
    program: &Program,
    tried_file: ProgramFile,
    listener: &TcpListener,
    token: &Token,
) -> Failure {
    if program.installation.program_file() != Some(tried_file) {
        return REPLACED.to_owned().into();
    }
    collect_children();
    let Err(error) = exec(program, listener, token);
    // `exec` has a broken pipe end the process, as other programs expect,
    // and leaves it so when it fails. Rust ignores the signal at start.
    // SAFETY: it sets no handler, so none can run at a bad moment.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    program.after_failure(format!("the Rho UI installed doesn't start here: {error}"))
}

/// Why a server doesn't hand over to a program it didn't try.
pub(super) const REPLACED: &str = "the Rho UI installed was replaced just now";

fn exec(program: &Program, listener: &TcpListener, token: &Token) -> io::Result<Infallible> {
    // It holds the key without a reader yet: a pipe takes 4 KiB at least.
    let (key, mut writer) = io::pipe()?;
    writer.write_all(token.as_str().as_bytes())?;
    drop(writer);
    let (socket, key) = (kept(listener)?, kept(&key)?);
    let handed = format!("{}:{}", socket.as_raw_fd(), key.as_raw_fd());
    Err(Command::new(program.installation.exe())
        .args(&program.args)
        .env(HANDOVER, handed)
        .exec())
}

/// A copy of `fd` that an exec keeps open.
fn kept(fd: &impl AsFd) -> io::Result<OwnedFd> {
    let copy = fd.as_fd().try_clone_to_owned()?;
    // SAFETY: `F_SETFD` takes no pointer, and `copy` is open. It clears
    // close-on-exec, the only flag there is.
    if unsafe { libc::fcntl(copy.as_raw_fd(), libc::F_SETFD, 0) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(copy)
}

/// What the server that was this process before handed over.
#[derive(Debug)]
pub(super) struct HandedOver {
    pub(super) token: Token,
    pub(super) listener: TcpListener,
}

/// Takes what the server that was this process before handed over, if one
/// did. Call it before this process starts a thread or another program.
///
/// # Errors
///
/// Says so if [`HANDOVER`] is set and doesn't name a socket and a key.
pub(super) fn handed_over() -> Result<Option<HandedOver>, String> {
    let Some(named) = std::env::var_os(HANDOVER) else {
        return Ok(None);
    };
    std::env::remove_var(HANDOVER);
    let bad = |why: &dyn std::fmt::Display| format!("{HANDOVER} is set, but {why}");
    let (socket, key) = named
        .to_str()
        .and_then(|named| named.split_once(':'))
        .and_then(|(socket, key)| Some((socket.parse::<RawFd>().ok()?, key.parse().ok()?)))
        // Not stdin, stdout or stderr, nor one twice: `adopt` owns each.
        .filter(|(socket, key)| *socket > 2 && *key > 2 && socket != key)
        .ok_or_else(|| bad(&"names no two descriptors"))?;
    let take = |fd| adopt(fd).map_err(|error| bad(&error));
    let listener = TcpListener::from(take(socket)?);
    let key = File::from(take(key)?);
    listener.local_addr().map_err(|error| bad(&error))?;
    let token = read_key(key).ok_or_else(|| bad(&"it holds no key"))?;
    Ok(Some(HandedOver { token, listener }))
}

/// The key in the pipe `key`, which is empty and closed after.
fn read_key(mut key: File) -> Option<Token> {
    if !key.metadata().ok()?.file_type().is_fifo() {
        return None;
    }
    let mut hex = String::new();
    key.read_to_string(&mut hex).ok()?;
    Token::from_hex(hex)
}

/// Takes the descriptor `fd` that this process was started with, and lets no
/// program it starts have it.
fn adopt(fd: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: `F_GETFD` takes no pointer, and fails on a number that is no
    // open descriptor.
    if unsafe { libc::fcntl(fd, libc::F_GETFD) } == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is open, and nothing here owns it: it came through the
    // exec, and `handed_over` takes each once, before anything opens one.
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    // A copy closes on exec.
    owned.try_clone()
}

/// Collects the children that ended, which the new program doesn't know of
/// and would keep as zombies: waits up to [`CHILDREN_LIMIT`] for all to.
fn collect_children() {
    let began = Instant::now();
    loop {
        // SAFETY: the status pointer may be null; `WNOHANG` never blocks.
        match unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } {
            // None is left.
            -1 => return,
            // Those left still run.
            0 if began.elapsed() >= CHILDREN_LIMIT => return,
            0 => std::thread::sleep(Duration::from_millis(5)),
            _ => {}
        }
    }
}
