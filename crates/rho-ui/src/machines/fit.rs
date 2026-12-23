//! How the Rho a machine's daemon runs fits this rho-ui, by its version:
//! the hello says only that it is another build, not which side is older.

use std::{cmp::Ordering, sync::LazyLock};

use rho_ui_core::DaemonInfo;
use semver::Version;

/// The Rho that released the `rho-protocol` this rho-ui is built with
/// (`needs-rho`, which a test in rho-ui-core's `release.rs` keeps in step):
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
            Some(_) => Self::of_another_build(info.version()),
        }
    }

    /// Of another build, which says it is Rho `version`. Compared by
    /// semver's precedence: a prerelease is older than its release and newer
    /// than the release before, and a build suffix (`+abc`) doesn't count.
    fn of_another_build(version: &str) -> Self {
        let Ok(version) = Version::parse(version) else {
            return Self::Unordered;
        };
        match version.cmp_precedence(&NEEDED) {
            Ordering::Less => Self::Older,
            Ordering::Equal => Self::Unordered,
            Ordering::Greater if version.major == NEEDED.major => Self::Fits,
            Ordering::Greater => Self::NewerMajor,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a version that has an order and isn't behind passes without a
    /// word, whatever suffix it carries.
    #[test]
    fn another_build_is_ordered_by_its_version() {
        let Version {
            major,
            minor,
            patch,
            ..
        } = *needed();
        for (version, fit) in [
            (format!("{major}.{minor}.{}", patch + 1), Fit::Fits),
            (format!("{major}.{}.0", minor + 1), Fit::Fits),
            (format!("{major}.{}.0-rc.1", minor + 1), Fit::Fits),
            (format!("{}.0.0", major + 1), Fit::NewerMajor),
            (format!("{major}.{minor}.{patch}-rc.1"), Fit::Older),
            (format!("{}.99.0", major - 1), Fit::Older),
            (format!("{major}.{minor}.{patch}"), Fit::Unordered),
            (format!("{major}.{minor}.{patch}+abc"), Fit::Unordered),
            ("dev".to_owned(), Fit::Unordered),
        ] {
            assert_eq!(Fit::of_another_build(&version), fit, "Rho {version}");
        }
    }
}
