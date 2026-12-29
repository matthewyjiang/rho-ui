//! What tells the user that a session wants them while rho-ui is in the
//! background: a desktop notification when one starts to need them or a turn
//! they wait on ends, Done or failed ([`Row::audience`]), and the count of
//! the main sessions, those directly in the sidebar, that do or have one
//! under them that does, in the window's title, `(2) Rho`, and on macOS on
//! the Dock icon.
//!
//! [`Watch`] tells which sessions newly want the user from the sidebar's
//! list as it changes, so a session on a remote machine counts as one here
//! does: its daemon's connection keeps its row current. The app
//! (`app/attention.rs`) gathers what a few seconds bring into one
//! notification ([`notification`]) and posts it through a [`Notifier`].
//!
//! What GPUI offers, as of the version in `Cargo.lock`:
//!
//! - `App::show_system_notification`, and `on_system_notification_response`
//!   for a click on one. On Linux, X11 and Wayland alike, it posts over the
//!   XDG notifications D-Bus interface with `notify-rust`, and a click on
//!   its body answers. On macOS it uses `UNUserNotificationCenter`, which
//!   only works in the app bundle: run as a bare binary, nothing shows.
//! - `Window::request_attention`: the urgency hint on X11, which the window
//!   manager clears on focus, one bounce of the Dock icon on macOS, and one
//!   flash of the title bar and the taskbar button on Windows
//!   (`FlashWindowEx`). On Wayland it does nothing.
//! - In a browser, neither: the page posts through the browser itself
//!   (`web/notifications.rs`), which has to allow it ([`browser`]).
//! - No badge. The Dock's is set here through `AppKit` ([`set_dock_badge`]),
//!   which GPUI's Mac platform builds already; Linux has no common one.

#[cfg_attr(
    not(any(target_family = "wasm", test)),
    expect(dead_code, reason = "only a page has a browser to set it")
)]
pub(crate) mod browser;

use std::collections::HashMap;
#[cfg(test)]
use std::{cell::RefCell, rc::Rc};

use gpui_kit::{App, SharedString, SystemNotification};
use rho_ui_core::{session_list::UNREAD, LastTurn};

use crate::{
    machines::{MachineId, SessionKey},
    session_list::{Audience, Ended, Row, Status},
};

/// What a session wants of the user.
/// In the order a notification says them, and opens the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Call {
    /// It asks a question or waits for an approval, or its runtime
    /// couldn't restore the conversation.
    NeedsYou,
    /// Its turn failed since the user last saw it.
    Failed,
    /// Its turn ended since the user last saw it.
    Done,
}

impl Call {
    /// What `row` says, whomever it is news to.
    fn said_by(row: &Row) -> Option<Self> {
        match row.status() {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Some(Call::NeedsYou),
            Some(Status::Failed) if row.ended == (Ended::Failed { unseen: true }) => {
                Some(Call::Failed)
            }
            Some(Status::Done) => Some(Call::Done),
            Some(
                Status::Working(_)
                | Status::Asking
                | Status::Background
                | Status::Watching
                | Status::Queued(_)
                | Status::Failed
                | Status::Ended(_),
            )
            | None => None,
        }
    }

    /// The word the sidebar's row says it with.
    fn word(self) -> &'static str {
        match self {
            Call::NeedsYou => "Needs you",
            Call::Failed => "Failed",
            Call::Done => "Done",
        }
    }
}

/// What a session's row says at one look.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    /// What it says, whomever it is news to.
    says: Option<Call>,
    /// Whom its turn's end is news to.
    audience: Audience,
    turn: LastTurn,
    /// No turn runs, but work its last one started does, whose result a
    /// later turn gives.
    background: bool,
}

impl Look {
    pub(crate) fn at(row: &Row) -> Self {
        Self {
            says: Call::said_by(row),
            audience: row.audience(),
            turn: row.last_turn,
            background: row.status() == Some(Status::Background),
        }
    }

    /// What it wants of the user: a request always is theirs, and a turn's
    /// end only when it is news to them.
    pub(crate) fn wants(self) -> Option<Call> {
        self.says.filter(|call| match call {
            Call::NeedsYou => true,
            Call::Failed | Call::Done => self.audience == Audience::Person,
        })
    }

    /// The turn's end it says, by when it was, unless that may be news to
    /// the user yet.
    fn end_dealt_with(self) -> Option<u64> {
        let ended = matches!(self.says, Some(Call::Failed | Call::Done));
        self.turn
            .seen
            .turn_ended_at_ms
            .filter(|_| ended && self.audience != Audience::PersonLater)
    }
}

