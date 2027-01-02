//! The update of the `rho-ui serve` that serves this page
//! ([`rho_ui_core::server::wire::UPDATE`]): what it says of it, what the
//! page asks, and that a server of another version took its place.

use std::{pin::pin, time::Duration};

use futures::{
    channel::mpsc,
    future::{self, select, Either},
};
use gpui_kit::{Context, Task};
use rho_ui_core::{
    server::{
        wire::{Check, Holds, RestartState, UpdateAsk, UpdateStatus},
        NoUpdate,
    },
    AppOffer, OfferState, ServerTarget, REDIAL_WAIT, RESTART_DEADLINE,
};

use super::{AppUpdate, Source};
use crate::{app::RESTART_RETRY, store::SCHEMA_VERSION, updates::Hold};

/// Why the server wasn't asked.
const AWAY: &str = "The connection was lost. Try again.";

/// The longest one try to reach a restarting server takes, as one that
/// hangs takes connections and answers none. It restarts in under 40 ms, and
/// a lost packet is sent again after 1 s.
const RESTART_DIAL: Duration = Duration::from_secs(3);

/// The server, as the page last heard of it.
pub(crate) struct Server {
    link: Link,
    /// How its last check for a newer release went.
    check: Check,
    restart: RestartState,
    /// Whether the version installed, or in its place, starts this page's
    /// own state database over empty, or doesn't say.
    empties_tab: bool,
    /// What the other pages would lose in a restart.
    others: Holds,
    /// What this page would lose.
    ours: Loses,
    _follow: Task<()>,
}

/// What a page would lose in a restart of its server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Loses {
    /// The worst that a person would miss.
    pub(crate) hold: Option<Hold>,
    /// Whether a terminal is open.
    pub(crate) terminal: bool,
}

impl From<Loses> for Holds {
    fn from(Loses { hold, terminal }: Loses) -> Self {
        Self {
            unsaved: hold.is_some(),
            terminal,
        }
    }
}

/// The page's connection to the server.
enum Link {
    /// Open, with where the page's asks go.
    Open(mpsc::UnboundedSender<UpdateAsk>),
    /// It went, or isn't there yet: the page has waited `tried` between its
    /// tries, and on those that hung, not counting the time a device slept.
    Away { tried: Duration },
    /// A server of another version answers in its place.
    Updated,
    /// The server refuses this page for good.
    Refused,
}

/// How restarting the server goes, as the page shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restart {
    /// Nobody asked for it.
    Idle,
    /// It restarts.
    Running,
    /// It waits for this many scripts to end.
    Waiting(u64),
    /// It didn't come back. The page goes on trying.
    NotBack,
}

impl Server {
    pub(super) fn follow(target: ServerTarget, cx: &Context<'_, AppUpdate>) -> Self {
        Self::new(follow(target, cx))
    }

    pub(super) fn new(follow: Task<()>) -> Self {
        Self {
            link: Link::Away {
                tried: Duration::ZERO,
            },
            check: Check::Pending,
            restart: RestartState::Idle,
            empties_tab: false,
            others: Holds::default(),
            ours: Loses::default(),
            _follow: follow,
        }
    }

    /// How long the page waits before it dials again: less while the server
    /// restarts, so the page loads itself anew before its other connections
    /// tell the user to.
    fn redial_wait(&self) -> Duration {
        match self.restart() {
            Restart::Running => RESTART_RETRY,
            _ => REDIAL_WAIT,
        }
    }

    /// How its last check for a newer release went, which nobody can tell
    /// while it is away.
    pub(super) fn check(&self) -> Check {
        match self.link {
            Link::Open(_) => self.check,
            Link::Away {
                tried: Duration::ZERO,
            } => Check::Pending,
            Link::Away { .. } | Link::Updated | Link::Refused => Check::Failed,
        }
    }

    /// Says how restarting it goes.
    pub(crate) fn restart(&self) -> Restart {
        match (&self.restart, &self.link) {
            (RestartState::Idle, _) => Restart::Idle,
            (RestartState::Restarting, Link::Away { tried }) if *tried >= RESTART_DEADLINE => {
                Restart::NotBack
            }
            (RestartState::Trying | RestartState::Restarting, _) => Restart::Running,
            (RestartState::Waiting { scripts }, _) => {
                Restart::Waiting(u64::try_from(*scripts).unwrap_or(u64::MAX))
            }
        }
    }

    /// Whether it is about to go, once each page kept what it needs.
    pub(crate) fn is_leaving(&self) -> bool {
        matches!(self.link, Link::Open(_)) && self.restart == RestartState::Restarting
    }

    /// Whether the server takes this page: it is of the same version.
    pub(crate) fn is_open(&self) -> bool {
        matches!(self.link, Link::Open(_))
    }

    /// Whether a server of another version took its place, so only a reload
    /// makes the page work again.
    pub(crate) fn was_updated(&self) -> bool {
        matches!(self.link, Link::Updated)
    }

    /// Whether the version installed, or in its place, starts this page's
    /// own state database over empty, or doesn't say.
    pub(crate) fn empties_tab(&self) -> bool {
        self.empties_tab
    }

    /// What a restart would cut short, the worst of it, here or in another
    /// page.
    pub(crate) fn hold(&self) -> Option<Hold> {
        self.ours
            .hold
            .or(self.others.unsaved.then_some(Hold::OtherTab))
    }

    /// Whether a restart ends a terminal, here or in another page.
    pub(crate) fn ends_terminals(&self) -> bool {
        self.ours.terminal || self.others.terminal
    }

    /// Asks the server for `ask`, and says whether there is a connection to.
    fn ask(&self, ask: UpdateAsk) -> bool {
        match &self.link {
            Link::Open(asks) => asks.unbounded_send(ask).is_ok(),
            Link::Away { .. } | Link::Updated | Link::Refused => false,
        }
    }

