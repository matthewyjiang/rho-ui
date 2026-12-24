//! The guest pack: the page a guest link opens, which the daemon of the
//! machine running the session serves from `guest` in its rho home. rho
//! only reads it, so rho-ui downloads it there from its own releases, when
//! a person opens Share ([`Daemon::prepare_guest`]): with `install.sh` on a
//! machine it reaches through a [`crate::Link`], and with `here.rs` on this
//! one. A bridge runs no scripts, so there a person runs `install.sh`, or
//! `install.ps1` on Windows, which the docs site serves (`docs/public/`).
//!
//! Only a connection that may run scripts gets this far: this machine's
//! own, ssh, or a page of `rho-ui serve` with its token. A guest's page
//! has no [`Daemon`].

#[cfg(local)]
mod here;

use std::path::Path;

#[cfg(local)]
use crate::rho_install::on_own_thread;
use crate::{Daemon, DaemonError, GuestStatusResponse, Host, HostError, HostFile, Link};

/// The pack's name, in a release and in `guest`, as rho reads it.
#[cfg(local)]
const PACK: &str = "rho-ui-guest-v1.zip";
/// The file beside the pack that names the release rho-ui took it from.
const RECORD: &str = "rho-ui-guest-v1.release";
const INSTALL: &str = include_str!("guest_pack/install.sh");
/// Printed before how [`INSTALL`] went, after what a login file printed.
const OUTCOME: &str = "\nrho-ui-guest-pack\n";

/// How long connecting to GitHub may take, in seconds, as reaching an ssh
/// host may: it took under 0.1 s here. An old pack waits this out on a
/// machine cut off from the internet.
const CONNECT_SECS: &str = "15";
/// How long a download may stand still, in seconds: a tripwire. GitHub
/// sent the first byte within 0.3 s and the pack's 24 MB in 0.6 s here.
/// One that moves at all has no limit. `install.sh` and `install.ps1` repeat
/// both for a person who runs them.
const STALL_SECS: &str = "60";

/// Which releases a build of rho-ui takes the guest pack from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuestPackSource {
    /// A release build: the pack of its own release, in place of an older
    /// one, or of one with no record, as installed by hand.
    Release(semver::Version),
    /// A build from source: the newest release's, only where rho has no
    /// pack it can use.
    Newest,
}

/// Why sharing can't start.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GuestPackError {
    /// The daemon couldn't be asked.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
    /// rho-ui runs nothing on a machine it reaches over a bridge. Why the
    /// daemon can't share, which says where it looks for the pack.
    #[error("Rho UI can’t download the guest page to a machine it reaches through a bridge. {0}")]
    Bridge(String),
    /// There is no `curl` there.
    #[error(
        "Downloading the guest page needs curl, which the machine running this session lacks."
    )]
    NoCurl,
    /// There is no program to check the download with there.
    #[error("Checking the guest page needs sha256sum or shasum, which the machine running this session lacks.")]
    NoHash,
    /// The release of this version has no pack, or lists none.
    #[error("Rho UI {0} has no guest page to download.")]
    Unreleased(String),
    /// The download failed; why, in curl's words.
    #[error("The machine running this session couldn’t download the guest page from GitHub: {0}")]
    Download(String),
    /// The connection to the machine went, or couldn't run the script, so
    /// how the download ended isn't known.
    #[error("Couldn’t finish downloading the guest page: {0}")]
    Interrupted(#[source] DaemonError),
    /// The download isn't what the release lists.
    #[error("The downloaded guest page doesn’t match its checksum, so it wasn’t installed.")]
    Mismatch,
    /// The rho home couldn't take it; why, in the system's words.
    #[error("Couldn’t save the guest page on the machine running this session: {0}")]
    Folder(String),
    /// The daemon refuses the pack just installed; why, in its words.
    #[error("Rho can’t use the guest page that Rho UI downloaded: {0}")]
    Refused(String),
}

/// A machine rho-ui can install the pack on.
struct Place<'a> {
    host: &'a Host,
    via: Via<'a>,
}

/// What runs the install there.
enum Via<'a> {
    /// This process, on this machine.
    #[cfg(local)]
    Here,
    Link(&'a Link),
}

