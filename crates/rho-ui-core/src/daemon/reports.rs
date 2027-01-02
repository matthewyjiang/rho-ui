//! A session's reports, as its daemon reads them between turns: what fills
//! its context window, its hooks, and its compactions
//! (`rho/session/report`). Reading one
//! changes nothing; [`Daemon::reload_hooks`] loads the session's hooks
//! files again (`rho/session/hooks/reload`).

use rho_protocol::methods::{
    self, HooksReloadOutcome, SessionCompactionReport, SessionContextReport,
    SessionHooksReloadParams, SessionHooksReport, SessionReport, SessionReportData,
    SessionReportParams,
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
    #[error("Rho has not loaded the session")]
    NotLoaded,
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

    /// The report in `data`, if `data` is this kind.
    fn from_data(data: SessionReportData) -> Option<Self>;
}

mod private {
    pub trait Sealed {}
    impl Sealed for super::SessionContextReport {}
    impl Sealed for super::SessionHooksReport {}
    impl Sealed for super::SessionCompactionReport {}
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

/// Reads the refusals that mean something here from the error code, before
/// [`DaemonError`] folds every refusal into one.
fn refusal(error: ClientError) -> ReportError {
    match error.error_code() {
        Some(ErrorCode::SessionBusy) => ReportError::Busy,
        Some(ErrorCode::SessionNotLoaded) => ReportError::NotLoaded,
        _ => ReportError::Daemon(error.into()),
    }
}

impl Daemon {
    /// `session`'s report `R`, as the daemon reads it now, between turns.
    ///
    /// # Errors
    ///
    /// [`ReportError::Busy`] while a turn runs, [`ReportError::NotLoaded`]
    /// for a session the daemon has not loaded, and [`ReportError::Daemon`] for an unknown session or if the
    /// connection is gone.
    pub async fn session_report<R: Report>(&self, session: &SessionId) -> Result<R, ReportError> {
        let params = SessionReportParams::new(session.to_wire(), R::KIND);
        let response = self
            .client
            .request::<methods::SessionReportRead>(&params)
            .await
            .map_err(refusal)?;
        R::from_data(response.report).ok_or_else(|| {
            DaemonError::Refused(format!("Rho answered another report than {:?}", R::KIND)).into()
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
    /// runs, [`ReportError::NotLoaded`], and [`ReportError::Daemon`]
    /// otherwise.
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
