//! rho-ui's own releases on GitHub: whether one newer than this rho-ui is
//! out, and which Rho it needs ([`watch`]), and installing it over this
//! rho-ui ([`install_release`]) with that release's own install script, the
//! one its docs tell people to run. Only an [`Installation`] the scripts
//! made can be updated in place.

#[cfg(unix)]
use std::ffi::OsString;
use std::{
    fs::{self, File, TryLockError},
    future::Future,
    io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

use rho_protocol::ReleaseChannel;
use serde::Deserialize;
use tempfile::TempDir;

#[cfg(unix)]
use crate::link::quote;
use crate::{
    platform,
    rho_install::{on_own_thread, output, succeeded},
    DaemonError, NewerRelease,
};

/// How long [`watch`] waits between checks. Each is one request to
/// github.com, not its API, and a second, for the Rho it needs, to
/// raw.githubusercontent.com when a newer release is out. Releases come
/// days apart.
const CHECK_EVERY: Duration = Duration::from_hours(1);

/// GitHub redirects this to the newest release's page,
/// `.../releases/tag/v{version}`. A page, not GitHub's API, so a check
/// uses none of the 60 API requests an hour that rho's own update checks
/// share.
const LATEST: &str = "https://github.com/matthewyjiang/rho-ui/releases/latest";

/// The newest releases, betas included, which [`LATEST`] never names: only
/// GitHub's API lists them, so only someone on the beta spends its requests.
/// A release is listed once its files are all there.
const RELEASES: &str = "https://api.github.com/repos/matthewyjiang/rho-ui/releases?per_page=100";

/// How long `curl` may take to ask for [`LATEST`], or fetch an install
/// script or a release's `needs-rho`, in seconds: each took under half a
/// second here (`needs-rho`, found or not, 0.04 to 0.18 s), so this only
/// stops one that hangs. The release's own download, inside the script,
/// has no limit: on a slow link it takes as long as it takes.
const FETCH_LIMIT_SECS: &str = "60";

/// The URL of `path` in rho-ui's repository at release `version`'s tag.
fn at_tag(version: &str, path: &str) -> String {
    format!("https://raw.githubusercontent.com/matthewyjiang/rho-ui/v{version}/{path}")
}

/// A rho-ui that the install scripts put in place, which an update
/// replaces: on macOS `Rho.app`, elsewhere `rho-ui` (`rho-ui.exe`), the
/// names the scripts write. Another, as a renamed copy, would get the
/// release beside it instead, and offer it again after every restart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    /// The program, which a restart runs.
    exe: PathBuf,
    /// The install script's setting that puts a release where `exe` is,
    /// and the folder it names.
    dir: (&'static str, PathBuf),
}

/// What tells one program file at an [`Installation`]'s path from the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramFile {
    written: SystemTime,
    length: u64,
}

/// The folder an install keeps the program it replaces in, beside it. Only
/// an install that holds the lock there uses the name.
const KEPT: &str = ".rho-ui.before";

/// What an install replaced, which goes back in its place when this is
/// dropped, unless the new program is accepted. It holds the lock on the
/// folder installed into, so no other rho-ui installs there meanwhile.
#[derive(Debug)]
#[must_use = "dropping it undoes the install"]
pub struct Replaced {
    installation: Installation,
    /// The program that the install put there.
    new: Option<ProgramFile>,
    /// The folder with what was there before, as `old`; `None` if it
    /// couldn't be kept, or needn't go back. Removed before the lock is let
    /// go of.
    kept: Option<TempDir>,
    lock: Option<File>,
}

impl Replaced {
    /// Leaves the new program in place for good.
    pub fn accept(mut self) {
        self.kept = None;
    }
}

impl Drop for Replaced {
    fn drop(&mut self) {
        let Some(kept) = self.kept.take() else {
            return;
        };
        // Not over what a script run by hand put there since.
        if self.installation.program_file() == self.new {
            let _ = put_in_place(&kept.path().join("old"), &self.installation.placed());
        }
    }
}

/// Moves the program `old` to `placed`, in the place of what is there, if
/// anything is: at no moment is none there.
#[cfg(not(target_os = "macos"))]
fn put_in_place(old: &Path, placed: &Path) -> io::Result<()> {
    fs::rename(old, placed)
}

