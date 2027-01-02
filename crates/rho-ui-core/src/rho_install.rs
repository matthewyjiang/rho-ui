//! A machine's `rho` program, apart from its daemon: whether rho is there,
//! whether a newer release is out, installing or updating it, and
//! restarting a daemon too old to talk to. On this machine rho-ui runs
//! `rho` itself: `rho --version` and `rho update --check --json` to check,
//! `rho daemon restart` to restart. Installing runs rho's own installer,
//! its `install.sh` with `sh` on Unix ([`INSTALL_SCRIPT`]) and its
//! `install.ps1` with `powershell` on Windows. On a machine reached over
//! ssh or through `rho-ui serve`, which is Unix, each of these is one POSIX
//! `sh` script: [`CHECK_SCRIPT`], [`INSTALL_SCRIPT`] and [`RESTART_SCRIPT`].
//!
//! Everywhere the daemon updates rho, from rho 3.11 (`through_daemon`),
//! saying how it goes. With no daemon that can, rho-ui runs `rho update`,
//! elsewhere as [`UPDATE_SCRIPT`]. On this machine the daemon also says
//! whether a newer rho installs without a terminal: `rho update` runs from
//! rho's folder, so it can't update a Scoop install, which the daemon can.
//! A machine reached over its daemon's WebSocket bridge has only its
//! daemon.

mod through_daemon;

use self::through_daemon::Told;
pub use self::through_daemon::{
    check_switch_through_bridge, check_through_bridge, update_through_bridge, Unscripted,
};

#[cfg(local)]
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use futures::channel::mpsc::UnboundedSender;
use rho_protocol::ReleaseChannel;
use serde::Deserialize;
#[cfg(local)]
use tokio::sync::oneshot;

#[cfg(ssh)]
use crate::ssh::SshTarget;
use crate::{link::Link, server::ServerTarget, DaemonError};
#[cfg(local)]
use crate::{platform, DaemonTarget};

/// Where a machine's `rho` program runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RhoInstall {
    /// This machine, running `rho`: a name looked up on `PATH`, or a path.
    /// Not in a browser, which reaches every machine through `rho-ui serve`.
    #[cfg(local)]
    Here {
        /// The program.
        rho: PathBuf,
        /// Its daemon, which updates it, from rho 3.11: at a rho home or a
        /// socket on this machine.
        daemon: DaemonTarget,
    },
    /// A remote machine, running its target's `rho` over ssh.
    #[cfg(ssh)]
    Ssh(SshTarget),
    /// The machine of a `rho-ui serve`, running its target's `rho` there.
    Server(ServerTarget),
}

/// What [`RhoInstall::check`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RhoCheck {
    /// No `rho` program runs there.
    Missing,
    /// rho is installed.
    Installed {
        /// Its version, such as `3.1.0`: the program's on disk, which the
        /// daemon may not run yet.
        current: String,
        /// Whether a newer release is out.
        update: Update,
    },
}

/// Whether a newer rho is out, as `rho update --check` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    /// The newest release is installed.
    UpToDate,
    /// A newer release is out, and [`RhoInstall::update`] installs it.
    Available {
        /// Its version.
        latest: String,
    },
    /// A newer release is out, but installing it needs a terminal, as when
    /// the package manager asks for a password, or rho only prints the
    /// command, as on Windows before rho 3.10.
    InTerminal {
        /// Its version.
        latest: String,
        /// The command that installs it.
        command: String,
    },
    /// rho couldn't tell, as when GitHub is out of reach. Why, in rho's
    /// words.
    Unknown(String),
    /// rho can't look: it is from before `update --check`, or, through its
    /// daemon, before `rho/daemon/update/check`. It may be the newest.
    CantCheck,
}

/// What switching a machine's rho to other releases would do, as its daemon
/// says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RhoSwitch {
    /// rho there is from before 3.46, and knows no such choice.
    TooOld,
    /// rho was installed with `installer`, a package manager that has only
    /// Stable.
    OnlyStable {
        /// Its name.
        installer: &'static str,
    },
    /// It would change rho `current` as `update` says: to an older version
    /// perhaps, back to Stable. With none out, it only saves the choice.
    Would {
        /// The version the daemon runs.
        current: String,
        /// What it would install.
        update: Update,
    },
}