/// A call a session starts to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct News {
    pub(crate) call: Call,
    turn: Turn,
}

/// Whose turn a [`News`] is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    /// One a person is behind, which left no work running: its end is news
    /// though another turn follows.
    Persons,
    /// Any other: the next one makes its end old.
    Other,
}

impl News {
    /// Whether it is still news once its session looks like `look`.
    pub(crate) fn stands(self, look: Look) -> bool {
        look.wants() == Some(self.call) || (self.turn == Turn::Persons && look.turn.is_anothers())
    }
}

/// What each listed session said at the last look, to tell which start
/// to want the user.
///
/// A machine's sessions only call once it is primed ([`Self::prime`]):
/// what its daemon says when rho-ui connects, such as a question that
/// waited before, is where it starts, not news.
#[derive(Debug, Default)]
pub(crate) struct Watch {
    /// Every listed session.
    last: HashMap<SessionKey, Known>,
    /// Every machine primed once, by whether its sessions call now.
    primed: HashMap<MachineId, bool>,
}

#[derive(Clone, Copy, Debug)]
struct Known {
    look: Look,
    /// The last turn's end that left work of the session's own running, by
    /// when it was: the turn that gives its result is the one to hear of.
    left_work: Option<u64>,
    /// The last turn's end that called, or was another's to hear of, by
    /// when it was: it doesn't call again, as when what is under a main
    /// session starts and stops, or a session loses its starter.
    dealt_with: Option<u64>,
}

impl Known {
    /// Takes `look`, after `before` if it was listed.
    fn new(look: Look, before: Option<&Self>) -> Self {
        Self {
            look,
            left_work: (look.background)
                .then_some(look.turn.seen.turn_ended_at_ms)
                .flatten()
                .or_else(|| before.and_then(|before| before.left_work)),
            dealt_with: before.and_then(|before| before.dealt_with),
        }
    }

    /// Notes that the end its row says, if any, is dealt with.
    fn dealt(self) -> Self {
        Self {
            dealt_with: self.look.end_dealt_with().or(self.dealt_with),
            ..self
        }
    }

    /// Notes that its last turn's end came before anyone looked, though its
    /// row may not say it yet, as that of a lead no list has whose workers
    /// run. One that may be news to the user yet, or left work running,
    /// isn't dealt with.
    fn dealt_unsaid(self) -> Self {
        let old = !self.look.background && self.look.audience != Audience::PersonLater;
        let ended = self.look.turn.seen.turn_ended_at_ms;
        Self {
            dealt_with: ended.filter(|_| old).or(self.dealt_with),
            ..self
        }
    }

    /// Whether the turn's end `look` says left work running.
    fn left_work(&self, look: Look) -> bool {
        self.left_work.is_some() && self.left_work == look.turn.seen.turn_ended_at_ms
    }

    /// Whether a person waits on its turn, which runs, or ended and no row
    /// said so: an open session's row works on the next turn before its
    /// daemon's jobs say who is behind that one.
    fn person_waits(&self) -> bool {
        let LastTurn { seen, .. } = self.look.turn;
        let untold = seen.ended_unseen() && seen.turn_ended_at_ms != self.dealt_with;
        self.look.turn.is_persons()
            && !self.look.background
            && (seen.turn_ended_at_ms.is_none() || untold && !self.left_work(self.look))
    }
}

impl Watch {
    /// Takes a look at every listed session; returns those that started to
    /// want the user. A session that needs the user calls once until it
    /// stops; a turn's end calls once, in a session listed before, as one
    /// Done before rho-ui started lists Done from the first.
    pub(crate) fn update<'a>(
        &mut self,
        now: impl IntoIterator<Item = (&'a SessionKey, Look)>,
    ) -> Vec<(SessionKey, News)> {
        let mut calls = Vec::new();
        let mut next = HashMap::with_capacity(self.last.len());
        for (id, look) in now {
            let before = self.last.get(id);
            if let Some(news) = Self::news(before, look).filter(|_| self.is_primed(&id.machine)) {
                calls.push((id.clone(), news));
            }
            let known = Known::new(look, before);
            // What a lost connection leaves of its rows deals with nothing.
            let known = if self.is_primed(&id.machine) {
                known.dealt()
            } else {
                known
            };
            next.insert(id.clone(), known);
        }
        self.last = next;
        calls
    }

