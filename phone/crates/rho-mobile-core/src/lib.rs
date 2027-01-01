//! The rho app's Rust core: one [`Client`] over rho-ui-core, built with the
//! bridge transport alone, for the iOS and Android apps.
//!
//! The app pairs with a machine by its pairing string ([`pair`]),
//! connects to each machine's WebSocket bridge with the token it keeps,
//! reads one stream of events ([`Client::next_event`]), and acts with
//! plain async methods, among them listing, pairing and revoking each
//! machine's devices ([`Client::devices`]). Apart from Rust-only uploads, every type here is owned and
//! `Send + Sync`, and binds to Swift and Kotlin through UniFFI's proc macros: the
//! [`Client`], [`PromptKey`] and [`WriteLease`] as objects, the rest as
//! records and enums.

use std::sync::{Mutex, MutexGuard, PoisonError};

#[cfg(target_os = "android")]
mod android;
mod bot;
mod bot_chat;
mod bot_edit;
mod client;
mod devices;
mod event;
mod handoff;
mod image;
mod join;
mod link;
mod mascot;
mod outgoing;
mod pairing;
mod push;
mod session_list;
mod snapshot;
mod start;
mod surface;
#[cfg(feature = "test-support")]
mod testing;
mod timeline;
mod transcript;
mod words;

pub use alacritty_terminal as alacritty;
pub use bot::{
    BotAccountSummary, BotChannelEdit, BotChannelSummary, BotConnectionState, BotDiscordSummary,
    BotFace, BotFolderSummary, BotLevel, BotListing, BotLook, BotPartKind, BotRemovalSummary,
    BotSummary, BotVisibleChannelSummary, MachineBotEntry,
};
pub use bot_edit::{
    BotChange, BotEditor, BotSaveError, BotSaved, BotTarget, ListedBot, MachineBots,
};
pub use client::conversation::{ConversationMessage, MessageContact, MessageLine, Speaker};
pub use client::icons::ProjectBadge;
pub use client::reactions::{MessageActions, Reply, StoppedDraft};
pub use client::settings::{Messaging, SessionSettings, Setting};
pub use client::terminal::{Replies, ShellForeground, Terminal};
pub use client::upload::{UploadError, UploadPart, UploadTicket};
pub use client::{
    Client, Focus, InputReply, Machine, PromptKey, PushOwnership, UndoMove, WriteLease,
};
pub use devices::{PairedDevice, PairedDevices, PairingCode};
pub use event::{ClientError, ClientEvent, ConnectionState, DetachReason, ListState, Resume};
pub use handoff::{tokens_text, HandoffMode, HandoffModel, HandoffRow, HandoffStage};
pub use image::{ImageError, ImageRef};
pub use join::{JoinRow, JoinStep, JoinedMachine, NotAdded};
pub use mascot::{bot_face_still, MascotAnimator, MascotFrame};
pub use outgoing::{
    attachment_limits, byte_count, encoded_image_bytes, AttachmentLimits, OutgoingAttachment,
};
pub use pairing::{pair, pairing_address, pairing_needs_client_id, PairFailure, PairedMachine};
pub use push::{PushEnvironment, PushRegistration};
#[cfg(feature = "test-support")]
pub use rho_ui_core::fake_daemon::{Answers, HistoryPages};
#[cfg(feature = "test-support")]
pub use rho_ui_core::{fake_daemon::Delivered, SessionId};
/// rho-ui-core's own, which the app sees as they are (`event.rs`,
/// `session_list.rs`, `start.rs`, `surface.rs`, `timeline.rs`).
pub use rho_ui_core::{
    project_icon::Scheme as IconScheme,
    session_list::{Check, Part, StreamKind},
    surface::{Align, ButtonVariant, ChoiceStyle, ImageFit, ImageSize, Justify, MediaKind},
    video_path, Asked, BridgeRefusal, CertificateProblem, Checkout, ChildRole, ConnectionFailure,
    DiscordMessage, HostFile, KeychainError, Kind, Lead, NoticeTone, Origin, OutputKind,
    PermissionMode, ReasoningLevel, RestartCost, RetryReason, RhoNotice, Runtime, Summary,
    ToolFact, ToolKind, Urgency,
};
pub use session_list::{
    AgentItem, AgentLine, AgentPart, AgentsListing, AgentsPart, Heard, InboxActivity, ListBotKind,
    ListFold, ListItem, ListLine, ListRow, ListSection, ListToggle, Mark, MarkKind, SectionHeader,
    SessionListing, SessionMove, SessionOrigin, Snooze, UnderMark,
};
pub use snapshot::{
    InputForm, InputOption, InputPrompt, OptionKind, QuestionOption, QuestionPrompt, TextBox,
};
pub use start::{
    prompt_hint, start_title, Folders, ModelPick, NewSession, Opened, Project, RuntimeChoice,
    StartChoices, StartSettings, Subfolder,
};
pub use surface::{
    Surface, SurfaceButton, SurfaceChild, SurfaceEdit, SurfaceFailure, SurfaceField,
    SurfaceFieldKind, SurfaceInput, SurfaceLabel, SurfaceMoment, SurfaceMomentKind, SurfaceNode,
    SurfaceOption, SurfacePart, SurfaceState, SurfaceTarget, SurfaceWidth,
};
#[cfg(feature = "test-support")]
pub use testing::{recorded_timeline, FakeDevice, FakeMachine};
pub use timeline::{
    running_text, took_text, BadEnding, BotChat, BotChatActivity, BotChatRow, BotHeader,
    BotReaction, Composing, ContextUse, DeferredOutput, DiscordChatLine, FileDiff, NoticeLine,
    RowSpan, RunningTurn, SearchLine, SessionTimeline, SessionWriter, TextRange, TimelineChange,
    TimelinePage, TimelineRow, ToolBody, ToolState, ToolStep, Turn, TurnDelay, TurnKey, TurnState,
    WorkRow, WorkStep,
};
pub use words::certificate_words;

/// `mutex`'s value, even after a panic elsewhere left it poisoned: each
/// holder leaves it whole.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

uniffi::setup_scaffolding!();