/// What updating rho through its daemon did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonUpdate {
    /// rho `to` is installed, and the daemon moves onto it.
    Installed {
        /// The version installed.
        to: String,
        /// How many things in progress the daemon waits for before it
        /// restarts onto it. 0 for one that restarts now, and for one that
        /// stops for the next client to start it, waiting or not: asked to
        /// restart, that one runs the old program again. The daemon's
        /// status says so too, but only from its next look at its program,
        /// up to a second on.
        waiting_for: u64,
    },
    /// The newest rho runs already.
    UpToDate {
        /// Its version.
        current: String,
    },
    /// Only a person at a terminal there can update rho, as when its
    /// package manager asks for a password.
    InTerminal {
        /// The version it runs.
        current: String,
        /// The newest version out.
        latest: String,
        /// What installs it.
        command: String,
    },
}

impl DaemonUpdate {
    /// What a check of rho there would find now.
    #[must_use]
    pub fn check(&self) -> RhoCheck {
        let (current, update) = match self {
            Self::Installed { to, .. } => (to.clone(), Update::UpToDate),
            Self::UpToDate { current } => (current.clone(), Update::UpToDate),
            Self::InTerminal {
                current,
                latest,
                command,
            } => (
                current.clone(),
                Update::InTerminal {
                    latest: latest.clone(),
                    command: command.clone(),
                },
            ),
        };
        RhoCheck::Installed { current, update }
    }
}

/// How an update through the daemon is coming along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateProgress {
    /// The updater printed this line, the newest whole one.
    Said(String),
    /// rho `to` is installed, and the daemon, which refused rho-ui for
    /// being older, restarts onto it once the `waiting_for` jobs, logins
    /// and turns in progress there end: the update returns then.
    Restarts {
        /// The version installed.
        to: String,
        /// What it waits for.
        waiting_for: u64,
    },
}

fn cant_switch() -> DaemonError {
    DaemonError::Unreachable("Rho there can't switch between releases".into())
}

impl RhoInstall {
    /// Finds out whether rho is there and a newer release is out. Asks
    /// GitHub, through rho, once, and through the daemon once more for what
    /// only that may know: here, whether a newer one installs without a
    /// terminal; elsewhere, whether one is out, when rho couldn't tell, as
    /// the daemon may have the proxy that a script there lacks.
    ///
    /// # Errors
    ///
    /// Fails if rho or the script can't run there, as when ssh can't reach
    /// the machine.
    pub async fn check(&self) -> Result<RhoCheck, DaemonError> {
        let checked = match self.place().await? {
            #[cfg(local)]
            Place::Here(rho, daemon) => {
                let rho = rho.to_owned();
                match on_own_thread(move || check_here(&find_rho(&rho))).await? {
                    Ok(found) => Ok(refine(found, daemon).await),
                    failed => failed,
                }
            }
            Place::There(link, rho) => {
                let output = link.run_script(CHECK_SCRIPT, &[rho]).await?;
                match parse_check(&String::from_utf8_lossy(&output)) {
                    Ok(RhoCheck::Installed {
                        current,
                        update: update @ Update::Unknown(_),
                    }) => {
                        let told = through_daemon::check_through_link(link, rho.to_owned(), None)
                            .await
                            .and_then(Told::check);
                        let update = as_told(update, told, &current);
                        Ok(RhoCheck::Installed { current, update })
                    }
                    checked => checked,
                }
            }
        };
        checked.map_err(|why| DaemonError::Unreachable(format!("Rho's update check {why}")))
    }

