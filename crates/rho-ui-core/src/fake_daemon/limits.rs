//! Scripted answers, captured at request time so a test can hold an old reading.

use rho_protocol::{
    ErrorCode, LimitsReadParams, LimitsReadResponse, LimitsSection, LimitsSectionId, RpcError,
};

use super::FakeDaemon;

#[derive(Debug, Default)]
pub(super) struct Limits {
    refused: Option<LimitsSectionId>,
    pub(super) reads: Vec<LimitsReadParams>,
    pub(super) answer: Option<Vec<LimitsSection>>,
    refreshed: Option<Vec<LimitsSection>>,
}

impl FakeDaemon {
    /// Sets what subsequent limits calls will see. By default the daemon
    /// predates limits; an empty list removes access to all sections.
    pub fn answer_limits(&self, sections: Vec<LimitsSection>) {
        self.service.lock().limits.answer = Some(sections);
    }

    /// Answers each refresh with exactly `sections`, also ones no daemon
    /// should send. Unset, a refresh answers with the section it names.
    pub fn answer_refresh(&self, sections: Vec<LimitsSection>) {
        self.service.lock().limits.refreshed = Some(sections);
    }

    /// Fails each refresh of the section `id`.
    pub fn refuse_limit(&self, id: LimitsSectionId) {
        self.service.lock().limits.refused = Some(id);
    }

    /// All limits requests so far, including held ones.
    pub fn limits_reads(&self) -> Vec<LimitsReadParams> {
        self.service.lock().limits.reads.clone()
    }
}

impl Limits {
    pub(super) fn read(
        &mut self,
        params: LimitsReadParams,
    ) -> Result<LimitsReadResponse, RpcError> {
        let refresh = params.refresh.clone();
        self.reads.push(params);
        if refresh.is_some() && refresh == self.refused {
            return Err(RpcError::new(ErrorCode::InternalError, "refused"));
        }
        if let (Some(_), Some(sections)) = (&refresh, &self.refreshed) {
            return Ok(LimitsReadResponse::new(sections.clone()));
        }
        self.answer
            .clone()
            .map(|mut sections| {
                sections.retain(|row| refresh.as_ref().is_none_or(|id| *id == row.id));
                LimitsReadResponse::new(sections)
            })
            .ok_or_else(|| RpcError::new(ErrorCode::MethodNotFound, "no limits"))
    }
}