    /// What a session that looked like `before`, if it was listed, starts
    /// to want by `look`.
    fn news(before: Option<&Known>, look: Look) -> Option<News> {
        let wants = look.wants();
        let started = match wants {
            Some(Call::NeedsYou) => {
                before.is_none_or(|before| before.look.wants() != Some(Call::NeedsYou))
            }
            Some(Call::Failed | Call::Done) => {
                before.is_some_and(|before| before.dealt_with != look.turn.seen.turn_ended_at_ms)
            }
            None => false,
        };
        if let Some(call) = wants.filter(|_| started) {
            let persons =
                look.turn.is_persons() && !before.is_some_and(|before| before.left_work(look));
            let turn = if persons && call != Call::NeedsYou {
                Turn::Persons
            } else {
                Turn::Other
            };
            return Some(News { call, turn });
        }
        // The next turn started before any look at the user's ended one.
        let overtaken = before.is_some_and(Known::person_waits) && look.turn.is_anothers();
        overtaken.then_some(News {
            call: Call::Done,
            turn: Turn::Persons,
        })
    }

    /// Session `id`'s turn's end, which called, was not told, as a session
    /// under it is under way again: it calls once none is.
    pub(crate) fn not_told(&mut self, id: &SessionKey) {
        if let Some(known) = self
            .last
            .get_mut(id)
            .filter(|known| known.look.audience == Audience::PersonLater)
        {
            known.dealt_with = None;
        }
    }

    /// Whether `machine`'s sessions call.
    pub(crate) fn is_primed(&self, machine: &MachineId) -> bool {
        self.primed.get(machine) == Some(&true)
    }

    /// Takes a look at `machine`'s sessions among `now` as where they
    /// start, and from here on lets them call: once its daemon's first jobs
    /// listing on a connection is in the list. What ended before the first
    /// such look is old, whatever its row says yet. By a later one, an end
    /// no row said may be from while they called, and calls once one does.
    pub(crate) fn prime<'a>(
        &mut self,
        machine: &MachineId,
        now: impl IntoIterator<Item = (&'a SessionKey, Look)>,
    ) {
        let first = self.primed.insert(machine.clone(), true).is_none();
        for (id, look) in now {
            if id.machine == *machine {
                let known = Known::new(look, self.last.get(id));
                let known = if first {
                    known.dealt_unsaid()
                } else {
                    known.dealt()
                };
                self.last.insert(id.clone(), known);
            }
        }
    }

    /// Stops `machine`'s sessions calling until it is primed again: its
    /// connection is new, or gone.
    pub(crate) fn unprime(&mut self, machine: &MachineId) {
        if let Some(calls) = self.primed.get_mut(machine) {
            *calls = false;
        }
    }
}

/// A session in a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Called {
    /// The element ID of the row to open, which the notification's tag
    /// carries back when it is clicked: for a main session, that of the
    /// session under it that asks, if one does.
    pub(crate) row: SharedString,
    pub(crate) title: SharedString,
    pub(crate) call: Call,
    /// Whether it is a bot's private chat.
    pub(crate) is_bot: bool,
}

/// One notification for `called`, the sessions that started to want the
/// user within a few seconds; `None` for none. It names the session when
/// there is one, else counts them and lists their titles. A click opens
/// the first that needs the user, else the first that failed, else the
/// first Done.
pub(crate) fn notification(mut called: Vec<Called>) -> Option<SystemNotification> {
    called.sort_by_key(|called| called.call);
    let first = called.first()?;
    let (title, body) = match called.as_slice() {
        [one] if one.is_bot && one.call == Call::Done => (one.title.clone(), UNREAD.into()),
        [one] => (one.title.clone(), one.call.word().into()),
        many => {
            let count = |call| many.iter().filter(|c| c.call == call).count();
            let done = count(Call::Done);
            // Two or more sessions: one alone is named above.
            let parts: Vec<String> = [
                match count(Call::NeedsYou) {
                    0 => None,
                    1 => Some("1 session needs you".to_owned()),
                    needs => Some(format!("{needs} sessions need you")),
                },
                match count(Call::Failed) {
                    0 => None,
                    failed if first.call == Call::NeedsYou => Some(format!("{failed} failed")),
                    1 => Some("1 session failed".to_owned()),
                    failed => Some(format!("{failed} sessions failed")),
                },
                match done {
                    0 => None,
                    done if done == many.len() => Some(format!("{done} sessions are done")),
                    done => Some(format!("{done} done")),
                },
            ]
            .into_iter()
            .flatten()
            .collect();
            let title = parts.join(", ");
            let titles: Vec<&str> = many.iter().map(|called| called.title.as_ref()).collect();
            (title.into(), titles.join(", ").into())
        }
    };
    Some(SystemNotification {
        tag: first.row.clone(),
        title,
        body,
        actions: Vec::new(),
    })
}