    /// Installs the newest rho of `releases`, which it then follows, with
    /// its installer, where the program is if it is a path, else in the
    /// installer's own folder ([`crate::platform::rho_install_dir`] here,
    /// `~/.local/bin` on a remote machine). The installer has only Stable,
    /// so for the beta the rho it installed switches itself ([`TO_BETA`]).
    ///
    /// # Errors
    ///
    /// Fails, with what the installer or the switch printed, if one fails or
    /// can't run; or with [`DaemonError::Offline`] once the link there went
    /// quiet.
    pub async fn install(&self, releases: ReleaseChannel) -> Result<(), DaemonError> {
        let beta = releases == ReleaseChannel::Beta;
        match self.place().await? {
            #[cfg(local)]
            Place::Here(rho, _) => {
                let rho = rho.to_owned();
                on_own_thread(move || {
                    install_here(&rho)?;
                    if beta {
                        update_here(&find_rho(&rho), &[TO_BETA])?;
                    }
                    Ok(())
                })
                .await?
            }
            Place::There(link, rho) => {
                let link = link.watched();
                link.run_long_script(INSTALL_SCRIPT, &[rho]).await?;
                if beta {
                    link.run_long_script(UPDATE_SCRIPT, &[rho, TO_BETA]).await?;
                }
                Ok(())
            }
        }
    }

    /// Where [`Self::install`] puts rho: the folder of the program when
    /// it is a path, else the installer's own folder; `None` where a
    /// `rho-ui serve` decides, or this machine's installer has no folder.
    #[must_use]
    pub fn install_dir(&self) -> Option<std::path::PathBuf> {
        match self {
            #[cfg(local)]
            Self::Here { rho, .. } if rho.components().count() > 1 => {
                rho.parent().map(Path::to_path_buf)
            }
            #[cfg(local)]
            Self::Here { .. } => platform::rho_install_dir(),
            // As `INSTALL_SCRIPT` places it.
            #[cfg(ssh)]
            Self::Ssh(target) => Some(std::path::PathBuf::from(
                target
                    .rho()
                    .rsplit_once('/')
                    .map_or("~/.local/bin", |(dir, _)| dir),
            )),
            Self::Server(_) => None,
        }
    }

    /// Installs the newest release the way rho was installed: through the
    /// daemon, which says what it did, sending its progress to `progress`,
    /// and moves onto the new rho once nothing would be cut short; else
    /// with `rho update`, which says nothing more, and whose daemon
    /// upgrades in place as that one would. `rho update` runs only when no
    /// daemon answers there, or it is from before rho 3.11, or, in a
    /// browser, when the daemon refuses rho-ui for being older. Of a `switch`
    /// to other releases, it makes only one to the beta, on another machine.
    ///
    /// # Errors
    ///
    /// Fails with the daemon's words, or with what rho printed; or with why
    /// a daemon that listens couldn't be asked, as one that didn't answer
    /// its hello in time, or one newer than rho-ui
    /// ([`DaemonError::Incompatible`]); or with [`DaemonError::Offline`]
    /// once the link there went quiet; or as nothing there can `switch`.
    pub async fn update(
        &self,
        switch: Option<ReleaseChannel>,
        progress: UnboundedSender<UpdateProgress>,
    ) -> Result<Option<DaemonUpdate>, DaemonError> {
        match self.place().await? {
            #[cfg(local)]
            Place::Here(rho, daemon) => {
                let daemon = daemon.clone();
                if let Some(update) =
                    through_daemon::update_through_local(daemon, switch, progress).await?
                {
                    return Ok(Some(update));
                }
                if switch.is_some() {
                    return Err(cant_switch());
                }
                let rho = rho.to_owned();
                on_own_thread(move || update_here(&find_rho(&rho), &[]))
                    .await?
                    .map(|()| None)
            }
            Place::There(link, rho) => {
                let link = link.watched();
                let update = through_daemon::update_through_link(
                    link.clone(),
                    rho.to_owned(),
                    switch,
                    progress,
                );
                if let Some(update) = update.await? {
                    return Ok(Some(update));
                }
                let args: &[&str] = match switch {
                    None => &[rho],
                    Some(ReleaseChannel::Beta) => &[rho, TO_BETA],
                    Some(_) => return Err(cant_switch()),
                };
                link.run_long_script(UPDATE_SCRIPT, args)
                    .await
                    .map(|_| None)
            }
        }
    }

