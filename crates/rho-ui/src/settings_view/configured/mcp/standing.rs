//! How a server's row stands: a change on its way or that failed first,
//! then its configuration, then a key that a save cut short left it
//! without, then how a session found it ([`Found`]).

use rho_ui_core::{
    ConfiguredMcpServer, Enablement, McpSave, McpSeenOutcome, McpServerSeen,
    SessionMcpServerAnswer, SessionMcpStatus,
};

use crate::{
    configured::{ChangeState, Lack, Lacking, McpChange, Outcome},
    settings_view::Mark,
};

/// How a session found a server: the session on screen, or else the last
/// session on the machine to start it as configured now.
#[derive(Clone, Copy)]
pub(super) enum Found<'a> {
    Live(&'a SessionMcpServerAnswer),
    Seen(&'a McpServerSeen),
}

impl<'a> Found<'a> {
    /// How a session found `server`, when it's on: the session on screen
    /// first, whose servers are `live`, then the last to start it.
    pub(super) fn of(
        server: &'a ConfiguredMcpServer,
        live: Option<&'a [SessionMcpServerAnswer]>,
    ) -> Option<Self> {
        if !server.enabled {
            return None;
        }
        live.into_iter()
            .flatten()
            .find(|it| it.server.identity == server.identity)
            // A session started before a server was turned on says nothing
            // of it as it is now.
            .filter(|it| it.server.enabled)
            .map(Found::Live)
            .or_else(|| server.seen.as_ref().map(Found::Seen))
    }

    /// The names of the stored secrets it found holding no value.
    pub(super) fn missing(self) -> Vec<String> {
        let slots = match self {
            Found::Live(it) => &it.missing_secrets,
            Found::Seen(seen) => match &seen.outcome {
                McpSeenOutcome::NeedsSecret { missing } => missing,
                _ => return Vec::new(),
            },
        };
        slots.iter().map(|slot| slot.name.clone()).collect()
    }

    /// How it says the server stands; just on, when it says nothing this
    /// rho-ui knows.
    fn standing(self) -> Standing {
        let standing = match self {
            Found::Live(live) => live_standing(live),
            Found::Seen(seen) => seen_standing(seen),
        };
        standing.unwrap_or_else(Standing::enabled)
    }
}

fn live_standing(live: &SessionMcpServerAnswer) -> Option<Standing> {
    let why = live.server.error.as_ref();
    Some(match live.server.status {
        SessionMcpStatus::Connected => Standing::connected(live.server.tool_count),
        SessionMcpStatus::Connecting => Standing::plain(Mark::Off, "Connecting…", None),
        SessionMcpStatus::NeedsSecret => Standing::needs_key(why.cloned()),
        SessionMcpStatus::NeedsLogin => Standing::needs_sign_in(),
        SessionMcpStatus::Failed => Standing::plain(Mark::Bad, "Failed", why),
        SessionMcpStatus::TimedOut => Standing::plain(Mark::Bad, "Timed out", why),
        SessionMcpStatus::InvalidConfig => Standing::plain(Mark::Bad, "Invalid", why),
        _ => return None,
    })
}

fn seen_standing(seen: &McpServerSeen) -> Option<Standing> {
    Some(match &seen.outcome {
        McpSeenOutcome::Connected { tool_count } => Standing::connected(*tool_count),
        McpSeenOutcome::Failed { error } => Standing::plain(Mark::Bad, "Failed", Some(error)),
        McpSeenOutcome::TimedOut { limit_secs } => Standing::plain(
            Mark::Bad,
            "Timed out",
            Some(&format!("It didn't list its tools within {limit_secs} s.")),
        ),
        McpSeenOutcome::NeedsSecret { missing } => {
            let names: Vec<&str> = missing.iter().map(|slot| slot.name.as_str()).collect();
            Standing::needs_key(Some(no_value(&names)))
        }
        McpSeenOutcome::NeedsLogin => Standing::needs_sign_in(),
        _ => return None,
    })
}

fn no_value(names: &[&str]) -> String {
    format!("No stored value for {}.", names.join(", "))
}

/// How a row's server stands, and why, when that needs saying.
pub(super) struct Standing {
    pub(super) mark: Mark,
    pub(super) text: String,
    pub(super) why: Option<String>,
    /// A change to it is on its way.
    pub(super) busy: bool,
    /// What a session found it waiting for, which its row offers.
    pub(super) waits_for: Option<WaitsFor>,
}

/// What a server waits for before it starts, and its row offers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WaitsFor {
    /// A stored value, which Add key opens Edit… on.
    Key,
    /// An OAuth sign-in, which Sign in starts.
    SignIn,
}