/// Swaps the app `old` with the one at `placed`, or moves it there if none
/// is: at no moment is none there. Fails on a disk that can't swap, as one
/// that isn't APFS.
#[cfg(target_os = "macos")]
fn put_in_place(old: &Path, placed: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt as _};
    if !placed.exists() {
        return fs::rename(old, placed);
    }
    let old = CString::new(old.as_os_str().as_bytes())?;
    let placed = CString::new(placed.as_os_str().as_bytes())?;
    // SAFETY: both are strings that end in NUL and outlive the call.
    match unsafe { libc::renamex_np(old.as_ptr(), placed.as_ptr(), libc::RENAME_SWAP) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// How the install scripts lay rho-ui out.
#[derive(Clone, Copy, Debug)]
enum Layout {
    /// macOS: `{dir}/Rho.app/Contents/MacOS/rho-ui`, `dir` in `RHO_UI_APP_DIR`.
    App,
    /// Linux and Windows: `{dir}/rho-ui`, `dir` in `RHO_UI_INSTALL_DIR`.
    Bin,
}

impl Installation {
    /// The installation of the program `exe`, a full path without
    /// symlinks, if the install scripts laid it out.
    #[must_use]
    pub fn of(exe: &Path) -> Option<Self> {
        let layout = if cfg!(target_os = "macos") {
            Layout::App
        } else {
            Layout::Bin
        };
        Self::laid_out(exe, layout)
    }

    fn laid_out(exe: &Path, layout: Layout) -> Option<Self> {
        let program = format!("rho-ui{}", std::env::consts::EXE_SUFFIX);
        if exe.file_name()? != program.as_str() {
            return None;
        }
        let dir = match layout {
            Layout::App => {
                let app = exe.parent()?.parent()?.parent()?;
                let bundled =
                    exe.parent()?.ends_with("Contents/MacOS") && app.file_name()? == "Rho.app";
                bundled.then_some(("RHO_UI_APP_DIR", app.parent()?.to_path_buf()))?
            }
            Layout::Bin => ("RHO_UI_INSTALL_DIR", exe.parent()?.to_path_buf()),
        };
        Some(Self {
            exe: exe.to_path_buf(),
            dir,
        })
    }

    /// The program, which a restart runs.
    #[must_use]
    pub fn exe(&self) -> &Path {
        &self.exe
    }

    /// What an install replaces: the program, or on macOS the whole app.
    fn placed(&self) -> PathBuf {
        if cfg!(target_os = "macos") {
            self.dir.1.join("Rho.app")
        } else {
            self.exe.clone()
        }
    }

    /// Keeps what is installed in [`KEPT`] too, as `old`. Call it with the
    /// lock. `None` if it can't, or on Windows, where a program that runs
    /// can't be removed later.
    fn keep(&self) -> Option<TempDir> {
        if cfg!(windows) {
            return None;
        }
        // From an install that was killed.
        let _ = fs::remove_dir_all(self.dir.1.join(KEPT));
        let kept = tempfile::Builder::new()
            .prefix(KEPT)
            .rand_bytes(0)
            .tempdir_in(&self.dir.1)
            .ok()?;
        let old = kept.path().join("old");
        let made = if cfg!(target_os = "macos") {
            // Clones the files where the disk can, and keeps the signature.
            let mut copy = Command::new("/bin/cp");
            copy.arg("-cpR").arg(self.placed()).arg(old);
            output(&mut copy).is_ok_and(|output| output.status.success())
        } else {
            fs::hard_link(&self.exe, old).is_ok()
        };
        made.then_some(kept)
    }

    /// The command that installs release `version` here from a terminal.
    #[cfg(unix)]
    #[must_use]
    pub fn command_for(&self, version: &semver::Version) -> String {
        let (setting, dir) = &self.dir;
        let dir = quote(&dir.to_string_lossy());
        format!(
            "curl -fsSL https://matthewyjiang.github.io/rho-ui/install.sh | \
             RHO_UI_VERSION={version} {setting}={dir} sh"
        )
    }

    /// Tries whether this user may write where an install does, so one that
    /// can't says so before its download.
    ///
    /// # Errors
    ///
    /// Says what to do instead if not.
    fn check_writable(&self) -> Result<(), DaemonError> {
        let dir = &self.dir.1;
        tempfile::tempfile_in(dir).map(drop).map_err(|error| {
            DaemonError::Unreachable(format!(
                "Rho UI can't write to {}: {error}. Install the update from a terminal, as a \
                     user who can",
                dir.display()
            ))
        })
    }

    /// Runs `script`, a release's install script, once no other rho-ui
    /// installs into the same folder; `waiting` is called if one does. If
    /// that one replaced the program meanwhile, its install stands for this
    /// one too, and `script` doesn't run. Blocks until it ends, and answers
    /// with what it replaced.
    ///
    /// # Errors
    ///
    /// Fails, with what the script printed, if it fails or can't run.
    fn install_with(
        &self,
        script: &mut Command,
        waiting: impl FnOnce(),
    ) -> Result<Replaced, DaemonError> {
        let before = self.program_file();
        let lock = self.lock(waiting);
        let now = self.program_file();
        // If there was none before, the other install was halfway through its
        // swap, and may have put the old program back. If the program is
        // older now, the other install was undone.
        let other_installed = matches!(
            (before, now),
            (Some(before), Some(now)) if now != before && now.written >= before.written
        );
        let mut replaced = Replaced {
            installation: self.clone(),
            new: now,
            kept: None,
            lock,
        };
        if other_installed {
            return Ok(replaced);
        }
        if replaced.lock.is_some() {
            replaced.kept = self.keep();
        }
        let output = output(script)?;
        replaced.new = self.program_file();
        if replaced.new == now {
            // Nothing was replaced.
            replaced.kept = None;
        }
        // A script that failed after it did, as on a full disk, is undone. So
        // is one run by hand meanwhile, as nothing tells the two apart.
        succeeded(
            &output,
            &[output.stdout.as_slice(), output.stderr.as_slice()].concat(),
        )?;
        Ok(replaced)
    }

    /// The program file at `exe` now; `None` if none is there.
    #[must_use]
    pub fn program_file(&self) -> Option<ProgramFile> {
        let file = fs::metadata(&self.exe).ok()?;
        Some(ProgramFile {
            written: file.modified().ok()?,
            length: file.len(),
        })
    }

    /// Takes the lock on the folder installed into, which the system lets go
    /// of if this process dies, calling `waiting` if another install has it.
    ///
    /// `None` on a file system without locks, as some network ones are, or
    /// if the folder can't be opened: two installs then run at once, as one
    /// does beside a script run by hand, which takes no lock. The scripts
    /// write each to names of their own, so whichever ends last stands.
    fn lock(&self, waiting: impl FnOnce()) -> Option<File> {
        let file = lock_file(&self.dir.1).ok()?;
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(TryLockError::WouldBlock) => waiting(),
            Err(TryLockError::Error(_)) => return None,
        }
        loop {
            match file.lock() {
                Ok(()) => return Some(file),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }
}

/// What installs into `dir` lock: the folder itself.
#[cfg(unix)]
fn lock_file(dir: &Path) -> io::Result<File> {
    File::open(dir)
}

/// What installs into `dir` lock: an empty file in it that stays there, as
/// Windows locks no folder.
#[cfg(windows)]
fn lock_file(dir: &Path) -> io::Result<File> {
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("rho-ui.exe.lock"))
}

/// Checks for a release newer than `current`, this rho-ui's version, now and
/// every [`CHECK_EVERY`] after, waiting with `sleep`, until dropped. Each
/// check starts with `starts`, which names the releases it looks at, and
/// hands `checked` those and what it found. One that failed, as when GitHub
/// is out of reach, has said why on stderr. To check sooner, drop it while
/// it waits and watch anew.
pub async fn watch<S: Future<Output = ()>>(
    current: &str,
    starts: impl Fn() -> ReleaseChannel,
    sleep: impl Fn(Duration) -> S,
    mut checked: impl FnMut(ReleaseChannel, Result<Option<NewerRelease>, DaemonError>),
) {
    loop {
        let channel = starts();
        let found = match newest(channel).await.and_then(|newest| {
            let newer = newest > version_of(current)?;
            Ok(newer.then_some(newest))
        }) {
            Ok(Some(version)) => Ok(Some(with_needs(&version).await)),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        };
        let failed = match &found {
            Ok(newer) => newer
                .as_ref()
                .and_then(|newer| newer.needs_rho.as_ref().err()),
            Err(error) => Some(error),
        };
        if let Some(error) = failed {
            platform::say(format_args!("rho-ui: {error}"));
        }
        checked(channel, found);
        sleep(CHECK_EVERY).await;
    }
}

/// The release that switching rho-ui, `current` on disk, to the releases of
/// `channel` installs: back on Stable, an older one than a beta. `None` if
/// that one, or a newer one that isn't a beta, is there already.
///
/// # Errors
///
/// As [`watch`]'s checks.
pub async fn switch_to(
    current: &str,
    channel: ReleaseChannel,
) -> Result<Option<NewerRelease>, DaemonError> {
    let newest = newest(channel).await?;
    Ok(if switches(&version_of(current)?, &newest, channel) {
        Some(with_needs(&newest).await)
    } else {
        None
    })
}

/// Whether a switch to `channel` takes rho-ui from `current` to `newest`.
#[must_use]
pub fn switches(
    current: &semver::Version,
    newest: &semver::Version,
    channel: ReleaseChannel,
) -> bool {
    let leaves_beta = channel == ReleaseChannel::Stable && !current.pre.is_empty();
    newest > current || (leaves_beta && newest != current)
}

/// Whether an update of rho-ui from `from` to `to` ends the beta: the stable
/// release it led to is installed, and the betas of the next version are
/// another choice.
#[must_use]
pub fn ends_beta(from: &str, to: &str) -> bool {
    let is_beta = |version| semver::Version::parse(version).map(|version| !version.pre.is_empty());
    matches!((is_beta(from), is_beta(to)), (Ok(true), Ok(false)))
}

/// `version`, this rho-ui's, read.
fn version_of(version: &str) -> Result<semver::Version, DaemonError> {
    semver::Version::parse(version)
        .map_err(|error| DaemonError::Unreachable(format!("version {version}: {error}")))
}

/// Release `version` with the Rho it needs.
async fn with_needs(version: &semver::Version) -> NewerRelease {
    let version = version.to_string();
    let needs_rho = rho_needed(&version).await;
    NewerRelease { version, needs_rho }
}

/// The newest release of `channel`. Runs `curl`, which Linux, macOS and
/// Windows 10 and later have.
///
/// # Errors
///
/// Fails if `curl` can't run or reach GitHub, or GitHub names no release.
async fn newest(channel: ReleaseChannel) -> Result<semver::Version, DaemonError> {
    on_own_thread(move || {
        let mut curl = platform::background_command("curl");
        curl.args(["-fsS", "--max-time", FETCH_LIMIT_SECS]);
        let read = if channel == ReleaseChannel::Beta {
            curl.arg(RELEASES);
            newest_listed
        } else {
            let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
            curl.args(["-o", null, "-w", "%{redirect_url}", LATEST]);
            named
        };
        let output = output(&mut curl)?;
        succeeded(&output, &output.stderr)?;
        read(&String::from_utf8_lossy(&output.stdout))
            .map_err(|why| DaemonError::Unreachable(format!("Rho UI's update check failed: {why}")))
    })
    .await?
}

/// The newest version among `releases`, GitHub's list. Drafts aren't out.
fn newest_listed(releases: &str) -> Result<semver::Version, String> {
    #[derive(Deserialize)]
    struct Listed {
        tag_name: String,
        #[serde(default)]
        draft: bool,
    }
    let releases: Vec<Listed> =
        serde_json::from_str(releases).map_err(|error| format!("GitHub's releases: {error}"))?;
    releases
        .iter()
        .filter(|release| !release.draft)
        .filter_map(|release| semver::Version::parse(release.tag_name.strip_prefix('v')?).ok())
        .max()
        .ok_or_else(|| "GitHub listed no release".to_owned())
}

/// The version `redirect`, where GitHub sends [`LATEST`], names.
pub(crate) fn named(redirect: &str) -> Result<semver::Version, String> {
    let (_, tag) = redirect
        .trim()
        .rsplit_once("/tag/v")
        .ok_or_else(|| format!("GitHub sent no release, but {redirect:?}"))?;
    semver::Version::parse(tag).map_err(|error| format!("release v{tag}: {error}"))
}

/// Which Rho release `version` needs, from the `needs-rho` file at its tag:
/// the Rho whose `rho-protocol` it was built against, so the oldest that
/// takes every request it makes. `None` for a release from before the file.
/// Runs `curl`, as [`newest`] does.
///
/// # Errors
///
/// Fails if `curl` can't run or reach GitHub, or the file names no version.
async fn rho_needed(version: &str) -> Result<Option<semver::Version>, DaemonError> {
    let url = at_tag(version, "needs-rho");
    on_own_thread(move || {
        let output = output(platform::background_command("curl").args([
            "-sS",
            "--max-time",
            FETCH_LIMIT_SECS,
            "-w",
            "\n%{http_code}",
            &url,
        ]))?;
        succeeded(&output, &output.stderr)?;
        needed(&String::from_utf8_lossy(&output.stdout)).map_err(|why| {
            DaemonError::Unreachable(format!("couldn't tell the Rho version Rho UI needs: {why}"))
        })
    })
    .await?
}

/// The version what `curl` printed names: the file, then the HTTP status on
/// a line of its own. GitHub answers 404 for a tag without the file.
fn needed(printed: &str) -> Result<Option<semver::Version>, String> {
    let (file, status) = printed
        .trim_end()
        .rsplit_once('\n')
        .unwrap_or(("", printed.trim()));
    match status {
        "404" => Ok(None),
        "200" => semver::Version::parse(file.trim())
            .map(Some)
            .map_err(|error| format!("{:?}: {error}", file.trim())),
        status => Err(format!("GitHub answered {status}")),
    }
}

/// Installs release `version` over `installation` with the release's
/// install script: `install.sh` with `sh` on Linux and macOS,
/// `install.ps1` with `powershell` on Windows. The script checks it
/// against the release's `SHA256SUMS`, and that it runs, before it
/// replaces anything. The running rho-ui keeps running the old program
/// until it restarts. One install runs at a time in a folder: a second
/// waits for the first, and if that one replaced the program, is done too.
/// The first goes on until its [`Replaced`] is accepted or dropped.
///
/// # Errors
///
/// Fails, with what the script printed, if it fails or can't run.
pub async fn install_release(
    version: &str,
    installation: &Installation,
) -> Result<Replaced, DaemonError> {
    let script = at_tag(
        version,
        if cfg!(windows) {
            "scripts/install.ps1"
        } else {
            "scripts/install.sh"
        },
    );
    let mut command = install_command(&script);
    let (setting, dir) = &installation.dir;
    command
        .env("RHO_UI_VERSION", format!("v{version}"))
        .env(setting, dir);
    let installation = installation.clone();
    on_own_thread(move || {
        installation.check_writable()?;
        installation.install_with(&mut command, || {
            platform::say(format_args!(
                "rho-ui: waiting for another install into {}",
                installation.dir.1.display()
            ));
        })
    })
    .await?
}

/// The command that runs the install script at `url`.
#[cfg(unix)]
fn install_command(url: &str) -> Command {
    let mut command = platform::background_command("sh");
    command
        .arg("-c")
        .arg(r#"script=$(curl -fsSL --max-time "$2" "$1") || exit; printf '%s\n' "$script" | sh"#)
        .arg("sh")
        .arg(url)
        .arg(FETCH_LIMIT_SECS);
    command
}

/// The command that runs the install script at `url`.
#[cfg(windows)]
fn install_command(url: &str) -> Command {
    let mut command = platform::background_command("powershell");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
        ])
        .arg(format!("irm -TimeoutSec {FETCH_LIMIT_SECS} {url} | iex"));
    command
}