    /// What switching the machine to the releases of `channel` would do.
    ///
    /// # Errors
    ///
    /// Why its daemon couldn't be asked, or its lookup failed.
    pub async fn check_switch(&self, channel: ReleaseChannel) -> Result<RhoSwitch, DaemonError> {
        let told = match self.place().await? {
            #[cfg(local)]
            Place::Here(_, daemon) => {
                through_daemon::check_through_local(daemon.clone(), Some(channel)).await?
            }
            Place::There(link, rho) => {
                through_daemon::check_through_link(link, rho.to_owned(), Some(channel)).await?
            }
        };
        Told::switch(told, channel)
    }

    /// Restarts the machine's daemon with `rho daemon restart`, which
    /// stops a daemon that refused rho-ui's handshake for its older
    /// protocol and starts the rho installed. That is what rho says to do
    /// then: `rho/daemon/restart` needs a handshake first. Here it runs
    /// with this process's environment, as the daemon rho-ui connects to
    /// is the one of its rho home.
    ///
    /// # Errors
    ///
    /// Fails, with what rho printed, if it fails or can't run.
    pub async fn restart_daemon(&self) -> Result<(), DaemonError> {
        match self.place().await? {
            #[cfg(local)]
            Place::Here(rho, _) => {
                let rho = find_rho(rho);
                on_own_thread(move || {
                    run(platform::background_command(&rho).args(["daemon", "restart"]))
                })
                .await?
            }
            Place::There(link, rho) => link.run_script(RESTART_SCRIPT, &[rho]).await.map(drop),
        }
    }

    /// Where `rho` runs: here, or through the link to its machine, opened
    /// if none is.
    #[cfg_attr(
        not(ssh),
        expect(
            clippy::unused_async,
            clippy::unused_async_trait_impl,
            reason = "only an ssh link waits to open"
        )
    )]
    async fn place(&self) -> Result<Place<'_>, DaemonError> {
        Ok(match self {
            #[cfg(local)]
            Self::Here { rho, daemon } => Place::Here(rho, daemon),
            #[cfg(ssh)]
            Self::Ssh(target) => Place::There(Link::Ssh(target.link().await?), target.rho()),
            Self::Server(target) => Place::There(Link::Server(target.link()), target.rho()),
        })
    }
}

/// Where a [`RhoInstall`]'s `rho` runs.
enum Place<'a> {
    /// This machine, running this program, and its daemon.
    #[cfg(local)]
    Here(&'a Path, &'a DaemonTarget),
    /// Another machine, running this program there.
    There(Link, &'a str),
}

#[cfg(local)]
/// Runs `job` on a thread of its own, and waits for it without blocking:
/// it may wait minutes on the network, and isn't the daemon socket's work
/// (see `exec::io`).
///
/// # Errors
///
/// [`DaemonError::Closed`] if the job panicked.
pub(crate) async fn on_own_thread<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, DaemonError> {
    let (reply, ran) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = reply.send(job());
    });
    ran.await.map_err(|_| DaemonError::Closed)
}

#[cfg(local)]
/// Runs `command` here and returns how it ended and what it printed.
/// Blocks until it ends.
///
/// # Errors
///
/// Says why if it can't start.
pub(crate) fn output(command: &mut Command) -> Result<Output, DaemonError> {
    command.output().map_err(|error| {
        let program = command.get_program().to_string_lossy();
        DaemonError::Unreachable(format!("couldn't run {program}: {error}"))
    })
}

#[cfg(local)]
/// Whether a program that ended as `output` says succeeded, else an error
/// with what it printed in `said`, or how it ended if that is empty.
pub(crate) fn succeeded(output: &Output, said: &[u8]) -> Result<(), DaemonError> {
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(said);
    Err(DaemonError::Unreachable(match said.trim() {
        "" => format!("it ended with {}", output.status),
        said => said.to_owned(),
    }))
}

/// Runs `command` here. Blocks until it ends.
///
/// # Errors
///
/// Fails, with what it wrote to stderr, if it fails or can't start.
#[cfg(local)]
fn run(command: &mut Command) -> Result<(), DaemonError> {
    let output = output(command)?;
    succeeded(&output, &output.stderr)
}

