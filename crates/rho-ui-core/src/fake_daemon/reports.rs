//! The fake daemon's session reports (`rho/session/report`): made up, but
//! shaped as rho's are, and grown with the session's conversation, so a
//! report read after a turn differs from one read before it.
//!
//! As rho's daemon, it reads a report between turns only, refusing one
//! while a turn runs (`SessionBusy`), and only of a session it has loaded:
//! here, one some client follows (`SessionNotLoaded` otherwise).
//! A test can hold its answers ([`super::Answers::Reports`]), as a busy
//! daemon's.
//!
//! A session's hooks report says what it runs without, and that it skips its
//! project's file where a test had it ([`FakeDaemon::skip_project_hooks`]).

use std::collections::HashSet;

use rho_protocol::methods::{
    CompactionCheck, CompactionContextSize, CompactionExtent, CompactionRun, CompactionRunOutcome,
    CompactionRunTrigger, CompactionSize, CompactionSkipReason, CompactionThreshold,
    CompactionTier, CompletedCompactions, ContextBasis, ContextMessageKind, ContextMessagePart,
    ContextPromptPart, ContextToolResultPart, ContextToolSchemaPart, HooksReloadOutcome,
    PromptSourceKind, SessionCompactionReport, SessionContextReport, SessionHooksReloadParams,
    SessionHooksReloadResponse, SessionHooksReport, SessionReport, SessionReportData,
    SessionReportParams, SessionReportResponse, SkippedHooksFile, SummaryRequestPath,
    ToolSchemaOrigin, SESSION_HOOKS_RELOAD, SESSION_REPORT,
};
use rho_protocol::{ErrorCode, ModelRef, RpcError, SessionEvent};

use super::{FakeDaemon, FakeSession, State, UiSessionId};
use crate::HookTrust;

/// Whether the fake daemon serves `rho/session/report`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReportMethod {
    /// It serves the context, hooks and compaction reports.
    #[default]
    Served,
    /// As a daemon from before typed reports: it answers `MethodNotFound`.
    Unserved,
}

/// The window of every fake session's model, in tokens.
const WINDOW: u64 = 200_000;

/// The tokens each event of a session's conversation adds to its context.
const EVENT_TOKENS: u64 = 1_200;

/// How the fake answers `rho/session/report`.
#[derive(Debug)]
pub(super) struct FakeReports {
    method: ReportMethod,
    /// The sessions that skip their project's hooks file, by their ids.
    skips_hooks: HashSet<String>,
}

impl FakeReports {
    pub(super) fn new(method: ReportMethod) -> Self {
        Self {
            method,
            skips_hooks: HashSet::new(),
        }
    }
}

impl State {
    /// Answers `rho/session/report`.
    pub(super) fn report(
        &mut self,
        params: &SessionReportParams,
    ) -> Result<SessionReportResponse, RpcError> {
        if self.reports.method == ReportMethod::Unserved {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method {SESSION_REPORT}"),
            ));
        }
        let skips = self.reports.skips_hooks.contains(params.session.as_str());
        let session = self.session(&params.session)?;
        session.between_turns()?;
        let skipped = skips.then(|| SkippedHooksFile {
            path: session.cwd.join(".rho/hooks.toml"),
            error: None,
        });
        let data = match params.report {
            SessionReport::Context => SessionReportData::Context(context(session)),
            SessionReport::Hooks => SessionReportData::Hooks(hooks(session, skipped)),
            SessionReport::Compaction => {
                SessionReportData::Compaction(Box::new(compaction(session)))
            }
            _ => {
                return Err(RpcError::new(
                    ErrorCode::InvalidParams,
                    "this daemon does not know the report",
                ))
            }
        };
        Ok(SessionReportResponse::new(data))
    }
}

impl State {
    /// Answers `rho/session/hooks/reload`: refused while a turn runs or
    /// the session isn't loaded, as a report is, and while a hook that may
    /// block a tool is wrong.
    pub(super) fn reload_hooks(
        &mut self,
        params: &SessionHooksReloadParams,
    ) -> Result<SessionHooksReloadResponse, RpcError> {
        if self.reports.method == ReportMethod::Unserved {
            return Err(RpcError::new(
                ErrorCode::MethodNotFound,
                format!("unknown method {SESSION_HOOKS_RELOAD}"),
            ));
        }
        let session = self.session(&params.session)?;
        session.between_turns()?;
        let cwd = session.cwd.clone();
        let trust = session.hook_trust.unwrap_or(HookTrust::Untrusted);
        let missing = self.hooks_files.missing(&cwd, trust);
        // As rho: the session may still run the hook the file lost.
        if let Some(wrong) = missing.iter().find(|it| it.may_block) {
            let reason = format!("{}: {}", wrong.path.display(), wrong.error);
            let refused = HooksReloadOutcome::Refused { reason };
            return Ok(SessionHooksReloadResponse::new(refused));
        }
        self.session(&params.session)?.missing_hooks = missing;
        Ok(SessionHooksReloadResponse::new(
            HooksReloadOutcome::Reloaded,
        ))
    }
}

impl FakeDaemon {
    /// Has `session` skip its project's hooks file, as one opened without
    /// trusting it does.
    pub fn skip_project_hooks(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        let skips = &mut state.reports.skips_hooks;
        skips.insert(session.as_str().to_owned());
    }

