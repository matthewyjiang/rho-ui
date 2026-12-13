//! A monitor belongs to a daemon activation, not a provider sign-in.

use rho_protocol::{
    methods::LimitsRead, LimitsFailure, LimitsReadParams, LimitsSample, LimitsScope, LimitsSection,
    LimitsSectionId,
};

use super::{Daemon, DaemonError};

/// A `CLIProxyAPI` quota reading and, when available, the right to request
/// a new reading on the connection that supplied it. The daemon checks
/// access again on each request.
pub struct ProxyQuota {
    daemon: Daemon,
    refresh: Option<LimitsSectionId>,
    /// Last reading, absent before the first refresh. May be incomplete.
    pub sample: Option<LimitsSample>,
    /// Why the most recent update failed, even when a reading remains.
    pub failure: Option<LimitsFailure>,
}

impl std::fmt::Debug for ProxyQuota {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyQuota")
            .field("refreshable", &self.can_refresh())
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

impl ProxyQuota {
    /// Whether to offer a refresh action for this monitor.
    pub fn can_refresh(&self) -> bool {
        self.refresh.is_some()
    }

    /// Ask only on an explicit user request. A missing result means this
    /// monitor is no longer available; discard the previous reading.
    ///
    /// # Errors
    /// Fails if refresh is unsupported or the request failed.
    pub async fn refresh(&self) -> Result<Option<Self>, DaemonError> {
        let id = self
            .refresh
            .as_ref()
            .ok_or_else(|| DaemonError::Refused("Quota refresh is unavailable".into()))?;
        self.daemon.proxy_quota(Some(id)).await
    }
}

impl Daemon {
    /// The `CLIProxyAPI` monitor visible to this client, without probing any
    /// provider. Doesn't depend on a model list or pass an environment.
    ///
    /// # Errors
    /// Fails if the daemon doesn't support limits or the request failed.
    pub async fn cliproxyapi_limits(&self) -> Result<Option<ProxyQuota>, DaemonError> {
        self.proxy_quota(None).await
    }

    async fn proxy_quota(
        &self,
        refresh: Option<&LimitsSectionId>,
    ) -> Result<Option<ProxyQuota>, DaemonError> {
        let params = match refresh {
            None => LimitsReadParams::snapshot(LimitsScope::Stored),
            Some(id) => LimitsReadParams::refresh(LimitsScope::Stored, id.clone()),
        };
        let answer = self.client.request::<LimitsRead>(&params).await?;
        let mut monitors = answer.sections.into_iter().filter(is_monitor);
        let Some(row) = monitors.next() else {
            return Ok(None);
        };
        if monitors.next().is_some() || refresh.is_some_and(|id| id != &row.id) {
            return Ok(None);
        }
        Ok(Some(ProxyQuota {
            daemon: self.clone(),
            refresh: row.refreshable.then_some(row.id),
            sample: row.sample,
            failure: row.failure,
        }))
    }
}

// Rho 3.22's monitor section ID is the prefix and a SHA-256 digest.
// A section's display name is not a source identifier.
fn is_monitor(row: &LimitsSection) -> bool {
    let id = row.id.as_str();
    if id == "monitor-unavailable" {
        return !row.refreshable
            && row.sample.is_none()
            && row.failure == Some(LimitsFailure::Unavailable);
    }
    id.strip_prefix("cliproxyapi:").is_some_and(|hash| {
        hash.len() == 64 && hash.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A similarly named source must not get a refresh or be mistaken for
    /// the marker that reports a broken monitor activation.
    #[test]
    fn only_daemon_monitor_ids_are_eligible() {
        let mut section = LimitsSection::new(
            LimitsSectionId::new("monitor-unavailable".into()),
            "CLIProxyAPI (daemon)".into(),
        );
        section.failure = Some(LimitsFailure::RateLimited);
        assert!(!is_monitor(&section));
        section.failure = Some(LimitsFailure::Unavailable);
        assert!(is_monitor(&section));
        section.refreshable = true;
        assert!(!is_monitor(&section));
        for invalid in ["A".repeat(64), "aF".repeat(32), "a".repeat(63)] {
            section.id = LimitsSectionId::new(format!("cliproxyapi:{invalid}"));
            assert!(!is_monitor(&section));
        }
    }
}