#[cfg(local)]
/// Runs `rho update` with `args` and the program `rho` here. Blocks until
/// it ends.
///
/// # Errors
///
/// Fails, with all rho printed, stdout and then stderr, if it fails or
/// can't start, as [`UPDATE_SCRIPT`] reports both.
fn update_here(rho: &Path, args: &[&str]) -> Result<(), DaemonError> {
    let output = output(platform::background_command(rho).arg("update").args(args))?;
    succeeded(
        &output,
        &[output.stdout.as_slice(), output.stderr.as_slice()].concat(),
    )
}

#[cfg(local)]
/// What the program `rho` here says of itself and of the newest release,
/// read as [`parse_check`] reads [`CHECK_SCRIPT`]'s output. A program that
/// isn't there is [`RhoCheck::Missing`]. Blocks while rho asks GitHub.
fn check_here(rho: &Path) -> Result<RhoCheck, String> {
    let couldnt = |error: io::Error| format!("couldn't run {}: {error}", rho.display());
    let version = match platform::background_command(rho).arg("--version").output() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(RhoCheck::Missing),
        Err(error) => return Err(couldnt(error)),
        Ok(output) => output.stdout,
    };
    let check = platform::background_command(rho)
        .args(["update", "--check", "--json"])
        .output()
        .map_err(couldnt)?;
    let said = if check.status.success() {
        check.stdout
    } else {
        check.stderr
    };
    let version = String::from_utf8_lossy(&version);
    read_check(
        check.status.code(),
        version.lines().next().unwrap_or_default(),
        String::from_utf8_lossy(&said).trim(),
    )
}

/// Runs rho's `install.sh` here with [`INSTALL_SCRIPT`], as on a remote
/// machine: the installer is a POSIX `sh` script.
#[cfg(all(local, unix))]
fn install_here(rho: &Path) -> Result<(), DaemonError> {
    let mut command = platform::background_command("sh");
    command.arg("-c").arg(INSTALL_SCRIPT).arg("sh").arg(rho);
    run(&mut command)
}

/// Runs rho's [`INSTALL_PS1`] with `powershell`, into the folder of the
/// program `rho` when it is a path, as [`INSTALL_SCRIPT`] does with
/// `install.sh`.
#[cfg(all(local, windows))]
fn install_here(rho: &Path) -> Result<(), DaemonError> {
    let mut command = platform::background_command("powershell");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
        ])
        .arg(format!("irm {INSTALL_PS1} | iex"));
    let rho = expand_home(rho, platform::home_dir().as_deref());
    if let Some(dir) = rho.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        command.env("RHO_INSTALL_DIR", dir);
    }
    run(&mut command)
}

/// The `sh` that finds the program `$rho` names on a remote machine: a
/// leading `~/` is the home directory, and plain `rho` not on `PATH` falls
/// back to `~/.local/bin`, where rho's install script puts it. `find_rho`
/// is the same rule here. A macro, so `concat!` and `format!` can take it.
macro_rules! find_rho_sh {
    () => {
        r#"case $rho in "~/"*) rho="$HOME/${rho#??}" ;; esac
if [ "$rho" = rho ] && ! command -v rho >/dev/null 2>&1 && [ -x "$HOME/.local/bin/rho" ]; then
  rho=$HOME/.local/bin/rho
fi
"#
    };
}
pub(crate) use find_rho_sh;

/// Checks rho on a remote machine, as `check_here` does here. Prints
/// [`MISSING`] if there is no rho, else [`CHECKED`], `rho update --check
/// --json`'s exit status on a line, `rho --version`, and what the check
/// printed: its JSON on stdout when it succeeded, else its stderr. Read
/// with [`parse_check`].
const CHECK_SCRIPT: &str = concat!(
    "rho=$1\n",
    find_rho_sh!(),
    r#"if ! command -v "$rho" >/dev/null 2>&1; then
  printf '\nrho-ui-rho-missing\n'
  exit
fi
version=$("$rho" --version 2>/dev/null)
errors=$(mktemp) || exit
said=$("$rho" update --check --json 2>"$errors")
status=$?
[ "$status" -eq 0 ] || said=$(cat "$errors")
rm -f "$errors"
printf '\nrho-ui-rho-checked\n%s\n%s\n%s' "$status" "$version" "$said"
"#
);