    /// Asks it to check for a newer release, which it says once it does.
    pub(super) fn check_now(&self) {
        if matches!(self.check, Check::Done | Check::Failed) {
            self.ask(UpdateAsk::Check);
        }
    }

    /// Asks it to install `offer`.
    pub(super) fn install(&self, offer: &mut AppOffer) {
        offer.state = if self.ask(UpdateAsk::Install) {
            OfferState::Installing
        } else {
            away()
        };
    }

    /// Asks it to restart into `offer`: at once if it waits for scripts, as
    /// the user then asked for that.
    pub(super) fn restart_into(&mut self, offer: &mut AppOffer) {
        let now = matches!(self.restart, RestartState::Waiting { .. });
        if !self.ask(UpdateAsk::Restart { now }) {
            offer.state = away();
        } else if self.restart == RestartState::Idle {
            self.restart = RestartState::Trying;
        }
    }
}

/// The page can't ask the server.
fn away() -> OfferState {
    OfferState::Failed {
        why: AWAY.into(),
        command: None,
    }
}

impl AppUpdate {
    /// The server that serves this page, if one does.
    pub(crate) fn server(&self) -> Option<&Server> {
        let Source::Server(server) = &self.source else {
            return None;
        };
        Some(server)
    }

    fn server_mut(&mut self) -> Option<&mut Server> {
        let Source::Server(server) = &mut self.source else {
            return None;
        };
        Some(server)
    }

    /// Tells the server what this page would lose in a restart.
    pub(crate) fn tell_loses(&mut self, loses: Loses, cx: &mut Context<'_, Self>) {
        let Some(server) = self.server_mut() else {
            return;
        };
        let before = std::mem::replace(&mut server.ours, loses);
        if Holds::from(before) != loses.into() {
            server.ask(UpdateAsk::Holds(loses.into()));
        }
        if before != loses {
            cx.notify();
        }
    }

    /// Tells the server that this page kept what it needs.
    pub(crate) fn tell_ready(&self) {
        if let Some(server) = self.server() {
            server.ask(UpdateAsk::Ready);
        }
    }

    /// The page's connection is open and takes its `asks`: says what the
    /// page would lose.
    pub(super) fn linked(&mut self, asks: mpsc::UnboundedSender<UpdateAsk>) {
        if let Some(server) = self.server_mut() {
            server.link = Link::Open(asks);
            server.ask(UpdateAsk::Holds(server.ours.into()));
        }
    }

    pub(super) fn heard(&mut self, status: UpdateStatus, cx: &mut Context<'_, Self>) {
        let Some(server) = self.server_mut() else {
            return;
        };
        let UpdateStatus {
            offer,
            check,
            restart,
            schema,
            others,
        } = status;
        let installed = (offer.as_ref()).is_some_and(|offer| offer.state == OfferState::Installed);
        server.check = check;
        server.restart = restart;
        server.empties_tab = installed && schema != Some(SCHEMA_VERSION);
        server.others = others;
        self.offer = offer;
        cx.notify();
    }

    /// The page's connection was lost, or didn't open, having `hung` for so
    /// long.
    pub(super) fn missed(&mut self, missed: NoUpdate, hung: Duration, cx: &mut Context<'_, Self>) {
        let Some(server) = self.server_mut() else {
            return;
        };
        server.link = match (missed, &server.link) {
            (NoUpdate::Away, Link::Away { tried }) => Link::Away {
                tried: *tried + server.redial_wait() + hung,
            },
            (NoUpdate::Away, _) => Link::Away {
                tried: Duration::ZERO,
            },
            (NoUpdate::Updated { schema }, _) => {
                server.empties_tab = schema != Some(SCHEMA_VERSION);
                Link::Updated
            }
            (NoUpdate::Refused, _) => Link::Refused,
        };
        // One that got no further than this may have given up since.
        if server.restart != RestartState::Restarting {
            server.restart = RestartState::Idle;
        }
        if matches!(server.link, Link::Updated | Link::Refused) {
            self.offer = None;
        }
        cx.notify();
    }
}

/// Follows the update of `target`, over a new connection whenever one is
/// lost, until the server refuses the page.
fn follow(target: ServerTarget, cx: &Context<'_, AppUpdate>) -> Task<()> {
    cx.spawn(async move |this, cx| loop {
        let restarts = this.read_with(cx, |this, _| {
            this.server()
                .is_some_and(|server| server.restart() == Restart::Running)
        });
        let hangs = async {
            if matches!(restarts, Ok(true)) {
                cx.background_executor().timer(RESTART_DIAL).await;
            } else {
                future::pending::<()>().await;
            }
        };
        let opened = match select(pin!(target.open_update()), pin!(hangs)).await {
            Either::Left((opened, _)) => Some(opened),
            Either::Right(_) => None,
        };
        let hung = opened.as_ref().map_or(RESTART_DIAL, |_| Duration::ZERO);
        let missed = match opened.unwrap_or(Err(NoUpdate::Away)) {
            Ok(mut link) => {
                let mut told = this.update(cx, |this, _| this.linked(link.asks()));
                while told.is_ok() {
                    let Some(status) = link.next().await else {
                        break;
                    };
                    told = this.update(cx, |this, cx| this.heard(status, cx));
                }
                NoUpdate::Away
            }
            Err(missed) => missed,
        };
        let wait = this.update(cx, |this, cx| {
            this.missed(missed, hung, cx);
            this.server().map(Server::redial_wait)
        });
        let Ok(Some(wait)) = wait else {
            return;
        };
        if missed != NoUpdate::Away {
            return;
        }
        cx.background_executor().timer(wait).await;
    })
}