/// Starts `installation`'s program with `args` once this process has
/// exited, in this one's folder and environment, so a restart from a
/// terminal reads its arguments as the first start did. The caller quits.
///
/// # Errors
///
/// Fails if `sh` can't start.
#[cfg(unix)]
pub fn relaunch(
    installation: &Installation,
    args: impl IntoIterator<Item = OsString>,
) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    platform::background_command("sh")
        .arg("-c")
        .arg(r#"while kill -0 "$0" 2>/dev/null; do sleep 0.1; done; exec "$@""#)
        .arg(std::process::id().to_string())
        .arg(&installation.exe)
        .args(args)
        // Its own process group, so nothing that ends this one's ends it.
        .process_group(0)
        .spawn()
        .map(drop)
}

#[cfg(test)]
#[path = "release_install_tests.rs"]
mod install_tests;

#[cfg(test)]
mod tests {
    use rho_protocol::ReleaseChannel;

    use super::{named, needed, newest_listed, switches};

    /// A release names the Rho it needs, one from before the file names
    /// none, and anything else GitHub answers is an error.
    #[test]
    fn a_release_says_which_rho_it_needs() {
        assert_eq!(
            needed("3.8.0\n\n200"),
            Ok(Some(semver::Version::new(3, 8, 0)))
        );
        assert_eq!(needed("404: Not Found\n404"), Ok(None));
        assert!(needed("three\n200").is_err());
        assert!(needed("\n500").is_err());
    }