impl Daemon {
    /// The state of sharing, once the machine has a pack to share with:
    /// first downloads it there if it is missing, refused or, for
    /// `source`, too old, and calls `downloading` as that starts. An
    /// active link comes back at once. A pack the daemon accepts serves on
    /// if a newer one can't be had.
    ///
    /// # Errors
    ///
    /// Fails if the daemon can't be asked, or has no pack it can use after
    /// one try.
    pub async fn prepare_guest(
        &self,
        source: &GuestPackSource,
        downloading: impl FnOnce(),
    ) -> Result<GuestStatusResponse, GuestPackError> {
        let status = self.guest_status().await?;
        let Some(place) = self.guest_pack_place() else {
            return match (&status.active, &status.pack_error) {
                (None, Some(error)) => Err(GuestPackError::Bridge(error.clone())),
                _ => Ok(status),
            };
        };
        if !place.needs_pack(source, &status).await {
            return Ok(status);
        }
        downloading();
        // Share opened while it downloads takes how that went for its own.
        let failure = if let Some(mut failure) = self.guest_install.try_lock() {
            // One may have just ended.
            let status = self.guest_status().await?;
            if !place.needs_pack(source, &status).await {
                return Ok(status);
            }
            *failure = place.install(source).await.err();
            failure.clone()
        } else {
            self.guest_install.lock().await.clone()
        };
        let status = self.guest_status().await?;
        match (&status.active, &status.pack_error) {
            (None, Some(error)) => {
                Err(failure.unwrap_or_else(|| GuestPackError::Refused(error.clone())))
            }
            _ => Ok(status),
        }
    }

    fn guest_pack_place(&self) -> Option<Place<'_>> {
        let via = match self.link() {
            Some(link) => Via::Link(link),
            #[cfg(local)]
            None if self.is_direct() => Via::Here,
            None => return None,
        };
        let host = self.host()?;
        Some(Place { host, via })
    }
}

impl Place<'_> {
    /// Whether to download a pack before a link is made: the daemon has
    /// none it can use, or `source` replaces it. One whose record can't be
    /// read stays.
    async fn needs_pack(&self, source: &GuestPackSource, status: &GuestStatusResponse) -> bool {
        if status.active.is_some() {
            return false;
        }
        match source {
            _ if status.pack_error.is_some() => true,
            GuestPackSource::Newest => false,
            GuestPackSource::Release(own) => match read_record(self.host).await {
                Ok(record) => older(record.as_deref(), own),
                Err(_) => false,
            },
        }
    }

    async fn install(&self, source: &GuestPackSource) -> Result<(), GuestPackError> {
        // The daemon's own word: a script's environment may lack the
        // `RHO_HOME` it runs with.
        let info = self.host.info().await?;
        let home = info.rho_home.as_str();
        let version = match source {
            GuestPackSource::Release(own) => Some(own.to_string()),
            GuestPackSource::Newest => None,
        };
        match self.via {
            Via::Link(link) => {
                let version = version.as_deref().unwrap_or_default();
                let args = [home, version, CONNECT_SECS, STALL_SECS];
                let printed = link
                    .run_long_script(INSTALL, &args)
                    .await
                    .map_err(GuestPackError::Interrupted)?;
                outcome(&String::from_utf8_lossy(&printed))
            }
            #[cfg(local)]
            Via::Here => {
                let home = home.to_owned();
                on_own_thread(move || {
                    here::Releases::github().install(Path::new(&home), version.as_deref())
                })
                .await?
            }
        }
    }
}

impl From<HostError> for GuestPackError {
    fn from(error: HostError) -> Self {
        Self::Daemon(match error {
            HostError::Daemon(error) => error,
            other => DaemonError::Unreachable(other.to_string()),
        })
    }
}

/// The release the pack on `host`'s machine came from, as rho-ui noted.
async fn read_record(host: &Host) -> Result<Option<String>, HostError> {
    let info = host.info().await?;
    // The daemon joins the two: the home may be a `\\?\` path on Windows,
    // which takes no `/`. The longest version is far under this many bytes.
    let home = Path::new(info.rho_home.as_str());
    let read = host.read(home, &format!("guest/{RECORD}"), 256).await?;
    Ok(match read {
        HostFile::Bytes(bytes) => String::from_utf8(bytes).ok(),
        HostFile::TooLarge | HostFile::Gone => None,
    })
}

/// Whether the pack `record` tells of is older than release `own`'s; one
/// without a readable record is.
fn older(record: Option<&str>, own: &semver::Version) -> bool {
    record
        .and_then(|record| semver::Version::parse(record.trim()).ok())
        .is_none_or(|installed| installed < *own)
}

/// Reads how [`INSTALL`] says it went.
fn outcome(printed: &str) -> Result<(), GuestPackError> {
    let (kind, detail) = printed
        .rsplit_once(OUTCOME)
        .and_then(|(_, said)| said.split_once('\n'))
        .unwrap_or_default();
    let detail = detail.trim().to_owned();
    Err(match kind {
        "installed" => return Ok(()),
        "no-curl" => GuestPackError::NoCurl,
        "no-hash" => GuestPackError::NoHash,
        "unreleased" => GuestPackError::Unreleased(detail),
        "download" => GuestPackError::Download(detail),
        "mismatch" => GuestPackError::Mismatch,
        "folder" => GuestPackError::Folder(detail),
        _ => GuestPackError::Download("the download stopped without saying why".to_owned()),
    })
}

#[cfg(all(test, local))]
#[path = "guest_pack_tests.rs"]
mod tests;
