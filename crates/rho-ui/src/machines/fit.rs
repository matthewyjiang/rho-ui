//! How the Rho a machine's daemon runs fits this rho-ui, by its version:
//! the hello says only that it is another build, not which side is older.

use std::{cmp::Ordering, sync::LazyLock};

use rho_ui_core::DaemonInfo;
use semver::Version;

/// The Rho that released the `rho-protocol` this rho-ui is built with
/// (`needs-rho`, which `scripts/check-rho.py` checks before a release):
/// the oldest that takes every request rho-ui makes.
static NEEDED: LazyLock<Version> = LazyLock::new(|| {
    include_str!("../../../../needs-rho")
        .trim()
        .parse()
        .expect("needs-rho names a version")
});

/// The Rho this rho-ui needs.
pub(crate) fn needed() -> &'static Version {
    &NEEDED
}

/// Whether Rho `version` is as new as this rho-ui needs, and of the same
/// major. Not one whose version can't be read.
pub(crate) fn is_enough(version: &str) -> bool {
    Version::parse(version).is_ok_and(|version| {
        version.major == NEEDED.major && version.cmp_precedence(&NEEDED).is_ge()
    })
}

/// Whether a machine on Rho `current` gets one as new as this rho-ui needs
/// only by a switch to the beta, where `newest` is the newest of the
/// releases it follows. One before Rho 3.46 can't switch until it is updated.
pub(crate) fn needs_beta(current: &str, newest: &str) -> bool {
    let switches = Version::parse(current).is_ok_and(|current| current >= Version::new(3, 46, 0));
    switches && !NEEDED.pre.is_empty() && !is_enough(newest)
}

/// How a daemon's Rho fits this rho-ui.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fit {
    /// It is the same build, or a newer Rho of the same major, which serves
    /// all rho-ui asks: Rho's protocol only adds within a major. From Rho
    /// 3.16 to 3.30 no release changed an answer or an event so that an
    /// earlier client couldn't read it. Should one, the error there says to
    /// update rho-ui.
    Fits,
    /// Older than [`needed`]. rho-ui leaves out what it lacks, or says so
    /// there.
    Older,
    /// Of a newer major, which may have changed anything.
    NewerMajor,
    /// Another build of the version [`needed`], or of one that can't be
    /// read: one side is a development build, and nothing says which is
    /// older.
    Unordered,
}

impl Fit {
    pub(crate) fn of(info: &DaemonInfo) -> Self {
        match info.skew() {
            None => Self::Fits,
            Some(_) => Self::of_another_build(info.version(), needed()),
        }
    }

    /// Of another build, which says it is Rho `version`, for a rho-ui that
    /// needs `needed`. Compared by
    /// semver's precedence: a prerelease is older than its release and newer
    /// than the release before, and a build suffix (`+abc`) doesn't count.
    fn of_another_build(version: &str, needed: &Version) -> Self {
        let Ok(version) = Version::parse(version) else {
            return Self::Unordered;
        };
        match version.cmp_precedence(needed) {
            Ordering::Less => Self::Older,
            Ordering::Equal => Self::Unordered,
            Ordering::Greater if version.major == needed.major => Self::Fits,
            Ordering::Greater => Self::NewerMajor,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A beta of rho-ui asks for the switch where no release the machine
    /// follows is enough, and its Rho can switch.
    #[test]
    fn a_beta_is_needed_where_no_newest_release_is_enough() {
        let needed = needed().to_string();
        let of_a_beta = !NEEDED.pre.is_empty();
        for (current, newest, switch) in [
            ("3.46.0", "3.46.0", of_a_beta),
            ("3.46.0", "3.47.0", of_a_beta),
            ("3.45.0", "3.46.0", false),
            ("3.46.0", &*needed, false),
        ] {
            assert_eq!(needs_beta(current, newest), switch, "{current}, {newest}");
        }
    }

    /// Only a version that has an order and isn't behind passes without a
    /// word, whatever suffix it carries.
    #[test]
    fn another_build_is_ordered_by_its_version() {
        for (needed, version, fit) in [
            ("3.46.0", "3.46.1", Fit::Fits),
            ("3.46.0", "3.47.0", Fit::Fits),
            ("3.46.0", "3.47.0-rc.1", Fit::Fits),
            ("3.46.0", "4.0.0-beta.1", Fit::NewerMajor),
            ("3.46.0", "3.46.0-rc.1", Fit::Older),
            ("3.46.0", "2.99.0", Fit::Older),
            ("3.46.0", "3.46.0", Fit::Unordered),
            ("3.46.0", "3.46.0+abc", Fit::Unordered),
            ("3.46.0", "dev", Fit::Unordered),
            ("4.0.0-beta.1", "4.0.0-beta.2", Fit::Fits),
            ("4.0.0-beta.1", "4.0.0", Fit::Fits),
            ("4.0.0-beta.1", "3.46.0", Fit::Older),
        ] {
            let needed = Version::parse(needed).expect("a version");
            assert_eq!(
                Fit::of_another_build(version, &needed),
                fit,
                "Rho {version}, needing {needed}"
            );
        }
    }
}