/// Runs rho's install script, published with its docs, into the folder
/// of the program when it is a path: on a remote machine, and here on
/// Unix. Output goes to stderr, which a failure reports.
const INSTALL_SCRIPT: &str = r#"exec 1>&2
rho=$1
case $rho in
  "~/"*) RHO_INSTALL_DIR="$HOME/$(dirname "${rho#??}")"; export RHO_INSTALL_DIR ;;
  */*) RHO_INSTALL_DIR=$(dirname "$rho"); export RHO_INSTALL_DIR ;;
esac
script=$(curl -fsSL https://matthewyjiang.github.io/rho/install.sh) || exit
printf '%s\n' "$script" | sh
"#;

/// rho's installer for Windows, a PowerShell script published beside the
/// `install.sh` that [`INSTALL_SCRIPT`] fetches.
#[cfg(all(local, windows))]
const INSTALL_PS1: &str = "https://matthewyjiang.github.io/rho/install.ps1";

/// Runs `rho update`, with the arguments after the program, on a remote
/// machine, with no terminal. A rho from before 3.46, which doesn't know
/// [`TO_BETA`], updates within Stable first. Output goes to stderr, which a
/// failure reports.
const UPDATE_SCRIPT: &str = concat!(
    "exec 1>&2\nrho=$1\nshift\n",
    find_rho_sh!(),
    r#"if [ "${1:-}" = --beta ] && ! "$rho" update --help 2>/dev/null </dev/null | grep -q -e --beta; then
  "$rho" update </dev/null || exit
fi
exec "$rho" update "$@" </dev/null
"#
);

/// Has `rho update` switch to the beta: it installs the newest one, if one
/// is newer, and follows the beta from then on.
const TO_BETA: &str = "--beta";

/// Runs `rho daemon restart` on a remote machine. Output goes to stderr,
/// which a failure reports.
const RESTART_SCRIPT: &str = concat!(
    "exec 1>&2\nrho=$1\n",
    find_rho_sh!(),
    "exec \"$rho\" daemon restart </dev/null\n"
);

/// Printed when there is no rho, after whatever a login file printed.
const MISSING: &str = "\nrho-ui-rho-missing\n";
/// Printed before the check's results.
const CHECKED: &str = "\nrho-ui-rho-checked\n";

/// What `rho update --check --json` prints.
#[derive(Deserialize)]
struct CheckJson {
    current: String,
    latest: String,
    update_available: bool,
    /// `null` without an update.
    command: Option<String>,
    needs_terminal: bool,
}

impl CheckJson {
    /// What a check of rho found, as it says: over ssh, or as a daemon's
    /// `rho/daemon/update/check` answers it, in the same fields.
    fn found(self) -> RhoCheck {
        RhoCheck::Installed {
            current: self.current,
            update: match (self.update_available, self.needs_terminal) {
                (false, _) => Update::UpToDate,
                (true, false) => Update::Available {
                    latest: self.latest,
                },
                (true, true) => Update::InTerminal {
                    latest: self.latest,
                    command: self.command.unwrap_or_else(|| "rho update".to_owned()),
                },
            },
        }
    }
}

/// What a check here found, `found`, with how a newer rho it found
/// installs as `daemon` says, when it tells: the daemon runs the update, and
/// may install unattended what `rho update` can't, as a Scoop install
/// (rho#2386). Otherwise `rho update --check`'s word stands: no daemon runs,
/// it can't check, or its lookup failed.
#[cfg(local)]
async fn refine(found: RhoCheck, daemon: &DaemonTarget) -> RhoCheck {
    let RhoCheck::Installed {
        current,
        update: update @ (Update::Available { .. } | Update::InTerminal { .. }),
    } = found
    else {
        return found;
    };
    let told = through_daemon::check_through_local(daemon.clone(), None)
        .await
        .and_then(Told::check);
    let update = as_told(update, told, &current);
    RhoCheck::Installed { current, update }
}

/// `update`, which a check of rho `current` there found, or what its daemon
/// `told`, if it could tell. The daemon may still run an older rho than
/// `current`, the newest.
fn as_told(update: Update, told: Result<Option<RhoCheck>, DaemonError>, current: &str) -> Update {
    let Ok(Some(RhoCheck::Installed { update: told, .. })) = told else {
        return update;
    };
    match told {
        Update::Available { latest } | Update::InTerminal { latest, .. } if latest == current => {
            Update::UpToDate
        }
        Update::UpToDate | Update::Available { .. } | Update::InTerminal { .. } => told,
        Update::Unknown(_) | Update::CantCheck => update,
    }
}

/// Reads [`CHECK_SCRIPT`]'s output.
fn parse_check(output: &str) -> Result<RhoCheck, String> {
    if output.ends_with(MISSING) {
        return Ok(RhoCheck::Missing);
    }
    let (_, checked) = output
        .rsplit_once(CHECKED)
        .ok_or("printed nothing it should")?;
    let mut lines = checked.splitn(3, '\n');
    let status = lines.next().unwrap_or_default();
    let version = lines.next().unwrap_or_default();
    let said = lines.next().unwrap_or_default().trim();
    read_check(status.parse().ok(), version, said)
}

/// What a check of an installed rho found, from `rho update --check
/// --json`'s exit code (`None` if a signal ended it), the first line `rho
/// --version` printed, and what the check said: its JSON when it
/// succeeded, else its stderr.
fn read_check(code: Option<i32>, version: &str, said: &str) -> Result<RhoCheck, String> {
    if code == Some(0) {
        let json: CheckJson = serde_json::from_str(said)
            .map_err(|error| format!("printed what isn't its JSON ({error}): {said}"))?;
        return Ok(json.found());
    }
    // `rho 3.1.0`, as clap prints it.
    let current = version
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| format!("found a Rho whose --version printed {version:?}"))?
        .to_owned();
    let update = match code {
        // clap's exit status for an option it doesn't know: a rho from
        // before `update --check`. It may still be the newest release.
        Some(2) => Update::CantCheck,
        _ => Update::Unknown(said.strip_prefix("Error: ").unwrap_or(said).to_owned()),
    };
    Ok(RhoCheck::Installed { current, update })
}

#[cfg(local)]
/// The program `rho` names on this machine: itself, its leading `~/` the
/// home directory, unless it is plain `rho`, which `PATH` lacks, and rho's
/// installer put one in its folder ([`platform::rho_install_dir`]): a
/// desktop session's `PATH` often lacks that. [`find_rho_sh`] is the same
/// rule in `sh`.
#[must_use]
pub(crate) fn find_rho(rho: &Path) -> PathBuf {
    find_rho_in(
        rho,
        std::env::var_os("PATH").as_deref(),
        platform::home_dir().as_deref(),
        platform::rho_install_dir(),
    )
}

#[cfg(local)]
fn find_rho_in(
    rho: &Path,
    path: Option<&OsStr>,
    home: Option<&Path>,
    install_dir: Option<PathBuf>,
) -> PathBuf {
    let rho = expand_home(rho, home);
    if rho != Path::new("rho") {
        return rho;
    }
    // `rho.exe` on Windows, which `Command` finds as `rho`.
    let program = format!("rho{}", std::env::consts::EXE_SUFFIX);
    let on_path = path
        .is_some_and(|path| std::env::split_paths(path).any(|dir| dir.join(&program).is_file()));
    if on_path {
        return rho;
    }
    install_dir
        .map(|dir| dir.join(&program))
        .filter(|installed| installed.is_file())
        .unwrap_or(rho)
}

#[cfg(local)]
/// `rho` with a leading `~` as `home` (see [`platform::expand_tilde`]),
/// as `sh` reads the program's setting.
fn expand_home(rho: &Path, home: Option<&Path>) -> PathBuf {
    home.map_or_else(
        || rho.to_path_buf(),
        |home| platform::expand_tilde(rho, home),
    )
}

#[cfg(test)]
#[path = "rho_install_tests.rs"]
mod tests;