/// The window's title while `count` sessions want the user.
pub(crate) fn window_title(count: usize) -> String {
    let name = crate::window_chrome::TITLE;
    if count == 0 {
        name.to_owned()
    } else {
        format!("({count}) {name}")
    }
}

/// Shows `count` on the Dock icon, or no badge for 0. Off the main thread,
/// as in the UI tests, it does nothing: `AppKit` is the main thread's.
#[cfg(target_os = "macos")]
pub(crate) fn set_dock_badge(count: usize) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    NSApplication::sharedApplication(main_thread)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

/// Only macOS has a badge GPUI's windows can reach.
#[cfg(not(target_os = "macos"))]
pub(crate) fn set_dock_badge(_count: usize) {}

/// Where notifications go: the desktop's, a page's browser's, or a list UI
/// tests check.
#[derive(Clone, Debug, Default)]
pub(crate) enum Notifier {
    #[default]
    System,
    #[cfg(target_family = "wasm")]
    Page(crate::web::PageNotifier),
    #[cfg(test)]
    Kept(Rc<RefCell<Vec<SystemNotification>>>),
}

impl Notifier {
    pub(crate) fn post(&self, notification: SystemNotification, cx: &App) {
        match self {
            Notifier::System => cx.show_system_notification(notification),
            #[cfg(target_family = "wasm")]
            Notifier::Page(page) => page.post(&notification),
            #[cfg(test)]
            Notifier::Kept(kept) => kept.borrow_mut().push(notification),
        }
    }