    /// The beta's newest is the highest version listed, whatever its place,
    /// and no draft: never an older one than 0.43.0 once that is out.
    #[test]
    fn the_beta_follows_the_highest_version_listed() {
        let list = |releases: &[(&str, bool)]| {
            let releases: Vec<_> = releases
                .iter()
                .map(|(tag, draft)| serde_json::json!({ "tag_name": tag, "draft": draft }))
                .collect();
            newest_listed(&serde_json::json!(releases).to_string()).map(|found| found.to_string())
        };
        let betas = [
            ("v0.42.1", false),
            ("v0.43.0-beta.2", false),
            ("v0.43.0-beta.10", false),
            ("v0.44.0", true),
            ("nightly", false),
        ];
        assert_eq!(list(&betas).as_deref(), Ok("0.43.0-beta.10"));
        let out = [betas.as_slice(), &[("v0.43.0", false)]].concat();
        assert_eq!(list(&out).as_deref(), Ok("0.43.0"));
        assert!(list(&[]).is_err());
        assert!(newest_listed("rate limited").is_err());
    }

    /// Only a switch back from a beta installs an older version. Versions
    /// compare as versions, not strings, and a build newer than the latest
    /// release, as one from main is, stays.
    #[test]
    fn only_leaving_the_beta_installs_an_older_release() {
        use ReleaseChannel::{Beta, Stable};
        let cases = [
            ("0.42.0", "0.43.0-beta.1", Beta, true),
            ("0.43.0-beta.1", "0.43.0-beta.1", Beta, false),
            ("0.43.0-beta.2", "0.42.1", Beta, false),
            ("0.43.0-beta.2", "0.43.0", Beta, true),
            ("0.43.0-beta.2", "0.42.0", Stable, true),
            ("0.42.9", "0.42.10", Stable, true),
            ("0.42.0", "0.42.0", Stable, false),
            ("0.43.0", "0.42.0", Stable, false),
        ];
        for (current, newest, channel, installs) in cases {
            let version = |version| semver::Version::parse(version).expect("a version");
            assert_eq!(
                switches(&version(current), &version(newest), channel),
                installs,
                "{current} to {newest}, {channel:?}"
            );
        }
        assert!(named("").is_err(), "no redirect names no release");
    }