    /// Says hello as rho `version` to the clients that connect from now
    /// on, as a daemon of another release would.
    pub fn set_version(&self, version: &str) {
        version.clone_into(&mut self.service.lock().version);
    }
}

/// The tokens `session`'s conversation takes. Its activity is not part of
/// the conversation: rho reports it live only.
fn conversation_tokens(session: &FakeSession) -> u64 {
    let events = session.history.iter();
    let events = events.filter(|event| !matches!(event.event, SessionEvent::Activity { .. }));
    let events = u64::try_from(events.count()).unwrap_or(u64::MAX);
    events.saturating_mul(EVENT_TOKENS)
}

fn context(session: &FakeSession) -> SessionContextReport {
    let conversation = conversation_tokens(session);
    let system_prompt = vec![
        ContextPromptPart {
            source: PromptSourceKind::Base,
            path: None,
            tokens: 6_200,
        },
        ContextPromptPart {
            source: PromptSourceKind::InstructionFile,
            path: Some(session.cwd.join("AGENTS.md")),
            tokens: 1_400,
        },
        ContextPromptPart {
            source: PromptSourceKind::Skills,
            path: None,
            tokens: 900,
        },
    ];
    let tool_schemas = vec![
        ContextToolSchemaPart {
            origin: ToolSchemaOrigin::BuiltIn,
            schemas: 14,
            tokens: 9_800,
        },
        ContextToolSchemaPart {
            origin: ToolSchemaOrigin::Mcp {
                server: "github".to_owned(),
            },
            schemas: 6,
            tokens: 3_100,
        },
    ];
    let messages = vec![
        ContextMessagePart {
            kind: ContextMessageKind::Assistant,
            tokens: conversation / 2,
        },
        ContextMessagePart {
            kind: ContextMessageKind::User,
            tokens: conversation / 4,
        },
    ];
    let tool_results = vec![
        ContextToolResultPart {
            tool: Some("bash".to_owned()),
            tokens: conversation / 6,
        },
        ContextToolResultPart {
            tool: Some("read_file".to_owned()),
            tokens: conversation / 12,
        },
    ];
    let request_context_tokens = 300;
    let parts: u64 = system_prompt.iter().map(|part| part.tokens).sum::<u64>()
        + tool_schemas.iter().map(|part| part.tokens).sum::<u64>()
        + messages.iter().map(|part| part.tokens).sum::<u64>()
        + tool_results.iter().map(|part| part.tokens).sum::<u64>()
        + request_context_tokens;
    SessionContextReport {
        // Fixed request framing is in the total but in no part.
        tokens: parts + 200,
        basis: ContextBasis::ProviderCalibrated,
        window_tokens: Some(WINDOW),
        system_prompt,
        tool_schemas,
        messages,
        tool_results,
        request_context_tokens,
    }
}

/// What `session` runs without, with its project's file if `skipped`; the
/// app reads no more of it.
fn hooks(session: &FakeSession, skipped: Option<SkippedHooksFile>) -> SessionHooksReport {
    SessionHooksReport {
        enabled: true,
        files: Vec::new(),
        skipped_untrusted: skipped,
        invalid: None,
        missing: session.missing_hooks.clone(),
        hooks: Vec::new(),
        recent_activity: Vec::new(),
    }
}

fn compaction(session: &FakeSession) -> SessionCompactionReport {
    let tokens = context(session).tokens;
    SessionCompactionReport {
        auto_compact: true,
        context: CompactionContextSize {
            tokens,
            local_tokens: tokens - tokens / 20,
            provider_reported_tokens: Some(tokens),
            provider_request_local_tokens: Some(tokens - tokens / 20),
        },
        window_tokens: Some(WINDOW),
        threshold_tokens: Some(WINDOW / 10 * 8),
        target_tokens: Some(WINDOW / 10 * 4),
        local_target_tokens: Some(WINDOW / 10 * 4),
        completed: CompletedCompactions {
            count: 1,
            removed_local_tokens: 96_000,
            last: Some(CompactionSize {
                before_local_tokens: 162_000,
                after_local_tokens: 66_000,
            }),
        },
        last_run: Some(CompactionRun {
            trigger: CompactionRunTrigger::Automatic,
            outcome: CompactionRunOutcome::Completed,
            tier: Some(CompactionTier::TextSummary),
            summary_request: Some(SummaryRequestPath::SessionHistory),
            model: Some(model("anthropic", "claude-sonnet-4-5")),
            elided_tool_results: 12,
            context_tokens: 168_000,
            prompt_tokens: Some(170_000),
            output_tokens: Some(4_100),
            cache_read_tokens: Some(150_000),
            cost_usd_micros: Some(118_000),
            latency_ms: 21_400,
            next_prompt_tokens: Some(70_200),
            reread: None,
        }),
        last_check: Some(CompactionCheck {
            context_tokens: tokens,
            threshold: Some(CompactionThreshold::ContextTokens {
                tokens: WINDOW / 10 * 8,
            }),
            skipped: Some(CompactionSkipReason::BelowThreshold),
            extent: CompactionExtent::History,
        }),
    }
}

fn model(provider: &str, model: &str) -> ModelRef {
    ModelRef {
        provider: provider.to_owned(),
        model: model.to_owned(),
    }
}
