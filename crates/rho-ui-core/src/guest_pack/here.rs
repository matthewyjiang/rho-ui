//! Installing the guest pack on this machine: `install.sh`'s steps, for
//! every OS, so Windows runs what the tests on each OS do.

use std::{
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    process::Output,
    time::{Duration, SystemTime},
};

use sha2::{Digest as _, Sha256};

use super::{GuestPackError, CONNECT_SECS, PACK, RECORD, STALL_SECS};
use crate::platform;

/// How the folders a download works in start.
const STAGE: &str = ".rho-ui-";
/// How long a download's folder goes unwritten before it is one a killed
/// download left. curl gives up on one that stands still for a minute.
const LEFT_BEHIND: Duration = Duration::from_hours(1);

/// Where releases come from, and the program that fetches them.
#[derive(Clone, Debug)]
pub(super) struct Releases {
    pub(super) curl: PathBuf,
    pub(super) page: String,
    /// curl's `--proto`, which holds for redirects too.
    pub(super) protocol: &'static str,
    pub(super) stall_secs: &'static str,
}

impl Releases {
    pub(super) fn github() -> Self {
        Self {
            curl: "curl".into(),
            page: "https://github.com/matthewyjiang/rho-ui/releases".to_owned(),
            protocol: "=https",
            stall_secs: STALL_SECS,
        }
    }

    fn curl(&self, args: &[&str], to: &Path, url: &str) -> Result<Output, GuestPackError> {
        platform::background_command(&self.curl)
            .args(["-q", "-fsS", "--proto", self.protocol])
            .args(["--connect-timeout", CONNECT_SECS])
            .args(["--speed-limit", "1", "--speed-time", self.stall_secs])
            .args(args)
            .arg("-o")
            .arg(to)
            .arg(url)
            .output()
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => GuestPackError::NoCurl,
                _ => GuestPackError::Download(format!("couldn't run curl: {error}")),
            })
    }

    /// The newest release's version. Its page's address names it, so both
    /// files come from one tag, whatever is published meanwhile.
    fn latest(&self, stage: &Path) -> Result<String, GuestPackError> {
        let url = format!("{}/latest", self.page);
        let output = self.curl(&["-w", "%{redirect_url}"], &stage.join("latest"), &url)?;
        if !output.status.success() {
            return Err(download_failed(&output));
        }
        String::from_utf8_lossy(&output.stdout)
            .rsplit_once("/tag/v")
            .and_then(|(_, version)| semver::Version::parse(version).ok())
            .map(|version| version.to_string())
            .ok_or_else(|| GuestPackError::Download("GitHub named no release".to_owned()))
    }

    /// Downloads `file` of release `version` into `stage`.
    fn get(&self, version: &str, file: &str, stage: &Path) -> Result<PathBuf, GuestPackError> {
        let to = stage.join(file);
        let url = format!("{}/download/v{version}/{file}", self.page);
        let output = self.curl(&["-L", "-w", "%{http_code}"], &to, &url)?;
        if output.status.success() {
            Ok(to)
        } else if output.stdout == b"404" {
            Err(GuestPackError::Unreleased(version.to_owned()))
        } else {
            Err(download_failed(&output))
        }
    }

    /// Installs the pack of release `version`, or of the newest, into the
    /// rho home `home`. Blocks until it ends.
    pub(super) fn install(&self, home: &Path, version: Option<&str>) -> Result<(), GuestPackError> {
        let guest = home.join("guest");
        private_folder(&guest).map_err(|error| unsaved(&error))?;
        remove_left_behind(&guest);
        let stage = tempfile::Builder::new()
            .prefix(STAGE)
            .tempdir_in(&guest)
            .map_err(|error| unsaved(&error))?;
        let stage = stage.path();
        let version = match version {
            Some(version) => version.to_owned(),
            None => self.latest(stage)?,
        };
        let sums = self.get(&version, "SHA256SUMS", stage)?;
        let sums = fs::read_to_string(sums).map_err(|error| unsaved(&error))?;
        let sum = listed_sum(&sums).ok_or_else(|| GuestPackError::Unreleased(version.clone()))?;
        let pack = self.get(&version, PACK, stage)?;
        let mut got = String::new();
        for byte in Sha256::digest(fs::read(&pack).map_err(|error| unsaved(&error))?) {
            let _ = write!(got, "{byte:02x}");
        }
        if got != sum {
            return Err(GuestPackError::Mismatch);
        }
        let record = stage.join(RECORD);
        fs::write(&record, format!("{version}\n")).map_err(|error| unsaved(&error))?;
        // Without a record between the two, a stop there downloads the pack
        // again. Two releases installing in the same instant can swap
        // records: accepted, as either pack is a checked one.
        match fs::remove_file(guest.join(RECORD)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(unsaved(&error)),
            _ => {}
        }
        fs::rename(pack, guest.join(PACK)).map_err(|error| unsaved(&error))?;
        fs::rename(record, guest.join(RECORD)).map_err(|error| unsaved(&error))
    }
}

fn unsaved(error: &io::Error) -> GuestPackError {
    GuestPackError::Folder(error.to_string())
}

fn download_failed(curl: &Output) -> GuestPackError {
    GuestPackError::Download(String::from_utf8_lossy(&curl.stderr).trim().to_owned())
}

/// The pack's sum in a release's `SHA256SUMS`, if one line alone has it.
fn listed_sum(sums: &str) -> Option<&str> {
    let mut listed = sums.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let sum = words.next()?;
        (words.next() == Some(PACK)).then_some(sum)
    });
    listed.next().filter(|_| listed.next().is_none())
}

/// Makes `folder`, for the user alone on Unix; on Windows it takes the rho
/// home's access list.
fn private_folder(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)?;
    #[cfg(unix)]
    fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Removes the folders killed downloads left in `guest`. One that can't be
/// read or removed stays.
fn remove_left_behind(guest: &Path) {
    let Some(before) = SystemTime::now().checked_sub(LEFT_BEHIND) else {
        return;
    };
    for entry in fs::read_dir(guest).into_iter().flatten().flatten() {
        let folder = entry.path();
        if entry.file_name().to_string_lossy().starts_with(STAGE)
            && unwritten_since(&folder, before).unwrap_or(false)
        {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

fn unwritten_since(folder: &Path, time: SystemTime) -> io::Result<bool> {
    if folder.symlink_metadata()?.modified()? >= time {
        return Ok(false);
    }
    for file in fs::read_dir(folder)? {
        if file?.metadata()?.modified()? >= time {
            return Ok(false);
        }
    }
    Ok(true)
}