impl Standing {
    fn plain(mark: Mark, text: &str, why: Option<&String>) -> Self {
        Self {
            mark,
            text: text.to_owned(),
            why: why.cloned(),
            busy: false,
            waits_for: None,
        }
    }

    fn enabled() -> Self {
        Self::plain(Mark::On, "Enabled", None)
    }

    fn connected(tool_count: u64) -> Self {
        let tools = match tool_count {
            1 => "1 tool".to_owned(),
            n => format!("{n} tools"),
        };
        Self::plain(Mark::Good, &format!("Connected · {tools}"), None)
    }

    fn needs_key(why: Option<String>) -> Self {
        Self {
            waits_for: Some(WaitsFor::Key),
            why,
            ..Self::plain(Mark::Warn, "Needs a key", None)
        }
    }

    /// Lacks the keys `lacking`, or may, which its save cut short.
    fn lacks(lacking: &Lacking) -> Self {
        let of = |lack| {
            let names = lacking.iter().filter(move |(_, it)| **it == lack);
            names.map(|(name, _)| name.as_str()).collect::<Vec<_>>()
        };
        let gone = of(Lack::Gone);
        if !gone.is_empty() {
            return Self::needs_key(Some(no_value(&gone)));
        }
        let unsure = of(Lack::Unsure).join(", ");
        Self {
            text: "May need a key".to_owned(),
            ..Self::needs_key(Some(format!(
                "The connection dropped before Rho said whether {unsure} is stored."
            )))
        }
    }

    /// Without why: what a session says is how to sign in elsewhere,
    /// which the row's Sign in does here.
    fn needs_sign_in() -> Self {
        Self {
            waits_for: Some(WaitsFor::SignIn),
            ..Self::plain(Mark::Warn, "Needs sign-in", None)
        }
    }
}

/// How `server` stands: a change on its way or that failed first, then its
/// configuration, then the keys a save left it `lacking`, then how a session
/// `found` it.
pub(super) fn standing(
    server: &ConfiguredMcpServer,
    found: Option<Found<'_>>,
    change: Option<&ChangeState<McpChange>>,
    lacking: &Lacking,
) -> Standing {
    match change {
        Some(ChangeState::Busy(change)) => {
            let text = match change {
                McpChange::Set(Enablement::Enabled) => "Turning on…",
                McpChange::Set(Enablement::Disabled) => "Turning off…",
                McpChange::Remove => "Removing…",
                McpChange::Save(McpSave::Add) => "Adding…",
                McpChange::Save(McpSave::Edit) => "Saving…",
            };
            return Standing {
                busy: true,
                ..Standing::plain(Mark::Off, text, None)
            };
        }
        // A save that failed says so in its dialog, and changed nothing.
        Some(ChangeState::Settled(change, Outcome::Failed(why)))
            if !matches!(change, McpChange::Save(_)) =>
        {
            let text = match change {
                McpChange::Remove => "Not removed",
                _ => "Not changed",
            };
            return Standing::plain(Mark::Bad, text, Some(&why.to_string()));
        }
        _ => {}
    }
    if let Some(error) = &server.error {
        return Standing::plain(Mark::Bad, "Invalid", Some(error));
    }
    if !server.enabled {
        return Standing::plain(Mark::Off, "Disabled", None);
    }
    // A session on screen started before.
    if !lacking.is_empty() {
        return Standing::lacks(lacking);
    }
    found.map_or_else(Standing::enabled, Found::standing)
}
