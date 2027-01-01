//! Machine quota. Neither a snapshot nor a refresh supplies an environment
//! or depends on whether a model picker has opened on this connection.

use std::collections::HashSet;

use rho_protocol::{
    methods::LimitsRead, ClientError, DaemonFeature, ErrorCode, LimitsFailure, LimitsReadParams,
    LimitsSample, LimitsScope, LimitsSection, LimitsSectionId,
};

use super::{Daemon, DaemonError};
use crate::Runtime;

/// Failure of the request itself, not a provider update failure. Discard
/// previous readings on all but [`Self::Unavailable`]: the access changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LimitsError {
    /// The daemon predates limits.
    #[error("Rho there does not support limits.")]
    Unsupported,
    /// This connection cannot read limits.
    #[error("Access to limits was denied.")]
    Denied,
    /// No usable answer for this request.
    #[error("Limits are unavailable.")]
    Unavailable,
}

impl From<ClientError> for LimitsError {
    fn from(error: ClientError) -> Self {
        match error.error_code() {
            Some(ErrorCode::MethodNotFound) => Self::Unsupported,
            Some(
                ErrorCode::CapabilityRequired
                | ErrorCode::LocalOnly
                | ErrorCode::NotForLinkedMachines,
            ) => Self::Denied,
            _ => Self::Unavailable,
        }
    }
}

/// One source in the daemon's display order, bound to its connection.
pub struct ProviderLimit {
    daemon: Daemon,
    section: LimitsSection,
    skipped_accounts: bool,
}

impl std::fmt::Debug for ProviderLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderLimit")
            .field("refreshable", &self.can_refresh())
            .field("failure", &self.failure())
            .finish_non_exhaustive()
    }
}

impl ProviderLimit {
    fn from_section(daemon: &Daemon, mut section: LimitsSection) -> Self {
        let monitor = is_monitor(&section);
        if monitor {
            "CLIProxyAPI".clone_into(&mut section.label);
        }
        let mut skipped_accounts = false;
        if let Some(sample) = &mut section.sample {
            if monitor {
                sample.windows.retain(|window| {
                    let skipped = window.label == "Monitor"
                        && window.note.as_deref().is_some_and(skipped_notice);
                    skipped_accounts |= skipped;
                    !skipped
                });
            }
            for window in &mut sample.windows {
                if !monitor {
                    window.proxy = None;
                }
                if window
                    .remaining_percent
                    .is_some_and(|p| !(0.0..=100.0).contains(&p))
                {
                    window.remaining_percent = None;
                    sample.partial = true;
                }
                window.note = window.note.take().and_then(display_status);
            }
        }
        Self {
            daemon: daemon.clone(),
            section,
            skipped_accounts,
        }
    }

    /// Display text only. Different sources may have the same label.
    pub fn label(&self) -> &str {
        &self.section.label
    }

    /// Last useful reading, possibly partial or empty, even on update failure.
    pub fn sample(&self) -> Option<&LimitsSample> {
        self.section.sample.as_ref()
    }

    /// Whether this monitor left accounts out of its report.
    pub fn skipped_accounts(&self) -> bool {
        self.skipped_accounts
    }

    /// The agent that can sign in here for this failed read, if any.
    pub fn sign_in(&self) -> Option<Runtime> {
        if self.failure() != Some(LimitsFailure::SignedOut) {
            return None;
        }
        let runtime = match self.section.id.as_str() {
            "antigravity" => Runtime::Antigravity,
            "claude-code" => Runtime::ClaudeCode,
            _ => return None,
        };
        self.daemon.info().signs_in(runtime).then_some(runtime)
    }

    /// Why the last update failed, not a measure of quota left.
    pub fn failure(&self) -> Option<LimitsFailure> {
        self.section.failure
    }

    /// This source after a refresh that brought no answer: its last reading,
    /// marked as failed.
    #[must_use]
    pub fn unavailable(&self) -> Self {
        let mut section = self.section.clone();
        section.failure = Some(LimitsFailure::Unavailable);
        Self {
            daemon: self.daemon.clone(),
            section,
            skipped_accounts: self.skipped_accounts,
        }
    }

    /// Whether these rows name the same section on the same connection.
    pub fn same_source(&self, other: &Self) -> bool {
        self.daemon.is_same_connection(&other.daemon) && self.section.id == other.section.id
    }

    /// Whether to offer a refresh action for this source.
    pub fn can_refresh(&self) -> bool {
        self.section.refreshable
    }

