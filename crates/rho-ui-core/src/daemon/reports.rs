//! A session's reports, as its daemon reads them between turns: what fills
//! its context window, its hooks, its compactions, and the provider-native
//! context its model can't be sent (`rho/session/report`). Reading one
//! changes nothing; [`Daemon::reload_hooks`] loads the session's hooks
//! files again (`rho/session/hooks/reload`).

use rho_protocol::methods::{
    self, HooksReloadOutcome, SessionCompactionReport, SessionContextReport,
    SessionHooksReloadParams, SessionHooksReport, SessionProviderContextReport, SessionReport,
    SessionReportData, SessionReportParams,
};
use rho_protocol::{ClientError, ErrorCode};

use super::{Daemon, DaemonError, SessionId};

/// Why a report, or a reload of the session's hooks, got no answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReportError {
    /// A turn, or another job, is writing the session (`SessionBusy`): the
    /// daemon reads reports between turns only. Ask again once it ends.
    #[error("the session is busy")]
    Busy,
    /// The daemon has not loaded the session (`SessionNotLoaded`), as for
    /// one no client follows.
    #[error("the daemon has not loaded the session")]
    NotLoaded,
    /// The daemon is from before typed reports (`MethodNotFound`): it
    /// serves none until its rho is updated. For the hooks report and a
    /// hooks reload, from before rho 3.8.
    #[error("this machine's rho is too old to serve it")]
    Unserved,
    /// Any other failure: an unknown session, an answer of another report
    /// than asked, or the connection is gone.
    #[error(transparent)]
    Daemon(#[from] DaemonError),
}

/// One of the reports [`Daemon::session_report`] reads, by its type.
/// Sealed: rho-protocol defines the reports.
pub trait Report: Sized + private::Sealed {
    /// Which report to ask for.
    const KIND: SessionReport;

    /// The first rho, as major and minor, whose answer changes nothing:
    /// [`Daemon::session_report`] doesn't ask an older one.
    const READ_ONLY_SINCE: (u64, u64) = (0, 0);

    /// The report in `data`, if `data` is this kind.
    fn from_data(data: SessionReportData) -> Option<Self>;
}

mod private {
    pub trait Sealed {}
    impl Sealed for super::SessionContextReport {}
    impl Sealed for super::SessionHooksReport {}
    impl Sealed for super::SessionCompactionReport {}
    impl Sealed for super::SessionProviderContextReport {}
}

impl Report for SessionContextReport {
    const KIND: SessionReport = SessionReport::Context;

    fn from_data(data: SessionReportData) -> Option<Self> {
        match data {
            SessionReportData::Context(report) => Some(report),
            _ => None,
        }
    }
}

impl Report for SessionHooksReport {
    const KIND: SessionReport = SessionReport::Hooks;
    /// An older rho reloads the session's hooks to answer it, which would
    /// apply an edit to its files at every read.
    const READ_ONLY_SINCE: (u64, u64) = (3, 8);

    fn from_data(data: SessionReportData) -> Option<Self> {
        match data {
            SessionReportData::Hooks(report) => Some(report),
            _ => None,
        }
    }
}

impl Report for SessionCompactionReport {
    const KIND: SessionReport = SessionReport::Compaction;

    fn from_data(data: SessionReportData) -> Option<Self> {
        match data {
            SessionReportData::Compaction(report) => Some(*report),
            _ => None,
        }
    }
}

impl Report for SessionProviderContextReport {
    const KIND: SessionReport = SessionReport::ProviderContext;

    fn from_data(data: SessionReportData) -> Option<Self> {
        match data {
            SessionReportData::ProviderContext(report) => Some(report),
            _ => None,
        }
    }
}

/// Whether rho `version` is `since`, as major and minor, or newer. A
/// version that doesn't parse, as from a build of rho's own, is taken as
/// new.
fn at_least(version: &str, since: (u64, u64)) -> bool {
    semver::Version::parse(version).map_or(true, |version| (version.major, version.minor) >= since)
}

/// Reads the refusals that mean something here from the error code, before
/// [`DaemonError`] folds every refusal into one.
fn refusal(error: ClientError) -> ReportError {
    match error.error_code() {
        Some(ErrorCode::SessionBusy) => ReportError::Busy,
        Some(ErrorCode::SessionNotLoaded) => ReportError::NotLoaded,
        Some(ErrorCode::MethodNotFound) => ReportError::Unserved,
        _ => ReportError::Daemon(error.into()),
    }
}

impl Daemon {
    /// `session`'s report `R`, as the daemon reads it now, between turns.
    ///
    /// # Errors
    ///
    /// [`ReportError::Busy`] while a turn runs, [`ReportError::NotLoaded`]
    /// for a session the daemon has not loaded, [`ReportError::Unserved`]
    /// from a daemon from before typed reports or [`Report::READ_ONLY_SINCE`],
    /// and [`ReportError::Daemon`] for an unknown session or if the
    /// connection is gone.
    pub async fn session_report<R: Report>(&self, session: &SessionId) -> Result<R, ReportError> {
        if !at_least(self.info().version(), R::READ_ONLY_SINCE) {
            return Err(ReportError::Unserved);
        }
        let params = SessionReportParams::new(session.to_wire(), R::KIND);
        let response = self
            .client
            .request::<methods::SessionReportRead>(&params)
            .await
            .map_err(refusal)?;
        R::from_data(response.report).ok_or_else(|| {
            DaemonError::Refused(format!(
                "the daemon answered another report than {:?}",
                R::KIND
            ))
            .into()
        })
    }

    /// Loads `session`'s hooks from their files again, between its turns,
    /// as rho's TUI does for `/hooks`. The answer says whether the session
    /// now runs what its files define, or why rho kept the hooks it ran:
    /// a file that doesn't load, or a kind of hook the session started
    /// without.
    ///
    /// # Errors
    ///
    /// As [`Self::session_report`]: [`ReportError::Busy`] while a turn
    /// runs, [`ReportError::NotLoaded`], [`ReportError::Unserved`] from a
    /// rho older than 3.8, and [`ReportError::Daemon`] otherwise.
    pub async fn reload_hooks(
        &self,
        session: &SessionId,
    ) -> Result<HooksReloadOutcome, ReportError> {
        let params = SessionHooksReloadParams::new(session.to_wire());
        let response = self
            .client
            .request::<methods::SessionHooksReload>(&params)
            .await
            .map_err(refusal)?;
        Ok(response.outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::at_least;

    /// A report is asked of the rho it names and newer only, by major and
    /// minor; a version that doesn't parse is taken as new.
    #[test]
    fn a_report_is_asked_of_a_new_enough_rho() {
        for (version, asked) in [
            ("3.7.9", false),
            ("2.12.0", false),
            ("3.8.0", true),
            ("3.8.0-rc.1", true),
            ("3.10.0", true),
            ("4.0.0", true),
            ("dev", true),
        ] {
            assert_eq!(at_least(version, (3, 8)), asked, "{version}");
        }
    }
}
