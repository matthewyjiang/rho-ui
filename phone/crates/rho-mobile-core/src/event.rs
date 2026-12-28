//! What the [`crate::Client`] tells the app, one event at a time
//! ([`crate::Client::next_event`]), and its errors.

use rho_ui_core::{
    BridgeRefusal, CertificateProblem, ConnectionFailure, DaemonError, KeychainError, LocalNetwork,
    RestartCost,
};

use crate::{
    bot::MachineBotEntry,
    join::JoinRow,
    session_list::SessionListing,
    snapshot::InputPrompt,
    surface::Surface,
    timeline::{Composing, SessionTimeline, TimelineChange, TimelinePage, TurnState},
};

/// Something that changed, for the app to show.
#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum ClientEvent {
    /// A machine's connection moved to `state`.
    Connection {
        /// The machine, as [`crate::Machine::id`] named it.
        machine: String,
        /// Which pairing of the machine this connection serves: a stale
        /// event can't pass for a replacement pairing of the same ID.
        pairing: u64,
        /// Where its connection is now.
        state: ConnectionState,
    },
    /// End of the events queued before a machine ID was removed or replaced.
    /// The app ignores that ID's earlier events until this acknowledgement,
    /// including when a replacement reuses the ID.
    MachineRemoved {
        /// The machine, whose ID may be paired again.
        machine: String,
    },
    /// The session list changed: every machine's, laid out as rho-ui's
    /// sidebar lays it out.
    SessionsChanged {
        /// The list, whole.
        list: SessionListing,
    },
    /// Whether a machine's sessions in the session list are as its daemon
    /// has them. Sent after the first read on each connection (even if
    /// empty or unchanged), then on changes. A failed read keeps the last
    /// list. Changed rows precede the state that describes them.
    SessionListState {
        /// The machine.
        machine: String,
        /// Whether its sessions are current.
        state: ListState,
    },
    /// An attached session's whole timeline, once an attach's replay
    /// caught up: the first attach, or one after a reconnect.
    TimelineReplaced {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// What the daemon sent again.
        resume: Resume,
        /// The timeline as it stands.
        timeline: SessionTimeline,
    },
    /// Earlier rows joined the attached session, in order with live updates.
    TimelinePrepended {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// The prefix to apply to the loaded window.
        page: TimelinePage,
    },
    /// Rows or turns of an attached session's timeline were added,
    /// changed, or went, as when a reply streams, a tool call ends, or a
    /// turn ends with its time.
    TimelineChanged {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// What changed.
        change: TimelineChange,
    },
    /// An attached session's turn started, ended, waits for a person, or
    /// changed as it runs: its prompt's row came, or something holds it up.
    TurnChanged {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// Its state now.
        state: TurnState,
    },
    /// What the person can send an attached or observed session changed,
    /// or who runs it: its run ended, its model or context changed.
    ComposingChanged {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// What it is now.
        composing: Composing,
    },
    /// An attached session's turn asks a person something.
    InputAsked {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// What it asks.
        input: InputPrompt,
    },
    /// A request closed: answered here or elsewhere, or withdrawn.
    InputResolved {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// The request, as [`InputPrompt::id`] named it.
        input: u64,
    },
    /// A surface of an attached session came, changed or went, as a `ui`
    /// call shows it, the person edits it, or its action is answered. It
    /// comes before the row that draws it. Keep the one of the greatest
    /// [`Surface::revision`].
    SurfaceChanged {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// The surface as it stands.
        surface: Surface,
    },
    /// An attached session isn't followed any more, though the app didn't
    /// detach it: its timeline stands as last told, and
    /// [`crate::Client::timeline`] no longer has it.
    SessionDetached {
        /// The machine.
        machine: String,
        /// The session.
        session: String,
        /// Why.
        reason: DetachReason,
    },
    /// The linked-machine join through `machine` changed, or was dismissed
    /// (empty `rows`). Carries no tokens or secrets.
    JoinChanged {
        /// The vouching machine.
        machine: String,
        /// Its join's rows as they stand, or empty once dismissed.
        rows: Vec<JoinRow>,
    },
    /// One or more machines' bot listings changed.
    BotsChanged {
        /// Current per-machine bot snapshot.
        bots: Vec<MachineBotEntry>,
    },
}

/// Whether a machine's sessions in the session list are current.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ListState {
    /// They are as the daemon last said, and follow what it says.
    Current,
    /// Reading the list failed: its sessions stand as last read, and it is read
    /// again shortly.
    Stale {
        /// Why, in rho's words.
        message: String,
    },
}

/// Why an attached session stopped being followed
/// ([`ClientEvent::SessionDetached`]).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DetachReason {
    /// It was deleted, as from rho's terminal UI.
    Deleted,
    /// A failed reattach is tried again on the next connection. If the
    /// daemon ended the subscription for an unknown reason, following
    /// stops until the caller explicitly attaches the session afresh.
    Failed {
        /// Why, in rho's words.
        message: String,
    },
}

