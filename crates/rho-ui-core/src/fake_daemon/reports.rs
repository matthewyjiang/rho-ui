//! The fake daemon's session reports (`rho/session/report`): made up, but
//! shaped as rho's are, and grown with the session's conversation, so a
//! report read after a turn differs from one read before it.
//!
//! As rho's daemon, it reads a report between turns only, refusing one
//! while a turn runs (`SessionBusy`), and only of a session it has loaded:
//! here, one some client follows (`SessionNotLoaded` otherwise).
//! [`FakeDaemon::leave_out_native_context`] makes a session's model unable
//! to take some of its conversation, as after a switch of provider.
//! A test can hold its answers ([`super::Answers::Reports`]), as a busy
//! daemon's.
//!
//! A session's hooks come from your hooks file and its project's, which
//! [`FakeDaemon::set_hooks_file`] changes under it as an editor would.
//! The session runs the project hooks it loaded until it reloads them
//! (`rho/session/hooks/reload`), as rho's do.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use rho_protocol::methods::{
    CompactionCheck, CompactionContextSize, CompactionExtent, CompactionRun, CompactionRunOutcome,
    CompactionRunTrigger, CompactionSize, CompactionSkipReason, CompactionThreshold,
    CompactionTier, CompletedCompactions, ContextBasis, ContextMessageKind, ContextMessagePart,
    ContextPromptPart, ContextToolResultPart, ContextToolSchemaPart, HookActivityRecord,
    HookContract, HookEvent, HookOutcome, HookStatus, HookTools, HooksReloadOutcome,
    InvalidHooksFile, PromptSourceKind, ProviderContextBlockId, SessionCompactionReport,
    SessionContextReport, SessionHooksReloadParams, SessionHooksReloadResponse, SessionHooksReport,
    SessionProviderContextReport, SessionReport, SessionReportData, SessionReportParams,
    SessionReportResponse, SkippedHooksFile, SummaryRequestPath, ToolSchemaOrigin,
    SESSION_HOOKS_RELOAD, SESSION_REPORT,
};
use rho_protocol::{ErrorCode, ModelRef, RpcError, SessionEvent};

use super::{FakeDaemon, FakeSession, State, UiSessionId};

/// Whether the fake daemon serves `rho/session/report`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReportMethod {
    /// It serves the four reports.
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
    /// Sessions whose model can't take some of their conversation.
    native_left_out: BTreeSet<String>,
    /// Each session's hooks, by its id, once a test changed its files;
    /// any other has [`FakeHooks::default`].
    hooks: HashMap<String, FakeHooks>,
    /// The reloads that loaded a session's hooks again.
    hook_reloads: usize,
}

impl FakeReports {
    pub(super) fn new(method: ReportMethod) -> Self {
        Self {
            method,
            native_left_out: BTreeSet::new(),
            hooks: HashMap::new(),
            hook_reloads: 0,
        }
    }
}

/// What a session's project hooks file says, as
/// [`FakeDaemon::set_hooks_file`] sets it. (Not rho's
/// [`rho_protocol::methods::HooksFile`], a file as Settings lists it.) Your own file always defines
/// one hook, `user:notify`, but under [`ProjectHooks::Absent`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectHooks {
    /// `project:fmt` and `project:lint`, which a session loads as it
    /// opens.
    #[default]
    Original,
    /// Edited: `project:lint` gone and `project:test` added.
    Edited,
    /// A file rho can't validate, which a reload refuses.
    Invalid,
    /// The original file, in a project the session doesn't trust.
    Untrusted,
    /// No hooks files at all: the session runs no hooks.
    Absent,
}

/// A session's hooks files, and the project hooks it loaded.
#[derive(Clone, Copy, Debug, Default)]
struct FakeHooks {
    file: ProjectHooks,
    /// What the session loaded as it opened, or at its last reload.
    loaded: Loaded,
}

/// The project hooks a session loaded: a file that loads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Loaded {
    #[default]
    Original,
    Edited,
}

