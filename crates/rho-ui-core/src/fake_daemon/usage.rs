//! One typed snapshot per call, captured before any scripted delay.
use super::FakeDaemon;
use rho_protocol::{ErrorCode, RpcError, UsageHistoryReadResponse, UsagePeriod};

#[derive(Debug, Default)]
pub(super) struct History {
    reads: Vec<UsagePeriod>,
    answer: Option<Result<UsageHistoryReadResponse, RpcError>>,
}

impl History {
    pub(super) fn read(
        &mut self,
        period: UsagePeriod,
    ) -> Result<UsageHistoryReadResponse, RpcError> {
        self.reads.push(period);
        self.answer
            .clone()
            .unwrap_or_else(|| Err(RpcError::new(ErrorCode::MethodNotFound, "no history")))
    }
}
impl FakeDaemon {
    /// Subsequent history reads return this snapshot; `None` denies access.
    pub fn answer_usage(&self, snapshot: Option<UsageHistoryReadResponse>) {
        self.service.lock().usage.answer = Some(
            snapshot.ok_or_else(|| RpcError::new(ErrorCode::CapabilityRequired, "usage denied")),
        );
    }
    /// Periods requested, including held answers.
    pub fn usage_reads(&self) -> Vec<UsagePeriod> {
        self.service.lock().usage.reads.clone()
    }
}