/// Where a machine's connection is.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionState {
    /// Dialing it for the first time, or again after it failed or the app
    /// resumed it.
    Connecting,
    /// Connected: its sessions and their events follow.
    Connected,
    /// Nothing came over the connection for a while: it is cut, and
    /// [`Self::Reconnecting`] follows.
    Stalled,
    /// Dialing it again after the connection dropped, as each try ends.
    Reconnecting,
    /// The app went to the background ([`crate::Client::suspend`]): the
    /// connection is closed until [`crate::Client::resume_now`].
    Suspended,
    /// Connecting failed, or the network failed every try until the first
    /// connect's deadline: nothing dials it again until
    /// [`crate::Client::resume_now`].
    Failed {
        /// What the user is told and offered, as rho-ui-core reads it
        /// ([`ConnectionFailure::of`]).
        failure: ConnectionFailure,
    },
}

// rho-ui-core's connection failure crosses the FFI as itself: each
// `uniffi::remote` item below restates a rho-ui-core type for UniFFI,
// which derives its FFI form from that and emits nothing else. The
// generated code names every variant and field, so the build fails when
// rho-ui-core's type and its restatement here differ. The docs are
// rho-ui-core's, word for word, as Swift shows them: copy them again
// when they change there. Some variants never reach the app, which knows
// no `Circumstances` (`link.rs`), hands in its token, and trusts no local
// network: `OlderRho`, `NotBack`, `Stopped`, `NoToken`, `Keychain`, and
// an `Untrusted` network.

/// Why a machine's daemon isn't connected, as the app tells the user, from
/// the error connecting returned ([`ConnectionFailure::of`]).
#[uniffi::remote(Enum)]
pub enum ConnectionFailure {
    /// The daemon refused the app for speaking an older protocol;
    /// restarting it into the rho installed there lets the app connect, if
    /// that rho is new enough.
    OlderDaemon {
        /// What the restart would cut short, when the daemon said.
        cost: Option<RestartCost>,
    },
    /// The daemon still refused the app after the app restarted it: the
    /// rho installed there is older than the app too, and must be updated.
    OlderRho,
    /// The daemon refused the app for speaking a newer protocol: the app
    /// must be updated, or restarted if it was updated while it ran.
    NewerDaemon,
    /// The machine's bridge refused the app, the app didn't send it the
    /// token, or the OS refused the bridge's certificate: what the user
    /// fixes ([`BridgeRefusal`]).
    Refused(BridgeRefusal),
    /// The daemon restarted, as the app expected, but didn't answer again
    /// in time; why the last try failed, in rho's or ssh's words.
    NotBack(String),
    /// Couldn't connect, or the connection closed; why, in rho's or ssh's
    /// words.
    Failed(String),
    /// The daemon stopped (`Circumstances::stopped`). The app starts it
    /// again only when the user asks.
    Stopped,
}

/// What restarting the daemon would cost, as of the moment the daemon
/// counted.
#[uniffi::remote(Record)]
pub struct RestartCost {
    /// How many things the restart would interrupt: jobs in progress
    /// (queued, running, or waiting for input), logins under way, and
    /// sessions with work of their own, such as a background process.
    pub in_progress: u64,
    /// How many other clients are connected, which the restart disconnects.
    /// They speak the daemon's protocol, so each needs updating or
    /// restarting before it can use a newer daemon.
    pub clients: u64,
}

/// Why rho-ui didn't connect to a bridge, or the bridge refused it: each is
/// the user's to fix, in the machine's settings or, for a certificate, on
/// the bridge or in the OS's trust settings; trying again as it is won't
/// help.
#[uniffi::remote(Enum)]
pub enum BridgeRefusal {
    /// The bridge answered 401: it doesn't know the token, or it was
    /// revoked.
    Token,
    /// The bridge answered 403 for the address's host name, which it
    /// wasn't told to allow (`--allow-host`).
    Host {
        /// The name the address uses.
        name: String,
    },
    /// `ws://` would carry the token over a private network that isn't
    /// loopback or Tailscale, which the user hasn't said they trust.
    Untrusted {
        /// The address's host.
        host: String,
        /// The network it is reached on now, which the user may trust.
        /// None without the `lan-trust` feature, where no private network
        /// can be trusted, so the address needs `wss://`.
        network: Option<LocalNetwork>,
    },
    /// `ws://` would carry the token over the internet.
    Cleartext {
        /// The address's host.
        host: String,
    },
    /// The OS refused the certificate `wss://` met, as it checks a
    /// browser's.
    Certificate {
        /// The address's host.
        host: String,
        /// What is wrong with it.
        problem: CertificateProblem,
    },
    /// The keychain keeps no token for the machine. Never for a token
    /// the app hands in (`BridgeTarget::with_token`).
    NoToken,
    /// The keychain couldn't be read.
    Keychain(KeychainError),
}