    /// Only for someone looking at limits: the daemon may contact a provider
    /// or run its installed CLI. Replace just this row, removing it on `None`.
    ///
    /// # Errors
    /// Fails if refreshing is unavailable or the answer doesn't match.
    pub async fn refresh(&self) -> Result<Option<Self>, LimitsError> {
        if !self.can_refresh() {
            return Err(LimitsError::Unavailable);
        }
        let mut rows = self.daemon.limit_rows(Some(&self.section.id)).await?;
        match rows.pop() {
            None => Ok(None),
            Some(row) if rows.is_empty() && self.same_source(&row) => Ok(Some(row)),
            Some(_) => Err(LimitsError::Unavailable),
        }
    }
}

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
    /// All visible quota sources for the machine's saved credentials in
    /// display order. Never probes providers. On a paired bridge, a daemon
    /// without `device_limits` supplies at most an anonymous proxy monitor.
    ///
    /// # Errors
    /// Fails if the request failed or the response is ambiguous.
    pub async fn provider_limits(&self) -> Result<Vec<ProviderLimit>, LimitsError> {
        self.limit_rows(None).await
    }

    async fn limit_rows(
        &self,
        refresh: Option<&LimitsSectionId>,
    ) -> Result<Vec<ProviderLimit>, LimitsError> {
        let params = stored(refresh);
        let params =
            if self.wire.is_some() && self.info.features.contains(&DaemonFeature::DeviceLimits) {
                params.with_direct_providers()
            } else {
                params
            };
        let sections = self.read_limits(params).await?.ok_or(LimitsError::Denied)?;
        let mut seen = HashSet::new();
        for section in &sections {
            if section.id.as_str().trim().is_empty() || !seen.insert(&section.id) {
                return Err(LimitsError::Unavailable);
            }
        }
        Ok(sections
            .into_iter()
            .map(|section| ProviderLimit::from_section(self, section))
            .collect())
    }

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
        let Some(sections) = self.read_limits(stored(refresh)).await? else {
            return Ok(None);
        };
        let mut monitors = sections.into_iter().filter(is_monitor);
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

    // None means an inadmissible bridge reply, not an empty source list.
    async fn read_limits(
        &self,
        params: LimitsReadParams,
    ) -> Result<Option<Vec<LimitsSection>>, ClientError> {
        let sections = self.client.request::<LimitsRead>(&params).await?.sections;
        if self.wire.is_some() && !paired_sections(&sections, &params) {
            return Ok(None);
        }
        Ok(Some(sections))
    }
}

fn stored(refresh: Option<&LimitsSectionId>) -> LimitsReadParams {
    match refresh {
        None => LimitsReadParams::snapshot(LimitsScope::Stored),
        Some(id) => LimitsReadParams::refresh(LimitsScope::Stored, id.clone()),
    }
}

fn skipped_notice(note: &str) -> bool {
    note == "unsupported or ambiguous accounts"
        || note
            .split_once(" skipped: ")
            .is_some_and(|(count, reason)| {
                ordinal(count)
                    && matches!(
                        reason,
                        "no supported quota route"
                            | "no usable quota plugin"
                            | "ambiguous index"
                            | "invalid index or eligibility"
                    )
            })
}

fn display_status(note: String) -> Option<String> {
    if skipped_notice(&note) {
        return Some(note);
    }
    match note.as_str() {
        "warning"
        | "critical"
        | "limited"
        | "using overage"
        | "warning, using overage"
        | "critical, using overage"
        | "limited, using overage"
        | "rate-limited" => Some(note),
        // A partial sample can report the failed read only in this notice.
        "access denied; check the management key and access rules"
        | "could not read the saved monitoring credential"
        | "certificate not trusted; check the hostname and daemon trust store"
        | "connection failed; check the address and TLS trust"
        | "redirect refused; use the final management address"
        | "management request failed; check the service"
        | "quota request failed; check the plugin" => Some("unavailable".into()),
        _ => monitor_status(&note).then_some(note),
    }
}

fn monitor_status(note: &str) -> bool {
    fn decimal(text: &str) -> bool {
        text.parse::<u64>().is_ok_and(|n| n.to_string() == text)
    }
    if let Some((budget, counts)) = note.split_once(": ") {
        return matches!(
            budget,
            "inventory" | "inventory index" | "quota" | "windows"
        ) && counts
            .strip_suffix(" B")
            .and_then(|s| s.split_once(" B > "))
            .is_some_and(|(used, limit)| decimal(used) && decimal(limit));
    }
    matches!(
        note,
        "rate limited"
            | "refresh exceeded 30 s"
            | "unknown"
            | "unavailable"
            | "no windows reported"
            | "unsupported or ambiguous accounts"
            | "incomplete account list"
            | "v8 plugin quota unsupported"
            | "v8 quota unsupported"
    )
}

fn ordinal(value: &str) -> bool {
    !value.starts_with(['0', '+']) && value.parse::<u32>().is_ok()
}

// Keep checking the monitor even when the daemon now serves direct providers.
fn paired_sections(sections: &[LimitsSection], params: &LimitsReadParams) -> bool {
    let mut monitor = false;
    for row in sections {
        if params.include_direct
            && matches!(
                row.id.as_str(),
                "codex" | "xai" | "opencode-go" | "kimi-code" | "antigravity" | "claude-code"
            )
        {
            continue;
        }
        if monitor || !anonymous_monitor(row) {
            return false;
        }
        monitor = true;
    }
    true
}

fn anonymous_monitor(row: &LimitsSection) -> bool {
    matches!(row.label.as_str(), "CLIProxyAPI" | "CLIProxyAPI (daemon)")
        && is_monitor(row)
        && row.id.as_str() != "monitor-unavailable"
        && row.sample.as_ref().is_none_or(|sample| {
            sample.windows.iter().all(|window| {
                if window.proxy.is_some()
                    || window
                        .note
                        .as_deref()
                        .is_some_and(|note| !monitor_status(note))
                {
                    return false;
                }
                if window.label == "Monitor" {
                    return true;
                }
                let Some(rest) = window.label.strip_prefix("Account ") else {
                    return false;
                };
                match rest.split_once(" / Window ") {
                    Some((account, meter)) => ordinal(account) && ordinal(meter),
                    None => ordinal(rest),
                }
            })
        })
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