    /// Has `clicked` answer a click on one, by its tag, from now on.
    pub(crate) fn on_click(&self, clicked: impl Fn(&str, &mut App) + 'static, cx: &App) {
        match self {
            Notifier::System => {
                cx.on_system_notification_response(move |response, cx| clicked(&response.tag, cx));
            }
            #[cfg(target_family = "wasm")]
            Notifier::Page(page) => page.on_click(clicked, cx),
            // A test calls what a click does itself.
            #[cfg(test)]
            Notifier::Kept(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{PromptedBy, SessionSeen};

    use super::*;

    fn key(machine: &str, id: &str) -> SessionKey {
        SessionKey::new(MachineId::from(machine), id.into())
    }

    /// A row that says `says` of a turn `by` is behind, which ended at
    /// `ended`, and whose end is news to `audience`.
    fn look(
        says: Option<Call>,
        by: Option<PromptedBy>,
        ended: Option<u64>,
        audience: Audience,
    ) -> Look {
        let turn = LastTurn {
            seen: SessionSeen::new(ended, None),
            prompted_by: by,
            ..LastTurn::default()
        };
        Look {
            says,
            audience,
            turn,
            background: false,
        }
    }

    /// At work on a turn `by` is behind.
    fn works(by: PromptedBy) -> Look {
        look(None, Some(by), None, Audience::Person)
    }

    /// Done at `ended`, to `audience`, by a turn `by` is behind.
    fn done(by: PromptedBy, ended: u64, audience: Audience) -> Look {
        look(Some(Call::Done), Some(by), Some(ended), audience)
    }

    /// A list of the sidebar's: each session's machine, ID and look.
    type Step<'a> = &'a [(&'a str, &'a str, Look)];

    /// A case: its name, its lists, the list from which `box` is primed,
    /// and the calls each list makes.
    type Case<'a> = (&'a str, &'a [Step<'a>], usize, &'a [&'a [&'a str]]);

    /// Feeds each step's list to one watch, which `local` is primed for
    /// from the start and `box` from step `prime_box`, and returns what
    /// each step called.
    fn calls(steps: &[Step<'_>], prime_box: usize) -> Vec<Vec<String>> {
        let mut watch = Watch::default();
        watch.prime(&MachineId::from("local"), []);
        let mut out = Vec::new();
        for (ix, step) in steps.iter().enumerate() {
            let keys: Vec<(SessionKey, Look)> = step
                .iter()
                .map(|&(machine, id, look)| (key(machine, id), look))
                .collect();
            let listed = || keys.iter().map(|(id, look)| (id, *look));
            if ix == prime_box {
                watch.prime(&MachineId::from("box"), listed());
            }
            let called = watch.update(listed());
            out.push(
                called
                    .into_iter()
                    .map(|(id, news)| format!("{} {:?}", id.id, news.call))
                    .collect(),
            );
        }
        out
    }

    /// Checks that each case's lists make its calls.
    fn check(cases: &[Case<'_>]) {
        for &(case, steps, prime_box, want) in cases {
            let want: Vec<Vec<String>> = want
                .iter()
                .map(|step| step.iter().map(|&call| call.to_owned()).collect())
                .collect();
            assert_eq!(calls(steps, prime_box), want, "{case}");
        }
    }

    /// Which looks call: a session that starts to need the user, once; a
    /// turn's end that is news to the user, once, in a session listed
    /// before; never what a machine says before it is primed, as a question
    /// that waited across a reconnect.
    #[test]
    fn a_session_calls_when_it_starts_to_want_the_user() {
        use Audience::Person;
        let rests = look(None, None, None, Person);
        let asks = look(Some(Call::NeedsYou), None, None, Person);
        // From a daemon that doesn't say who is behind a turn.
        let ended = look(Some(Call::Done), None, Some(1), Person);
        let cases: &[Case<'_>] = &[
            (
                "asks, then is answered and ends",
                &[
                    &[("local", "a", rests)],
                    &[("local", "a", asks)],
                    &[("local", "a", asks)],
                    &[("local", "a", rests)],
                    &[("local", "a", ended)],
                    &[("local", "a", ended)],
                ],
                0,
                &[&[], &["a NeedsYou"], &[], &[], &["a Done"], &[]],
            ),
            (
                "listed already asking, and already Done",
                &[&[("local", "a", asks), ("local", "b", ended)]],
                0,
                &[&["a NeedsYou"]],
            ),
            (
                "a machine says nothing until primed",
                &[
                    &[("box", "a", rests)],
                    &[("box", "a", asks)],
                    &[("box", "a", rests)],
                    &[("box", "a", asks)],
                    &[("box", "a", asks), ("box", "b", asks)],
                ],
                3,
                &[&[], &[], &[], &[], &["b NeedsYou"]],
            ),
        ];
        check(cases);
    }

    /// Whom a turn's end is news to decides whether it calls: once, when it
    /// first is news to the user, and though another turn follows a
    /// person's before any row said it ended.
    #[test]
    fn a_turns_end_calls_once_it_is_news_to_the_user() {
        use Audience::{Person, PersonLater, Starter};
        let by = PromptedBy::Agent;
        // The person's turn ended, and an open session's row says the next
        // before the jobs do.
        let next_begins = look(None, Some(PromptedBy::Person), Some(1), Person);
        let left_work = Look {
            background: true,
            ..next_begins
        };
        let cases: &[Case<'_>] = &[
            (
                "Done once its agents rest, and not again as they work and rest",
                &[
                    &[("local", "a", works(by))],
                    &[("local", "a", done(by, 1, PersonLater))],
                    &[("local", "a", done(by, 1, Person))],
                    &[("local", "a", done(by, 1, PersonLater))],
                    &[("local", "a", done(by, 1, Person))],
                    &[("local", "a", done(by, 2, Person))],
                ],
                0,
                &[&[], &[], &["a Done"], &[], &[], &["a Done"]],
            ),
            (
                "its starter's to hear of, and then without a starter",
                &[
                    &[("local", "a", works(by))],
                    &[("local", "a", done(by, 1, Starter))],
                    &[("local", "a", done(by, 1, Person))],
                ],
                0,
                &[&[], &[], &[]],
            ),
            (
                "a report's turn starts as the person's ends",
                &[
                    &[("local", "a", works(PromptedBy::Person))],
                    &[("local", "a", works(by))],
                    &[("local", "a", done(by, 2, PersonLater))],
                ],
                0,
                &[&[], &["a Done"], &[]],
            ),
            (
                "an open session works on the next turn before the jobs say so",
                &[
                    &[("local", "a", works(PromptedBy::Person))],
                    &[("local", "a", next_begins)],
                    &[("local", "a", works(PromptedBy::Unknown))],
                ],
                0,
                &[&[], &[], &["a Done"]],
            ),
            (
                "a turn that left work running, then the one that gives its result",
                &[
                    &[("local", "a", works(PromptedBy::Person))],
                    &[("local", "a", left_work)],
                    &[("local", "a", next_begins)],
                    &[("local", "a", works(PromptedBy::Rho))],
                    &[("local", "a", done(PromptedBy::Person, 2, Person))],
                ],
                0,
                &[&[], &[], &[], &[], &["a Done"]],
            ),
            (
                "a report's turn starts after the person's ended",
                &[
                    &[("local", "a", works(PromptedBy::Person))],
                    &[("local", "a", done(PromptedBy::Person, 1, Person))],
                    &[("local", "a", works(by))],
                ],
                0,
                &[&[], &["a Done"], &[]],
            ),
        ];
        check(cases);
    }

    /// A lead's end that called as its last worker rested, but wasn't told
    /// as another started first, calls once that one rests.
    #[test]
    fn an_end_not_told_calls_again() {
        let id = key("local", "a");
        let mut watch = Watch::default();
        watch.prime(&id.machine, []);
        let calls = |watch: &mut Watch, look| watch.update([(&id, look)]).len();
        let ended = |audience| done(PromptedBy::Agent, 1, audience);
        assert_eq!(calls(&mut watch, ended(Audience::PersonLater)), 0);
        assert_eq!(calls(&mut watch, ended(Audience::Person)), 1);
        assert_eq!(calls(&mut watch, ended(Audience::PersonLater)), 0);
        watch.not_told(&id);
        assert_eq!(calls(&mut watch, ended(Audience::Person)), 1);
    }

    /// An end no row said yet calls once one does, if it may be news still:
    /// at the first look at a machine, while agents or work it left run, and
    /// after a lost connection, if it came after that look.
    #[test]
    fn an_end_no_row_said_yet_is_not_lost() {
        use Audience::{Person, PersonLater};
        let id = key("box", "a");
        let unsaid = |audience| Look {
            says: None,
            ..done(PromptedBy::Agent, 1, audience)
        };
        let left_work = Look {
            background: true,
            ..unsaid(Person)
        };
        for (case, looks) in [
            ("its agents run", &[unsaid(PersonLater)][..]),
            ("its work runs", &[left_work]),
            (
                "ended after the first look",
                &[works(PromptedBy::Agent), unsaid(Person)],
            ),
        ] {
            let mut watch = Watch::default();
            for &look in looks {
                assert_eq!(watch.update([(&id, look)]), [], "{case}");
                watch.unprime(&id.machine);
                watch.prime(&id.machine, [(&id, look)]);
            }
            let calls = watch.update([(&id, done(PromptedBy::Agent, 1, Person))]);
            assert_eq!(calls.len(), 1, "{case}");
        }
    }

    /// The end of a person's turn is news though another turn follows, unless
    /// it left work running, whose result that turn gives.
    #[test]
    fn a_persons_end_outlasts_the_next_turn_unless_it_left_work() {
        let id = key("local", "a");
        let ended = done(PromptedBy::Person, 1, Audience::Person);
        for left_work in [false, true] {
            let mut watch = Watch::default();
            watch.prime(&id.machine, []);
            let ends = Look {
                says: None,
                background: left_work,
                ..ended
            };
            assert_eq!(watch.update([(&id, ends)]), []);
            let calls = watch.update([(&id, ended)]);
            let [(_, news)] = calls.as_slice() else {
                panic!("one call: {calls:?}");
            };
            let stands = news.stands(works(PromptedBy::Rho));
            assert_eq!(stands, !left_work, "left work: {left_work}");
        }
    }

    /// A burst is one notification: it opens the first session that needs
    /// the user, else the first that failed, whatever came first.
    #[test]
    fn a_burst_opens_the_first_that_needs_the_user() {
        let called = |row: &str, call| Called {
            row: row.to_owned().into(),
            title: row.to_owned().into(),
            call,
            is_bot: false,
        };
        let one = notification(vec![called("session-local-a", Call::Done)]).expect("one");
        assert_eq!(one.tag, "session-local-a");
        let burst = notification(vec![
            called("session-local-a", Call::Done),
            called("session-box-b", Call::NeedsYou),
            called("session-local-c", Call::NeedsYou),
        ])
        .expect("one for the burst");
        assert_eq!(burst.tag, "session-box-b");
        let ended = notification(vec![
            called("session-local-a", Call::Done),
            called("session-local-d", Call::Failed),
        ])
        .expect("one for the burst");
        assert_eq!(ended.tag, "session-local-d");
        assert_eq!(notification(Vec::new()), None);
    }
}