    /// The beta ends with the stable release it led to, not with the next
    /// beta, nor for someone on Stable who waits for the first one.
    #[test]
    fn only_an_update_from_a_beta_to_stable_ends_the_beta() {
        let cases = [
            ("0.43.0-beta.2", "0.43.0", true),
            ("0.43.0-beta.2", "0.43.0-beta.3", false),
            ("0.42.0", "0.42.1", false),
            ("0.42.0", "0.43.0-beta.1", false),
        ];
        for (from, to, ends) in cases {
            assert_eq!(super::ends_beta(from, to), ends, "{from} to {to}");
        }
    }

    /// An update installs where the scripts put the running program, and
    /// only over a program laid out as they lay it out: any other would get
    /// the release beside it, and the offer again after the restart.
    #[cfg(unix)]
    #[test]
    fn an_update_installs_over_the_scripts_layout_only() {
        use super::{Installation, Layout};
        use std::path::Path;

        let cases = [
            (
                "/home/u/.local/bin/rho-ui",
                Layout::Bin,
                Some(("RHO_UI_INSTALL_DIR", "/home/u/.local/bin")),
            ),
            ("/home/u/bin/rho-ui-0.1.1", Layout::Bin, None),
            (
                "/Applications/Rho.app/Contents/MacOS/rho-ui",
                Layout::App,
                Some(("RHO_UI_APP_DIR", "/Applications")),
            ),
            (
                "/Applications/Rho 2.app/Contents/MacOS/rho-ui",
                Layout::App,
                None,
            ),
            ("/Users/u/.local/bin/rho-ui", Layout::App, None),
        ];
        for (exe, layout, dir) in cases {
            let found = Installation::laid_out(Path::new(exe), layout);
            let dir = dir.map(|(setting, dir)| (setting, Path::new(dir).to_path_buf()));
            assert_eq!(found.map(|found| found.dir), dir, "{exe}");
        }
    }
}