/// Why the OS refused a bridge's certificate
/// ([`BridgeRefusal::Certificate`]). Its `Display` ends a sentence about
/// the certificate.
#[uniffi::remote(Enum)]
pub enum CertificateProblem {
    /// No CA the OS trusts signed it, as with a self-signed one the user
    /// hasn't trusted.
    UnknownIssuer,
    /// It doesn't name the address's host.
    WrongName,
    /// Its validity ended.
    Expired,
    /// Its validity hasn't begun, or this machine's clock is behind.
    NotYetValid,
    /// Its CA revoked it.
    Revoked,
    /// The bridge sent none.
    Missing,
    /// Another reason, in the OS's or the TLS library's words, as macOS
    /// gives a certificate it doesn't trust.
    Other(String),
}

/// Why the keychain couldn't be used.
#[uniffi::remote(Enum)]
pub enum KeychainError {
    /// There is none to use, as on a Linux desktop without a Secret
    /// Service.
    Missing,
    /// It is locked, or the user dismissed its prompt to unlock it.
    Locked,
    /// It refused or failed otherwise. Holds why,
    /// in the keychain's words.
    Failed(String),
}

// A local network, as rho-ui-core writes it: `192.168.1.0/24 via
// 3c:84:6a:01:02:03`.
uniffi::custom_type!(LocalNetwork, String, {
    remote,
    lower: |network| network.to_string(),
    try_lift: |text| LocalNetwork::parse(&text)
        .ok_or_else(|| uniffi::deps::anyhow::anyhow!("not a local network: {text}")),
});

/// Why the whole timeline was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Resume {
    /// A fresh window replaced all previously shown entries.
    Rewind,
    /// Only what came after the session's cursor: the timeline stands,
    /// and grows.
    Tail,
    /// The whole session, or all of it after its last saved entry: the
    /// timeline was rebuilt.
    Reset,
}

/// Why a [`crate::Client`] call failed. Its `Display`, in rho's words, is
/// Swift's `description`, which the app shows.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
#[uniffi::export(Display)]
pub enum ClientError {
    /// A rewind removed the requested boundary. Wait for a fresh replay.
    #[error("history changed")]
    HistoryMoved,
    /// The machine's address isn't a bridge's.
    #[error("{message}")]
    InvalidAddress {
        /// What is wrong with it.
        message: String,
    },
    /// The token isn't a bridge's.
    #[error("not a bridge token")]
    InvalidToken,
    /// No machine of that ID was connected.
    #[error("no machine {machine}")]
    UnknownMachine {
        /// The ID asked for.
        machine: String,
    },
    /// The machine isn't connected now.
    #[error("{machine} isn't connected")]
    NotConnected {
        /// The machine.
        machine: String,
    },
    /// The session isn't attached.
    #[error("session {session} isn't attached")]
    NotAttached {
        /// The session.
        session: String,
    },
    /// The session has no such open request, or it closed.
    #[error("no open request {input}")]
    UnknownInput {
        /// The request.
        input: u64,
    },
    /// The answer doesn't fit the request: a choice it doesn't offer, or
    /// an empty secret.
    #[error("{message}")]
    InvalidAnswer {
        /// What doesn't fit.
        message: String,
    },
    /// A surface's button can't be pressed, or its action can't run.
    #[error("{message}")]
    SurfaceRefused {
        /// Why.
        message: String,
    },
    /// An attachment can't go to the daemon as picked.
    #[error("{message}")]
    InvalidAttachment {
        /// Why it can't go.
        message: String,
    },
    /// The daemon doesn't take what the message needs, such as attachments
    /// in a steer.
    #[error("{message}")]
    Unsupported {
        /// What it doesn't take.
        message: String,
    },
    /// The session's turn can't take it now: a prompt found a turn under
    /// way, or a steer found none.
    #[error("{message}")]
    Busy {
        /// The daemon's message.
        message: String,
    },
    /// The connection closed before the daemon answered, and no later
    /// connection could take the send again.
    #[error("the connection closed")]
    Closed,
    /// The daemon refused it.
    #[error("{message}")]
    Daemon {
        /// The daemon's message.
        message: String,
    },
}

impl From<DaemonError> for ClientError {
    fn from(error: DaemonError) -> Self {
        match error {
            DaemonError::Busy(message) => Self::Busy { message },
            DaemonError::Closed | DaemonError::Stopping(_) => Self::Closed,
            other => Self::Daemon {
                message: other.to_string(),
            },
        }
    }
}
