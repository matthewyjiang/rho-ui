//! A newer rho-ui on offer, and how installing it is going, as plain data:
//! `release.rs` finds and installs it, the app shows it.

use serde::{Deserialize, Serialize};

use crate::DaemonError;

/// A release newer than the running rho-ui, as a check finds it.
#[derive(Debug)]
pub struct NewerRelease {
    /// Its version, such as `0.1.2`.
    pub version: String,
    /// The Rho it needs, when it says (the `needs-rho` file at its tag), or
    /// why that couldn't be read.
    pub needs_rho: Result<Option<semver::Version>, DaemonError>,
}

/// A newer rho-ui, and how installing it is going.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppOffer {
    /// The release.
    pub latest: String,
    /// The Rho it needs, when it says.
    pub needs_rho: Option<semver::Version>,
    /// How installing it is going.
    pub state: OfferState,
}

/// How installing an [`AppOffer`] is going.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OfferState {
    /// It's out: install it.
    Available,
    /// It's installing.
    Installing,
    /// Installing it, or restarting `rho-ui serve` into it, failed: install
    /// it again.
    Failed {
        /// Why, in the script's words if it was the install.
        why: String,
        /// The shell command that puts the version that still runs back on
        /// disk, if what failed left another program there, or none.
        command: Option<String>,
    },
    /// It's installed: restart into it.
    Installed,
}

impl AppOffer {
    /// Puts what a check found in `offer`, and says whether it did. It
    /// replaces an offer to install, or one that failed to, but not one
    /// installing or installed. When only the Rho the release needs couldn't
    /// be read, the offer keeps what it knew of that, if it is of the same
    /// release. So does one that says why installing that release failed.
    /// One of a later release starts anew, without the command that puts the
    /// old version back.
    pub fn check_found(offer: &mut Option<Self>, newer: Option<NewerRelease>) -> bool {
        if offer.as_ref().is_some_and(|offer| !offer.installable()) {
            return false;
        }
        let before = offer.take();
        *offer = newer.map(|newer| {
            let before = before.filter(|before| before.latest == newer.version);
            let (known, state) = before.map_or((None, OfferState::Available), |before| {
                (before.needs_rho, before.state)
            });
            Self {
                needs_rho: newer.needs_rho.unwrap_or(known),
                latest: newer.version,
                state,
            }
        });
        true
    }

    /// Whether it can be installed now: it's out, or installing it failed.
    #[must_use]
    pub fn installable(&self) -> bool {
        matches!(
            self.state,
            OfferState::Available | OfferState::Failed { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{AppOffer, NewerRelease, OfferState};
    use crate::DaemonError;

    /// The hourly check never takes away an install under way or done, and
    /// a Rho it couldn't read stays known for the same release alone.
    #[test]
    fn a_check_replaces_only_what_isnt_installing() {
        let rho = |minor| semver::Version::new(3, minor, 0);
        let offer = |latest: &str, needs_rho, state| AppOffer {
            latest: latest.to_owned(),
            needs_rho,
            state,
        };
        let newer = |version: &str, needs_rho| {
            Some(NewerRelease {
                version: version.to_owned(),
                needs_rho,
            })
        };
        let failed = OfferState::Failed {
            why: "why".into(),
            command: None,
        };
        let available = |latest, needs| Some(offer(latest, needs, OfferState::Available));

        let installing = Some(offer("0.2.0", None, OfferState::Installing));
        let installed = Some(offer("0.2.0", None, OfferState::Installed));
        let cases = [
            (
                None,
                newer("0.2.0", Ok(Some(rho(8)))),
                available("0.2.0", Some(rho(8))),
            ),
            (
                Some(offer("0.2.0", None, failed.clone())),
                newer("0.2.0", Ok(None)),
                Some(offer("0.2.0", None, failed.clone())),
            ),
            (
                Some(offer("0.2.0", Some(rho(8)), failed)),
                newer("0.3.0", Ok(None)),
                available("0.3.0", None),
            ),
            (available("0.2.0", None), None, None),
            (
                available("0.2.0", Some(rho(8))),
                newer("0.2.0", Err(DaemonError::Closed)),
                available("0.2.0", Some(rho(8))),
            ),
            (
                available("0.2.0", Some(rho(8))),
                newer("0.3.0", Err(DaemonError::Closed)),
                available("0.3.0", None),
            ),
            (installing.clone(), newer("0.3.0", Ok(None)), installing),
            (installed.clone(), newer("0.3.0", Ok(None)), installed),
        ];
        for (before, newer, after) in cases {
            let case = format!("{before:?} and {newer:?}");
            let mut offer = before;
            AppOffer::check_found(&mut offer, newer);
            assert_eq!(offer, after, "{case}");
        }
    }
}
