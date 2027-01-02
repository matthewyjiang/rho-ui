//! The guest pack: the page a guest link opens, which the daemon of the
//! machine running the session serves from `guest` in its rho home. It
//! comes from rho-ui's releases when a person opens Share
//! ([`Daemon::prepare_guest`]): the daemon downloads it
//! (`rho/host/guest/install`), and rho-ui says when and which. A person can
//! install it by hand with `scripts/install-guest.sh` or
//! `install-guest.ps1`, which the docs site serves (`docs/public/`).
//!
//! Only a person who may share gets this far: at this machine, over ssh or
//! a bridge, or in a page of `rho-ui serve` with its token. A guest's page
//! has no [`Daemon`].

use std::path::Path;

use crate::{Daemon, DaemonError, GuestStatusResponse, Host, HostError, HostFile};

/// The file beside the pack that names the release it came from.
const RECORD: &str = "rho-ui-guest-v1.release";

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
    /// rho couldn't download the pack; why, in its words.
    #[error("{0}")]
    Rho(String),
    /// The connection to the machine went, so how the download ended isn't
    /// known.
    #[error("Couldn’t finish downloading the guest page: {0}")]
    Interrupted(#[source] DaemonError),
    /// The daemon refuses the pack just installed; why, in its words.
    #[error("Rho can’t use the guest page it downloaded: {0}")]
    Refused(String),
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
        if !self.needs_guest_pack(source, &status).await {
            return Ok(status);
        }
        downloading();
        // Share opened while it downloads takes how that went for its own.
        let failure = if let Some(mut failure) = self.guest_install.try_lock() {
            // One may have just ended.
            let status = self.guest_status().await?;
            if !self.needs_guest_pack(source, &status).await {
                return Ok(status);
            }
            *failure = self.install_from(source).await.err();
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

    /// Whether to download a pack before a link is made: the daemon has
    /// none it can use, or `source` replaces it. One whose record can't be
    /// read stays.
    async fn needs_guest_pack(
        &self,
        source: &GuestPackSource,
        status: &GuestStatusResponse,
    ) -> bool {
        if status.active.is_some() {
            return false;
        }
        match source {
            _ if status.pack_error.is_some() => true,
            GuestPackSource::Newest => false,
            GuestPackSource::Release(own) => read_record(self.host())
                .await
                .is_ok_and(|record| older(record.as_deref(), own)),
        }
    }

    async fn install_from(&self, source: &GuestPackSource) -> Result<(), GuestPackError> {
        let version = match source {
            GuestPackSource::Release(own) => Some(own.to_string()),
            GuestPackSource::Newest => None,
        };
        self.install_guest_pack(version)
            .await
            .map_err(|error| match error {
                // Its first line says why, for a person.
                DaemonError::Refused(why) => {
                    GuestPackError::Rho(why.lines().next().unwrap_or_default().to_owned())
                }
                // rho goes on with it if only the connection went.
                other => GuestPackError::Interrupted(other),
            })
    }
}

/// The release the pack on `host`'s machine came from, as noted beside it.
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

#[cfg(all(test, local))]
#[path = "guest_pack_tests.rs"]
mod tests;
