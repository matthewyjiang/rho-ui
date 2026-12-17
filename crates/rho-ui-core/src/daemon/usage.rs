//! History reads return only this daemon's recorded aggregates. Validate the
//! entire response before making any part of it available for combination.

use super::Daemon;
use crate::usage::{Range, Report, UsageError};
use rho_protocol::{methods::UsageHistoryRead, ErrorCode, UsageHistoryReadParams};

impl Daemon {
    /// A snapshot of this connected home. Does not refresh providers.
    ///
    /// # Errors
    /// Returns a display-safe failure for unavailable, denied or invalid reads.
    pub async fn usage_history(&self, range: Range) -> Result<Report, UsageError> {
        let params = UsageHistoryReadParams::new(range.period());
        let response = self
            .client
            .request::<UsageHistoryRead>(&params)
            .await
            .map_err(|error| match error.error_code() {
                Some(ErrorCode::MethodNotFound) => UsageError::Unsupported,
                Some(
                    ErrorCode::CapabilityRequired
                    | ErrorCode::LocalOnly
                    | ErrorCode::NotForLinkedMachines,
                ) => UsageError::Denied,
                _ => UsageError::Unavailable,
            })?;
        Report::validated(range, response).ok_or(UsageError::Unavailable)
    }
}