impl From<Loaded> for ProjectHooks {
    fn from(loaded: Loaded) -> Self {
        match loaded {
            Loaded::Original => ProjectHooks::Original,
            Loaded::Edited => ProjectHooks::Edited,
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
        let left_out = self
            .reports
            .native_left_out
            .contains(params.session.as_str());
        let hook_files = self
            .reports
            .hooks
            .get(params.session.as_str())
            .copied()
            .unwrap_or_default();
        let session = self.session(&params.session)?;
        if !session.publishers.iter().any(|client| !client.is_gone()) {
            return Err(RpcError::new(
                ErrorCode::SessionNotLoaded,
                "the daemon has not loaded the session; attach to it first",
            ));
        }
        if session.turn.is_some() {
            return Err(RpcError::new(
                ErrorCode::SessionBusy,
                "the session is in a turn; ask again once it ends",
            ));
        }
        let data = match params.report {
            SessionReport::Context => SessionReportData::Context(context(session)),
            SessionReport::Hooks => SessionReportData::Hooks(hooks(session, hook_files)),
            SessionReport::Compaction => {
                SessionReportData::Compaction(Box::new(compaction(session)))
            }
            SessionReport::ProviderContext => {
                let writer = left_out.then(|| model("openai", "gpt-5"));
                let report = session
                    .handoff_report()
                    .unwrap_or_else(|| provider_context(writer));
                SessionReportData::ProviderContext(report)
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
    /// the session isn't loaded, as a report is; else the session loads
    /// its project file, unless it doesn't validate.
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
        if !session.publishers.iter().any(|client| !client.is_gone()) {
            return Err(RpcError::new(
                ErrorCode::SessionNotLoaded,
                "the daemon has not loaded the session; attach to it first",
            ));
        }
        if session.turn.is_some() {
            return Err(RpcError::new(
                ErrorCode::SessionBusy,
                "the session is in a turn; reload its hooks once it ends",
            ));
        }
        let project = project_file(&session.cwd);
        let hooks = self
            .reports
            .hooks
            .entry(params.session.as_str().to_owned())
            .or_default();
        let outcome = match hooks.file {
            ProjectHooks::Invalid => HooksReloadOutcome::Refused {
                reason: format!("{}: {INVALID}", project.display()),
            },
            ProjectHooks::Original | ProjectHooks::Edited => {
                hooks.loaded = if hooks.file == ProjectHooks::Edited {
                    Loaded::Edited
                } else {
                    Loaded::Original
                };
                self.reports.hook_reloads += 1;
                HooksReloadOutcome::Reloaded
            }
            ProjectHooks::Untrusted | ProjectHooks::Absent => {
                self.reports.hook_reloads += 1;
                HooksReloadOutcome::Reloaded
            }
        };
        Ok(SessionHooksReloadResponse::new(outcome))
    }
}

impl FakeDaemon {
    /// Changes what `session`'s project hooks file says, as an editor
    /// would: the session keeps the hooks it loaded until it reloads them.
    pub fn set_hooks_file(&self, session: &UiSessionId, file: ProjectHooks) {
        let mut state = self.service.lock();
        let hooks = state
            .reports
            .hooks
            .entry(session.as_str().to_owned())
            .or_default();
        hooks.file = file;
    }

    /// Says hello as rho `version` to the clients that connect from now
    /// on, as a daemon of another release would.
    pub fn set_version(&self, version: &str) {
        version.clone_into(&mut self.service.lock().version);
    }

    /// How many reloads have loaded a session's hooks again.
    pub fn hook_reloads(&self) -> usize {
        self.service.lock().reports.hook_reloads
    }

    /// Makes `session`'s model unable to take two blocks of its
    /// conversation, which another provider's model wrote.
    pub fn leave_out_native_context(&self, session: &UiSessionId) {
        let mut state = self.service.lock();
        state
            .reports
            .native_left_out
            .insert(session.as_str().to_owned());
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

/// Why the fake's invalid hooks file doesn't validate, as rho words it.
const INVALID: &str = "line 14: unknown field `tool`, expected `tools`";

fn project_file(cwd: &Path) -> PathBuf {
    cwd.join(".rho/hooks.toml")
}

/// A hook of `session`'s, run in its folder.
fn hook(
    session: &FakeSession,
    (id, event, tools): (&str, HookEvent, HookTools),
    command: &[&str],
    status: HookStatus,
) -> HookContract {
    HookContract {
        id: id.to_owned(),
        status,
        event,
        tools,
        command: command.iter().map(|&arg| arg.to_owned()).collect(),
        working_directory: session.cwd.clone(),
        timeout_ms: 30_000,
        environment: vec!["RHO_SESSION_ID".to_owned(), "RHO_TOOL".to_owned()],
        warnings: Vec::new(),
    }
}

/// The hooks `file` defines in `session`'s project, each with `status`.
fn project_hooks(
    session: &FakeSession,
    file: ProjectHooks,
    status: HookStatus,
) -> Vec<HookContract> {
    let bash = || HookTools::Matching {
        patterns: vec!["bash".to_owned()],
    };
    let edits = || HookTools::Matching {
        patterns: vec!["edit".to_owned(), "write".to_owned()],
    };
    let fmt = hook(
        session,
        ("project:fmt", HookEvent::BeforeToolUse, bash()),
        &["./scripts/check.sh", "--strict"],
        status,
    );
    let last = match file {
        ProjectHooks::Edited => hook(
            session,
            ("project:test", HookEvent::RunCompleted, HookTools::All),
            &["cargo", "test", "-q"],
            status,
        ),
        _ => hook(
            session,
            ("project:lint", HookEvent::AfterToolUse, edits()),
            &["cargo", "clippy", "-q"],
            status,
        ),
    };
    vec![fmt, last]
}

fn hooks(session: &FakeSession, files: FakeHooks) -> SessionHooksReport {
    let user = PathBuf::from("/home/user/.rho/hooks.toml");
    let project = project_file(&session.cwd);
    let notify = hook(
        session,
        ("user:notify", HookEvent::RunCompleted, HookTools::All),
        &["notify-send", "rho", "A turn ended"],
        HookStatus::Active,
    );
    let loaded = project_hooks(session, files.loaded.into(), HookStatus::Active);
    let mut report = SessionHooksReport {
        enabled: true,
        files: vec![user, project.clone()],
        skipped_untrusted: None,
        invalid: None,
        hooks: Vec::new(),
        recent_activity: activity(),
    };
    match files.file {
        ProjectHooks::Absent => {
            report.enabled = false;
            report.files.clear();
            report.recent_activity.clear();
        }
        ProjectHooks::Untrusted => {
            report.files.truncate(1);
            report.skipped_untrusted = Some(SkippedHooksFile {
                path: project,
                error: None,
            });
            report.hooks = std::iter::once(notify)
                .chain(project_hooks(session, files.file, HookStatus::Untrusted))
                .collect();
        }
        ProjectHooks::Invalid => {
            report.invalid = Some(InvalidHooksFile {
                path: project,
                error: INVALID.to_owned(),
            });
            report.hooks = std::iter::once(notify).chain(loaded).collect();
        }
        ProjectHooks::Original | ProjectHooks::Edited => {
            // Each hook is checked on its own: one the session runs as
            // the file has it is active, one the file added is pending,
            // and one the file dropped still runs, stale, listed last.
            let in_file = project_hooks(session, files.file, HookStatus::Active);
            let stale = loaded
                .iter()
                .filter(|ran| !in_file.iter().any(|hook| hook.id == ran.id))
                .cloned()
                .map(|mut hook| {
                    hook.status = HookStatus::Stale;
                    hook
                });
            let runs = |hook: &HookContract| loaded.iter().any(|ran| ran.id == hook.id);
            let pending = in_file.iter().cloned().map(|mut hook| {
                if !runs(&hook) {
                    hook.status = HookStatus::Pending;
                }
                hook
            });
            report.hooks = std::iter::once(notify)
                .chain(pending)
                .chain(stale)
                .collect();
        }
    }
    report
}

/// The hooks' latest runs, oldest first: one of each outcome a hook has.
fn activity() -> Vec<HookActivityRecord> {
    let record = |hook: &str, event, outcome, duration_ms| HookActivityRecord {
        hook: Some(hook.to_owned()),
        event,
        outcome,
        duration_ms: Some(duration_ms),
        output_truncated: false,
    };
    vec![
        record(
            "user:notify",
            HookEvent::RunCompleted,
            HookOutcome::Observed,
            18,
        ),
        record(
            "project:fmt",
            HookEvent::BeforeToolUse,
            HookOutcome::Continued,
            42,
        ),
        record(
            "project:lint",
            HookEvent::AfterToolUse,
            HookOutcome::Failed {
                reason: "exit status 1: error: expected `;` (src/lib.rs:88)".to_owned(),
            },
            1_210,
        ),
        record(
            "project:fmt",
            HookEvent::BeforeToolUse,
            HookOutcome::Denied {
                reason: "rm -rf is not allowed".to_owned(),
            },
            38,
        ),
    ]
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

/// The provider context report, with two reasoning blocks `writer` wrote
/// left out if it is another model's.
fn provider_context(writer: Option<ModelRef>) -> SessionProviderContextReport {
    let left_out = writer.is_some();
    let (omitted_blocks, omitted_kinds, omitted_block_ids) = if left_out {
        (
            2,
            vec!["reasoning".to_owned()],
            vec![ProviderContextBlockId(7), ProviderContextBlockId(9)],
        )
    } else {
        (0, Vec::new(), Vec::new())
    };
    SessionProviderContextReport {
        target: model("anthropic", "claude-sonnet-4-5"),
        omitted_blocks,
        omitted_kinds,
        omitted_block_ids,
        source: writer,
        can_compact: left_out,
        source_selectable: left_out,
    }
}

fn model(provider: &str, model: &str) -> ModelRef {
    ModelRef {
        provider: provider.to_owned(),
        model: model.to_owned(),
    }
}
