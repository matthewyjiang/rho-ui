//! The timeline rail: the cards rho sends between two replies, such as a
//! background process that ended, a session that finished or asks, or a
//! watched pull request that changed, on a thin rail in the transcript's
//! left gutter. A card takes one row for each event it tells of (two on
//! one pull request take two), or one for its title from a rho that
//! doesn't say. The rail stops at each reply: a run of cards is one stretch
//! of it.
//!
//! A row's dot says what its event asks of the reader ([`Urgency`]): a
//! ring for news, filled when someone must act (a question, a failure), so
//! the urgency doesn't rest on color alone; its color is the event's tone
//! ([`Dot::of`] says how the two combine). A card that bundles routine news
//! with a failure draws each row as its own event. Clicking a row opens the
//! card's body under it; its pull request's chip shows the pull request,
//! and a session it is about opens from the row. Past the first
//! [`FOLD_AFTER`] rows of one run, the cards that don't need the reader
//! fold behind one row, whole: a card rho says needs the reader, as it
//! does when one of its events does, never folds, routine rows and all
//! (see [`places`]).
//!
//! A user message the person didn't write sits on the rail too, one row
//! ([`Railed::Message`]), which never folds: one another session sent
//! names it on a chip that opens it, and reads its first words in the
//! body's color, as words for the reader; one rho wrote, as when it
//! continues a turn a restart cut short, is a quiet row. Its row opens the
//! whole message under it.
//!
//! Each card is one of the transcript's rows, so only the rows near the
//! window are drawn: each draws its own stretch of the line, which meets
//! its neighbors' as the rows touch. The transcript places a run's cards
//! ([`places`]) once, when the run changes, not each frame: a folded card
//! is an empty row, so every one in view draws each frame.
//!
//! The sizes come from the C1 mockup (`wake-rail.html`) the design was
//! picked from.
//!
//! The rail and its dots are layout, drawn with GPUI's divs: GPUI Kit has
//! no timeline element.

use std::{borrow::Cow, rc::Rc};

use chrono::{DateTime, Utc};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    tag::Tag,
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled, Window,
};
use rho_ui_core::{
    DaemonId, Entry, Notice, NoticeTone, NotificationItem, NotificationOutcome,
    NotificationSubject, Origin, PullRequestId, RhoNotice, SessionId, Urgency, UserMessage,
};

use crate::{
    design::{space, Pill as _, HOVER_OPACITY},
    desktop::{self, Handed},
    on_reach::{OnReach, Reach},
    time,
    transcript::{find::Marks, Action, Ix, Keys},
    window_fit::Room,
    work::{unless_selecting, Disclosure},
};

/// How many rows of a run always show before the rest may fold. A card
/// folds whole, so the budget rounds up: a card that starts inside it
/// shows all its rows, even past it. It comes from the C1 mockup the
/// design was picked from, not from measuring real sessions: tune it once
/// leads' runs of cards are seen in use.
pub(crate) const FOLD_AFTER: usize = 4;

/// The fewest rows a fold hides: a fold row in place of one row would
/// save no room.
const FOLD_AT_LEAST: usize = 2;

/// The gutter's width, which the rail sits in.
const GUTTER: f32 = 24.;
/// The rail's distance from the gutter's left edge.
const RAIL_X: f32 = 7.;
/// A row grows past this minimum with its text and controls.
const MIN_ROW_HEIGHT: f32 = 22.;
/// The padding at each end of a row, which its hover shows. A row reaches
/// this far past the measure on both sides, so its time ends at the
/// measure's edge, where a reply's does.
const ROW_PAD: f32 = 6.;
/// A dot's diameter, and its ring's width.
const DOT: f32 = 9.;
const DOT_RING: f32 = 2.;
/// A fold row's small dots, one for each folded row up to
/// [`STACKED_DOTS`], each overlapping the next by [`STACKED_OVERLAP`]: the
/// mockup's stack, which reads as "several" without counting them.
const STACKED_DOT: f32 = 7.;
const STACKED_RING: f32 = 1.5;
const STACKED_OVERLAP: f32 = 2.;
const STACKED_DOTS: usize = 4;
/// How many kinds of outcome a fold row's tally names before it counts the
/// rest as "other": three keep the line short in the mockup's measure.
const TALLY_KINDS: usize = 3;

/// The group a card's hover shows its chevron, its links and its time
/// through.
const CARD_GROUP: &str = "rail-card";

/// The group a fold row's hover shows its time through.
const FOLD_GROUP: &str = "rail-fold";

/// What sits on the rail: a card rho sent, or a user message the person
/// didn't write.
#[derive(Clone, Debug)]
pub(crate) enum Railed<'a> {
    Card(&'a Notice),
    Message {
        message: &'a UserMessage,
        /// Who wrote it.
        origin: &'a Origin,
        /// Its first words, as plain text ([`crate::plain::lead`]).
        lead: SharedString,
        sender: Option<SharedString>,
    },
}

impl<'a> Railed<'a> {
    /// `entry` on the rail, if it sits there: a card, or a message with an
    /// origin, whose first words `lead` reads. The person's own message is
    /// a bubble; one from Discord, and how work the bot asked for ended, are
    /// blocks of their own.
    pub(crate) fn of(
        entry: &'a Entry,
        sender: impl FnOnce(&UserMessage) -> Option<SharedString>,
        lead: impl FnOnce(&UserMessage) -> SharedString,
    ) -> Option<Self> {
        match entry {
            Entry::Notice(notice) if !notice.ends_bot_approval() => Some(Self::Card(notice)),
            Entry::User(message) => message
                .origin()
                .filter(|origin| !matches!(origin, Origin::Discord(_)))
                .map(|origin| Self::Message {
                    message,
                    origin,
                    lead: lead(message),
                    sender: sender(message),
                }),
            _ => None,
        }
    }

    /// Whether it tells why rho went on to a turn of its own: a card rho
    /// sent does; a plain notice or a message doesn't.
    pub(crate) fn explains_wake(&self) -> bool {
        match self {
            Self::Card(notice) => notice.is_card(),
            Self::Message { .. } => false,
        }
    }

    /// Whether it may fold behind a run's fold row: a card unless it needs
    /// the reader. A message never does: it opens a turn, whose line
    /// would be left under the fold row.
    fn may_fold(&self) -> bool {
        match self {
            Self::Card(notice) => notice.urgency() != Urgency::NeedsYou,
            Self::Message { .. } => false,
        }
    }

    /// How many rows it draws: a card's [`rows`], or a message's one.
    fn rows(&self) -> usize {
        match self {
            Self::Card(notice) => rows(notice),
            Self::Message { .. } => 1,
        }
    }
}

/// What placing a card of a run takes: whether it may fold, and how many
/// rows it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RunCard {
    folds: bool,
    rows: usize,
}

impl RunCard {
    pub(crate) fn of(railed: &Railed<'_>) -> Self {
        Self {
            folds: railed.may_fold(),
            rows: railed.rows(),
        }
    }
}

/// How many rows `notice` draws: one per item, or its title alone from a
/// rho that doesn't say ([`Card::of`]).
fn rows(notice: &Notice) -> usize {
    notice.items().len().max(1)
}

/// The places in a run of these cards that fold behind one row: those
/// that may fold and start past the first [`FOLD_AFTER`] rows, once they
/// draw at least [`FOLD_AT_LEAST`] rows. None fold otherwise.
fn folded(cards: &[RunCard]) -> Vec<usize> {
    let (mut above, mut hidden) = (0, 0);
    let mut folds = Vec::new();
    for (at, card) in cards.iter().enumerate() {
        if above >= FOLD_AFTER && card.folds {
            folds.push(at);
            hidden += card.rows;
        }
        above += card.rows;
    }
    if hidden < FOLD_AT_LEAST {
        return Vec::new();
    }
    folds
}

/// What a card of a run draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// Its own rows.
    Card(Ends),
    /// The fold row, in place of the first card it folds: the places in the
    /// run of the cards it folds, this one first.
    Fold { ends: Ends, folded: Vec<usize> },
    /// Nothing: it is folded.
    Hidden,
}

/// Where each of a run's cards goes, while the user has the run's folded
/// cards `shown` or not: on its own rows, as the fold row, or
/// nowhere. The line stops at the last card that shows.
pub(crate) fn places(cards: &[RunCard], shown: Disclosure) -> Vec<Place> {
    let folds = if shown.is_open() {
        Vec::new()
    } else {
        folded(cards)
    };
    // The fold row shows in the first folded card's place; the rest hide.
    let hidden = |card: usize| {
        folds
            .get(1..)
            .is_some_and(|rest| rest.binary_search(&card).is_ok())
    };
    let last_shown = (0..cards.len()).rev().find(|&card| !hidden(card));
    (0..cards.len())
        .map(|at| {
            let ends = Ends {
                first: at == 0,
                last: Some(at) == last_shown,
            };
            if folds.first() == Some(&at) {
                Place::Fold {
                    ends,
                    folded: folds.clone(),
                }
            } else if hidden(at) {
                Place::Hidden
            } else {
                Place::Card(ends)
            }
        })
        .collect()
}

/// Where a card sits on its stretch of the rail: the line runs up from its
/// first dot unless it is the first card, and down from its last unless it
/// is the last shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ends {
    pub(crate) first: bool,
    pub(crate) last: bool,
}

/// What clicking a card's subject, or a link in a transcript step, opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// A pull request, in the session's Pull request surface, or at `url`
    /// once neither the session nor one under it links it.
    PullRequest { id: PullRequestId, url: String },
    /// Another session, such as one this one started.
    Session(SessionId),
    /// What was said with another session, from the entry it was opened at.
    Messages(SessionId, usize),
    /// Design trial: the story of the news of this entry.
    News(usize),
    /// Design trial: a process's output.
    Output(String),
    /// A session on a linked machine.
    SessionOn(DaemonId, SessionId),
    /// A tab of the session's browser, to show in the panel.
    BrowserTab(String),
    /// A subagent's session, with the line that names it, its title until
    /// the session says.
    Subagent {
        session: SessionId,
        title: SharedString,
    },
}

/// Opens a [`Link`]; the session view carries it out.
pub(crate) type OpenHandler = Rc<dyn Fn(&Link, &mut Window, &mut App)>;

/// Opens or closes a card's body.
pub(crate) type ToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// One row of a card: one event it tells of, or its title from a rho that
/// doesn't say; or a message's one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line<'a> {
    /// The event in words, or a message's first line.
    pub(crate) text: Cow<'a, str>,
    /// What the event asks of the reader: how loud its dot is, and its
    /// text's color.
    pub(crate) urgency: Urgency,
    /// How the event reads: its dot's color, where its urgency leaves room
    /// for one ([`Dot::of`]).
    pub(crate) tone: NoticeTone,
    /// What happened, for a fold row's tally.
    outcome: Option<NotificationOutcome>,
    /// What clicking its subject opens.
    link: Option<Link>,
    /// Who wrote it, for a message someone wrote to the reader: its words
    /// read in the body's color.
    speaker: Option<Speaker<'a>>,
}

/// Who wrote a message to the reader, as its row names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Speaker<'a> {
    /// Another session, named on a chip that opens it.
    Session { name: Cow<'a, str>, target: Link },
    /// Someone this client can't name.
    Unnamed,
}

impl<'a> Line<'a> {
    /// The row of `item`, which asks `urgency` and reads as `tone`.
    fn of(item: &'a NotificationItem, urgency: Urgency, tone: NoticeTone) -> Self {
        let link = match &item.subject {
            NotificationSubject::PullRequest { id, url } => Some(Link::PullRequest {
                id: id.clone(),
                url: url.clone(),
            }),
            NotificationSubject::Session { id } => Some(Link::Session(id.clone().into())),
            NotificationSubject::Subagent {
                session: Some(session),
                ..
            } => Some(Link::Subagent {
                session: session.clone().into(),
                title: SharedString::from(item.text.clone()),
            }),
            // A process, a workflow, a subagent with no session, or a kind
            // a newer rho adds: nothing here opens it.
            _ => None,
        };
        Self {
            text: Cow::Borrowed(&item.text),
            urgency,
            tone,
            outcome: Some(item.outcome),
            link,
            speaker: None,
        }
    }

    /// The row of a message `origin` wrote, whose first words are `lead`.
    fn of_message(origin: &'a Origin, lead: &SharedString, sender: Option<&SharedString>) -> Self {
        let rho = |text: &'static str| Self {
            text: Cow::Borrowed(text),
            urgency: Urgency::Routine,
            tone: NoticeTone::Neutral,
            outcome: None,
            link: None,
            speaker: None,
        };
        let words = |speaker| Self {
            text: Cow::Owned(lead.to_string()),
            urgency: Urgency::Notable,
            tone: NoticeTone::Accent,
            outcome: None,
            link: None,
            speaker: Some(speaker),
        };
        match origin {
            Origin::Session { id, title, on } => {
                let name = match (title, sender) {
                    (Some(title), _) => Cow::Borrowed(title.as_str()),
                    (None, Some(sender)) => Cow::Owned(sender.to_string()),
                    (None, None) => Cow::Owned(format!("Session {}", short_id(id.as_str()))),
                };
                let target = match on {
                    Some(on) => Link::SessionOn(on.clone(), id.clone()),
                    None => Link::Session(id.clone()),
                };
                words(Speaker::Session { name, target })
            }
            Origin::Rho(RhoNotice::Restart) => {
                rho("Rho restarted and continued the interrupted turn")
            }
            Origin::Rho(RhoNotice::Notification) => rho("Rho told the session what happened"),
            Origin::Rho(RhoNotice::Other) => rho("A message from Rho"),
            Origin::Other | Origin::Discord(_) => words(Speaker::Unnamed),
        }
    }

    /// Whether it is about a session, which a button opens: such a line has
    /// no chip to click.
    fn opens_session(&self) -> bool {
        matches!(self.link, Some(Link::Session(_) | Link::Subagent { .. }))
    }

    /// What its chip names: the session that sent a message, or the pull
    /// request it is about, `rho-ui#12`, as the owner is rarely what tells
    /// two apart.
    pub(crate) fn chip(&self) -> Option<String> {
        if let Some(Speaker::Session { name, .. }) = &self.speaker {
            return Some(name.to_string());
        }
        match &self.link {
            Some(Link::PullRequest { id, .. }) => Some(format!("{}#{}", id.name, id.number)),
            _ => None,
        }
    }
}

/// A card as the rail draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card<'a> {
    /// What its elements' IDs start with: `card-` and its notification's
    /// id, which stays put however often rho sends it, or its entry's [`Ix`]
    /// from a rho that sends none ([`card_key`]).
    pub(crate) key: SharedString,
    arrived: Option<DateTime<Utc>>,
    pub(crate) lines: Vec<Line<'a>>,
}

impl<'a> Card<'a> {
    /// What entry `ix` draws on the rail: a card's rows, or a message's.
    pub(crate) fn of(ix: Ix, railed: &Railed<'a>) -> Self {
        let card = match railed {
            Railed::Card(notice) => Self::of_notice(ix, notice),
            Railed::Message {
                message,
                origin,
                lead,
                sender,
            } => Self {
                key: SharedString::from(format!("message-{}", message.id())),
                arrived: message.arrived(),
                lines: vec![Line::of_message(origin, lead, sender.as_ref())],
            },
        };
        debug_assert_eq!(
            card.lines.len(),
            railed.rows(),
            "the rows the run is placed by"
        );
        card
    }

    /// Entry `ix`'s card, on [`rows`] rows.
    fn of_notice(ix: Ix, notice: &'a Notice) -> Self {
        let mut lines: Vec<Line<'a>> = notice
            .items()
            .iter()
            .map(|item| Line::of(item, notice.item_urgency(item), notice.item_tone(item)))
            .collect();
        if lines.is_empty() {
            lines.push(Line {
                text: Cow::Borrowed(notice.title()),
                urgency: notice.urgency(),
                tone: notice.tone(),
                outcome: None,
                link: None,
                speaker: None,
            });
        }
        Self {
            key: card_key(ix, notice),
            arrived: notice.arrived(),
            lines,
        }
    }
}

/// The first eight characters of a session's id, which tell sessions
/// apart as rho's own lists do.
pub(crate) fn short_id(id: &str) -> &str {
    id.char_indices().nth(8).map_or(id, |(end, _)| &id[..end])
}

/// What entry `ix`'s card's elements' IDs start with; see [`Card::key`].
fn card_key(ix: Ix, notice: &Notice) -> SharedString {
    match notice.id() {
        Some(id) => SharedString::from(format!("card-{id}")),
        None => SharedString::from(format!("card-{ix}")),
    }
}

/// What find marks in a card's row: in its chip, and in its line.
pub(crate) struct LineMarks {
    pub(crate) chip: Marks,
    pub(crate) text: Marks,
}

/// A card's rows, with what find marks in each line, and under the last,
/// while its body is open, the body.
pub(crate) struct CardRows<'a> {
    pub(crate) card: &'a Card<'a>,
    /// What marks its first row for the keyboard, which `action` opens.
    pub(crate) keys: &'a Keys,
    pub(crate) action: Action,
    /// What find marks in line `n` of the card.
    pub(crate) marks: &'a dyn Fn(usize) -> LineMarks,
    pub(crate) ends: Ends,
    pub(crate) body: Body,
    pub(crate) on_open: OpenHandler,
    /// A message's moves along the session's tree: shown on the first row
    /// as [`OnReach`], and under its rows, the switcher
    /// between its versions.
    pub(crate) moves: Option<AnyElement>,
    pub(crate) versions: Option<AnyElement>,
    /// On a phone's page most of what the rows show on hover is on a line of
    /// its own under them ([`Extras`]): the words take the width.
    pub(crate) room: Room,
}

/// A card's body, which a click on any of its rows opens or closes.
pub(crate) enum Body {
    /// The card has none.
    None,
    Shut(ToggleHandler),
    /// Open, drawn as the element.
    Open(ToggleHandler, AnyElement),
}

/// Whether a card's body is open, for its rows: the first's chevron says
/// which, and a click on any toggles it.
enum Toggle {
    None,
    Shut(ToggleHandler),
    Open(ToggleHandler),
}

impl Toggle {
    fn on_toggle(&self) -> Option<ToggleHandler> {
        match self {
            Self::None => None,
            Self::Shut(on_toggle) | Self::Open(on_toggle) => Some(Rc::clone(on_toggle)),
        }
    }
}

/// Where a card has what it shows once it is reached for: the buttons that
/// open its sessions, its moves and its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Extras {
    /// In its rows, on hover or a tap.
    InRows,
    /// On a phone's page, on a line under them ([`reach_line`]).
    Under,
}

impl CardRows<'_> {
    pub(crate) fn render(self, cx: &App) -> AnyElement {
        let Self {
            card,
            keys,
            action,
            marks,
            ends,
            body,
            on_open,
            moves,
            versions,
            room,
        } = self;
        let (toggle, detail) = match body {
            Body::None => (Toggle::None, None),
            Body::Shut(on_toggle) => (Toggle::Shut(on_toggle), None),
            Body::Open(on_toggle, detail) => (Toggle::Open(on_toggle), Some(detail)),
        };
        let reach = Reach::new(CARD_GROUP);
        // A card with nothing under it but a time keeps that in its row: a
        // line for it alone would come only with a tap, and never with a mouse.
        let opens = card.lines.iter().any(Line::opens_session);
        let extras = if room == Room::Page && (opens || !matches!(toggle, Toggle::None)) {
            Extras::Under
        } else {
            Extras::InRows
        };
        // Not while it is shut: a line that came with the tap that opens it, or
        // went with one on another card, would move the title being tapped.
        let (mut moves, under) = match (extras, &toggle) {
            (Extras::InRows, _) => (moves, None),
            (Extras::Under, Toggle::Shut(_)) => (None, None),
            (Extras::Under, _) => (None, reach_line(card, ends, &on_open, moves, cx)),
        };
        let count = card.lines.len();
        let mut rows = Vec::with_capacity(count + usize::from(detail.is_some()));
        for (n, line) in card.lines.iter().enumerate() {
            let first = n == 0;
            let last = n + 1 == count;
            let moves = if first { moves.take() } else { None };
            let row = line_row(
                card,
                n,
                line,
                marks(n),
                &toggle,
                &on_open,
                &reach,
                moves,
                extras,
                cx,
            );
            let row = match &toggle {
                Toggle::Shut(_) | Toggle::Open(_) if first => {
                    let row = row.aria_expanded(matches!(toggle, Toggle::Open(_)));
                    keys.mark(row, action, cx)
                }
                _ => row,
            };
            let line_ends = Ends {
                first: ends.first && first,
                last: ends.last && last,
            };
            let content = v_flex().flex_1().min_w_0().child(row);
            rows.push(on_rail(Some(Dot::of(line, cx)), line_ends, cx).child(content));
        }
        if let Some(detail) = detail {
            let body = v_flex()
                .id(SharedString::from(format!("{}-detail", card.key)))
                .test_support()
                .flex_1()
                .min_w_0()
                .mt_0p5()
                .mb_1p5()
                .px_2p5()
                .py_1p5()
                .border_l_2()
                .border_color(cx.theme().border)
                .rounded_r(cx.theme().radius)
                .bg(cx.theme().muted.opacity(0.3))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(detail);
            rows.push(on_rail(None, ends, cx).child(body));
        }
        let row = v_flex()
            .id(card.key.clone())
            .test_support()
            .w_full()
            .children(rows)
            .children(under)
            .children(versions);
        reach.row(card.key.clone(), row).into_any_element()
    }
}

/// On a phone's page, what `card`'s rows show on hover elsewhere, on a line
/// under them: the buttons that open its sessions, its `moves`, then its
/// time. One that opens has it only then, and one that doesn't, always: a
/// mouse has no other way to it.
fn reach_line(
    card: &Card<'_>,
    ends: Ends,
    on_open: &OpenHandler,
    moves: Option<AnyElement>,
    cx: &App,
) -> Option<AnyElement> {
    let key = &card.key;
    let opens: Vec<_> = (card.lines.iter().enumerate())
        .filter_map(|(n, line)| open_button(key, n, line, on_open))
        .collect();
    if opens.is_empty() && moves.is_none() && card.arrived.is_none() {
        return None;
    }
    let line = h_flex()
        .gap(space::SIBLING)
        .children(opens)
        .children(moves)
        .children(
            card.arrived
                .map(|at| time_label(format!("{key}-time"), Some(at), cx)),
        );
    Some(on_rail(None, ends, cx).child(line).into_any_element())
}

/// Opens the session line `n` of a card, `key`, is about, if it is about one
/// ([`Line::opens_session`]).
fn open_button(key: &str, n: usize, line: &Line<'_>, on_open: &OpenHandler) -> Option<Button> {
    let target = line.link.clone().filter(|_| line.opens_session())?;
    let on_open = Rc::clone(on_open);
    let button = Button::new(SharedString::from(format!("{key}-open-{n}")))
        .ghost()
        .xsmall()
        .label("Open session")
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_open(&target, window, cx);
        });
    Some(button)
}

/// Line `n` of `card`: its chip, its words, `moves` as a [`OnReach`], and on the
/// first, the card's time. Clicking it opens or closes the card's body.
#[expect(
    clippy::too_many_arguments,
    reason = "one row's parts, each drawn once; a struct would only name them again"
)]
fn line_row(
    card: &Card<'_>,
    n: usize,
    line: &Line<'_>,
    marks: LineMarks,
    toggle: &Toggle,
    on_open: &OpenHandler,
    reach: &Reach,
    moves: Option<AnyElement>,
    extras: Extras,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    let theme = cx.theme();
    let key = &card.key;
    // A failure, a question, or someone's words read in the body text's
    // color; the rest is muted.
    let text = if line.urgency == Urgency::NeedsYou || line.speaker.is_some() {
        theme.foreground
    } else {
        theme.muted_foreground
    };
    // Shown on hover, so a quiet row is a dot and a line.
    let on_hover = |element: Div| {
        element
            .opacity(0.)
            .group_hover(CARD_GROUP, |style| style.opacity(1.))
    };
    let chevron = match toggle {
        _ if n > 0 => None,
        Toggle::None => None,
        Toggle::Shut(_) if extras == Extras::Under => None,
        Toggle::Shut(_) => Some(on_hover(chevron(Lucide::ChevronRight, cx))),
        Toggle::Open(_) => Some(chevron(Lucide::ChevronDown, cx)),
    };
    let LineMarks {
        chip: chip_marks,
        text: text_marks,
    } = marks;
    let chip_label = line.chip();
    let chip = chip_label.as_ref().map(|label| {
        chip(
            line,
            format!("{key}-chip-{n}"),
            label,
            chip_marks,
            on_open,
            cx,
        )
    });
    let open_session = (extras == Extras::InRows)
        .then(|| open_button(key, n, line, on_open))
        .flatten()
        .map(|button| OnReach::new(format!("{key}-open-{n}-reach"), reach, button));
    let label = match &chip_label {
        Some(chip) => format!("{chip} · {}", line.text),
        None => line.text.to_string(),
    };
    row_frame(cx)
        .id(SharedString::from(format!("{key}-line-{n}")))
        .test_support()
        .aria_label(SharedString::from(label))
        .text_color(text)
        .children(chip)
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(text_marks.text(line.text.to_string(), cx)),
        )
        .children(open_session)
        .children(moves.map(|moves| {
            // Its clicks are its own, not the row's, which would open the
            // body.
            div()
                .id(SharedString::from(format!("{key}-moves")))
                .flex_none()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(OnReach::new(format!("{key}-moves-reach"), reach, moves))
        }))
        .children(chevron)
        .when(n == 0 && extras == Extras::InRows, |row| {
            let id = format!("{key}-time");
            let Toggle::None = toggle else {
                return row.child(clock(id, card.arrived, CARD_GROUP, cx));
            };
            // On a tap too: only a row that opens has another use for one.
            let time = time_label(id, card.arrived, cx);
            let time = OnReach::new(format!("{key}-time-reach"), reach, time);
            row.child(div().flex_none().ml_auto().pl_2().child(time))
        })
        .when_some(toggle.on_toggle(), |row, on_toggle| {
            row.cursor_pointer()
                .hover(|style| style.bg(hovered(cx)))
                .on_click(unless_selecting(move |_, window, cx| on_toggle(window, cx)))
        })
}

/// A line's chip, `label`, with its element ID `id`: the session that sent
/// a message, or the pull request it is about; clicking it opens that.
fn chip(
    line: &Line<'_>,
    id: String,
    label: &str,
    marks: Marks,
    on_open: &OpenHandler,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    let theme = cx.theme();
    let label = marks.text(label.to_owned(), cx);
    let tag = Tag::secondary().pill(theme).min_w_0();
    // A sender is a name, marked as a message's; a pull request, a ref.
    let (tag, target) = match &line.speaker {
        Some(Speaker::Session { target, .. }) => (
            tag.child(
                h_flex()
                    .min_w_0()
                    .gap_1()
                    .child(Icon::new(Lucide::MessageSquare).xsmall())
                    .child(div().min_w_0().truncate().child(label)),
            ),
            Some(target.clone()),
        ),
        _ => (
            tag.font_family(theme.mono_font_family.clone()).child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .child(label),
            ),
            line.link.clone(),
        ),
    };
    // Kit's Tag takes no clicks.
    let chip = div()
        .id(SharedString::from(id))
        .test_support()
        .flex_none()
        .max_w(gpui_kit::relative(0.5))
        .child(tag);
    match target {
        Some(target) => {
            let on_open = Rc::clone(on_open);
            let open = unless_selecting(move |event, window, cx| match &target {
                // As a link in a message does.
                Link::PullRequest { url, .. } if event.modifiers().modified() => {
                    desktop::hand(Handed::Page(url.clone()), cx);
                }
                target => on_open(target, window, cx),
            });
            chip.cursor_pointer()
                .hover(|style| style.opacity(HOVER_OPACITY))
                .on_click(move |event, window, cx| {
                    // The row's own click would open the body.
                    cx.stop_propagation();
                    open(event, window, cx);
                })
        }
        None => chip,
    }
}

/// A card's chevron, `icon`, faint.
fn chevron(icon: Lucide, cx: &App) -> Div {
    let icon = Icon::new(icon).xsmall().flex_none().text_color(faint(cx));
    div().flex_none().child(icon)
}

/// The row that folds a run's cards, `folded`, in place of the first,
/// whose key it takes: how many rows, a tally of what they say, and when
/// the last came. Clicking it unfolds them, and `mark` marks it for the
/// keyboard.
#[expect(
    clippy::disallowed_methods,
    reason = "the rail is drawn in pixels: its gutter, line, dots and rows"
)]
pub(crate) fn fold_row(
    folded: &[Card<'_>],
    ends: Ends,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    mark: impl FnOnce(ObservedElement<Stateful<Div>>) -> ObservedElement<Stateful<Div>>,
    cx: &App,
) -> AnyElement {
    let key = folded
        .first()
        .map_or_else(SharedString::default, |card| card.key.clone());
    let dots = folded
        .iter()
        .flat_map(|card| card.lines.iter().map(|line| Dot::of(line, cx)));
    let stack = h_flex().flex_none().children(
        dots.take(STACKED_DOTS)
            .map(|kind| dot(kind, STACKED_DOT, STACKED_RING, cx).mr(px(-STACKED_OVERLAP))),
    );
    let lines: Vec<&Line<'_>> = folded.iter().flat_map(|card| &card.lines).collect();
    let tally = tally(&lines);
    let label = if tally.is_empty() {
        format!("+{} more", lines.len())
    } else {
        format!("+{} more · {tally}", lines.len())
    };
    let last = folded.iter().filter_map(|card| card.arrived).max();
    let row = row_frame(cx)
        .id(SharedString::from(format!("rail-fold-{key}")))
        .test_support()
        .aria_label(SharedString::from(label.clone()))
        .text_color(faint(cx))
        .cursor_pointer()
        .hover(|style| style.bg(hovered(cx)))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(stack)
        .child(div().min_w_0().truncate().child(label))
        .child(clock(format!("rail-fold-{key}-time"), last, FOLD_GROUP, cx));
    on_rail(Some(Dot::Folded), ends, cx)
        .group(FOLD_GROUP)
        .child(div().flex_1().min_w_0().child(mark(row)))
        .into_any_element()
}

/// What folded rows say, counted by outcome in the order they came:
/// "2 completed, 1 with new comments". Past [`TALLY_KINDS`] kinds the rest
/// count as other; rows that don't say what happened aren't counted.
fn tally(folded: &[&Line<'_>]) -> String {
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for outcome in folded
        .iter()
        .filter_map(|line| line.outcome.and_then(outcome_words))
    {
        match kinds.iter_mut().find(|(kind, _)| *kind == outcome) {
            Some((_, count)) => *count += 1,
            None => kinds.push((outcome, 1)),
        }
    }
    let other: usize = kinds.iter().skip(TALLY_KINDS).map(|(_, count)| count).sum();
    let mut parts: Vec<String> = kinds
        .iter()
        .take(TALLY_KINDS)
        .map(|(kind, count)| format!("{count} {kind}"))
        .collect();
    if other > 0 {
        parts.push(format!("{other} other"));
    }
    parts.join(", ")
}

/// `outcome` in words that read after a count of rows, "2 failed"; none
/// for one this client doesn't know.
fn outcome_words(outcome: NotificationOutcome) -> Option<&'static str> {
    use NotificationOutcome as O;
    Some(match outcome {
        O::Update => "updated",
        O::Question => "asking",
        O::ActionRequested => "asking you to act",
        O::Running => "running",
        O::Completed => "completed",
        O::Failed => "failed",
        O::FailedToStart => "failed to start",
        O::Exited => "exited",
        O::Stopped => "stopped",
        O::Cancelled => "cancelled",
        O::TimedOut => "timed out",
        O::Interrupted => "interrupted",
        O::CutOff => "cut off",
        O::Refused => "refused",
        O::OutOfSteps => "out of steps",
        O::NewCommits => "with new commits",
        O::ChecksFailed => "with failing checks",
        O::ChecksPassed => "with passing checks",
        O::ChecksFinished => "with checks finished",
        O::NewComments => "with new comments",
        O::MergeConflict => "in conflict",
        O::Merged => "merged",
        O::Closed => "closed",
        O::WatchStopped => "no longer watched",
        O::Unreadable => "unreadable",
        // A value a newer rho adds.
        _ => return None,
    })
}

/// A row's line, card or fold, without its content: one line of small
/// text, reaching [`ROW_PAD`] past the measure on both sides for its hover.
#[expect(
    clippy::disallowed_methods,
    reason = "the rail is drawn in pixels: its gutter, line, dots and rows"
)]
fn row_frame(cx: &App) -> Div {
    h_flex()
        .min_h(px(MIN_ROW_HEIGHT))
        .gap_2()
        .px(px(ROW_PAD))
        .ml(px(-ROW_PAD))
        .mr(px(-ROW_PAD))
        .rounded(cx.theme().radius)
        .text_xs()
}

/// A clickable row's background under the pointer.
fn hovered(cx: &App) -> Hsla {
    cx.theme().muted.opacity(0.5)
}

/// A [`time_label`] at the end of its row, shown only while the pointer is on
/// its `group`.
fn clock(
    id: impl Into<SharedString>,
    at: Option<DateTime<Utc>>,
    group: &'static str,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    time_label(id, at, cx)
        .opacity(0.)
        .group_hover(group, |style| style.opacity(1.))
        .ml_auto()
        .pl_2()
}

/// A time as the rail and the messages show it, small and faint; it says it
/// in full on its own hover, and to a screen reader. Nothing for an entry
/// with no time. `id` is the element's, which its tooltip needs.
pub(crate) fn time_label(
    id: impl Into<SharedString>,
    at: Option<DateTime<Utc>>,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    div()
        .id(id.into())
        .test_support()
        .flex_none()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .children(at.map(time::clock))
        .when_some(at, |clock, at| {
            let stamp = SharedString::from(time::stamp(at));
            clock
                .aria_label(stamp.clone())
                .tooltip(move |window, cx| Tooltip::new(stamp.clone()).build(window, cx))
        })
}

/// The faint color of the rail's quiet marks and fold rows: the muted text
/// color, fainter.
fn faint(cx: &App) -> Hsla {
    cx.theme().muted_foreground.opacity(0.7)
}

/// A dot on the rail.
#[derive(Clone, Copy, Debug)]
enum Dot {
    /// News: a ring.
    Ring(Hsla),
    /// Someone must act: filled.
    Filled(Hsla),
    /// A fold row's: a dashed ring.
    Folded,
}

impl Dot {
    /// A row's dot. Its urgency says how loud it is, and its tone, which
    /// color, only where the urgency leaves room for one:
    ///
    /// - needs the reader: filled, red when its tone is an error and the
    ///   accent for any other, such as a question's warning;
    /// - worth a look: a ring in its tone's color, faint when neutral;
    /// - routine: a faint ring, whatever its tone.
    ///
    /// Its text takes the body's color when it needs the reader, and is
    /// muted otherwise ([`line_row`]).
    fn of(line: &Line<'_>, cx: &App) -> Self {
        let theme = cx.theme();
        // Kit's `info` is cyan; the design's accent is blue.
        let accent = theme.blue;
        match (line.urgency, line.tone) {
            (Urgency::NeedsYou, NoticeTone::Error) => Self::Filled(theme.danger),
            (Urgency::NeedsYou, _) => Self::Filled(accent),
            (Urgency::Notable, NoticeTone::Success) => Self::Ring(theme.success),
            (Urgency::Notable, NoticeTone::Warning) => Self::Ring(theme.warning),
            (Urgency::Notable, NoticeTone::Error) => Self::Ring(theme.danger),
            (Urgency::Notable, NoticeTone::Accent) => Self::Ring(accent),
            (Urgency::Notable, NoticeTone::Neutral) | (Urgency::Routine, _) => {
                Self::Ring(faint(cx))
            }
        }
    }
}

/// A dot `diameter` wide whose ring is `ring` wide.
#[expect(
    clippy::disallowed_methods,
    reason = "the rail is drawn in pixels: its gutter, line, dots and rows"
)]
fn dot(kind: Dot, diameter: f32, ring: f32, cx: &App) -> Div {
    let background = cx.theme().background;
    let base = div()
        .flex_none()
        .size(px(diameter))
        .rounded_full()
        .border(px(ring));
    match kind {
        Dot::Ring(color) => base.border_color(color).bg(background),
        Dot::Filled(color) => base.border_color(color).bg(color),
        Dot::Folded => base.border_dashed().border_color(faint(cx)).bg(background),
    }
}

/// Equal stretches of rail center the dot on the line beside it. An open
/// card's detail gets its own stretch down to the next card, without a dot.
#[expect(
    clippy::disallowed_methods,
    reason = "the rail is drawn in pixels: its gutter, line, dots and rows"
)]
fn on_rail(kind: Option<Dot>, ends: Ends, cx: &App) -> Div {
    let stretch = |visible| {
        div()
            .flex_1()
            .ml(px(RAIL_X))
            .w(px(1.))
            .when(visible, |line| line.bg(cx.theme().border))
    };
    let gutter = v_flex()
        .flex_none()
        .w(px(GUTTER))
        .when_some(kind, |gutter, kind| {
            gutter
                .child(stretch(!ends.first))
                .child(dot(kind, DOT, DOT_RING, cx).ml(px(RAIL_X + 0.5 - DOT / 2.)))
        })
        .child(stretch(!ends.last));
    h_flex().w_full().items_stretch().child(gutter)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card of `urgency` that draws `rows` rows.
    fn card(urgency: Urgency, rows: usize) -> RunCard {
        RunCard {
            folds: urgency != Urgency::NeedsYou,
            rows,
        }
    }

    /// The rule a run folds by: its first [`FOLD_AFTER`] rows always show,
    /// rounded up to whole cards, then cards fold whole, but only two rows
    /// or more at once, and one that needs the reader never.
    #[test]
    fn a_run_folds_its_cards_past_the_first_rows() {
        use Urgency::{NeedsYou as Act, Notable as Look, Routine as R};
        let one = |urgency| card(urgency, 1);
        let first = [one(R); FOLD_AFTER];
        let run = |rest: &[RunCard]| [&first[..], rest].concat();
        let cases: [(Vec<RunCard>, Vec<usize>); 6] = [
            (run(&[]), vec![]),
            (run(&[one(Look)]), vec![]),
            (run(&[one(Look), one(R)]), vec![FOLD_AFTER, FOLD_AFTER + 1]),
            (
                run(&[one(Act), one(Look), one(Act), one(R)]),
                vec![FOLD_AFTER + 1, FOLD_AFTER + 3],
            ),
            // Two cards of two rows fill the budget.
            (vec![card(R, 2), card(Look, 2), one(R), one(R)], vec![2, 3]),
            // The second card starts inside the budget, so it shows all
            // three rows; the third folds alone, as it draws two.
            (vec![card(R, 3), card(R, 3), card(R, 2)], vec![2]),
        ];
        for (cards, want) in cases {
            assert_eq!(folded(&cards), want, "cards {cards:?}");
        }
    }

    /// The fold row takes the first folded card's place, the rest hide,
    /// and the line stops at the last card that shows, wherever that is;
    /// unfolded, every card shows.
    #[test]
    fn the_line_stops_at_the_last_card_shown() {
        use Urgency::{NeedsYou as Act, Routine as R};
        let mut cards = vec![card(R, 1); FOLD_AFTER];
        cards.extend([R, Act, R].map(|urgency| card(urgency, 1)));
        let folded = places(&cards, Disclosure::Folded);
        let ends = |first, last| Ends { first, last };
        let mut want = vec![Place::Card(ends(true, false))];
        want.extend((1..FOLD_AFTER).map(|_| Place::Card(ends(false, false))));
        want.extend([
            Place::Fold {
                ends: ends(false, false),
                folded: vec![FOLD_AFTER, FOLD_AFTER + 2],
            },
            Place::Card(ends(false, true)),
            Place::Hidden,
        ]);
        assert_eq!(folded, want);
        assert_eq!(
            places(&cards, Disclosure::Open).last(),
            Some(&Place::Card(ends(false, true)))
        );
    }

    /// An item's subject makes its chip and what it opens: a pull request
    /// both, a session or a subagent's session a link, and anything with
    /// no session to open neither.
    #[test]
    fn an_item_reads_its_chip_and_link_off_its_subject() {
        let pr = PullRequestId::new("github.com", "o", "rho", 12);
        let session = || rho_ui_core::SessionId::from("s-2");
        let cases = [
            (
                NotificationSubject::PullRequest {
                    id: pr.clone(),
                    url: "https://github.com/o/rho/pull/12".to_owned(),
                },
                Some("rho#12"),
                Some(Link::PullRequest {
                    id: pr,
                    url: "https://github.com/o/rho/pull/12".to_owned(),
                }),
            ),
            (
                serde_json::from_value(serde_json::json!({"kind": "session", "id": "s-2"}))
                    .expect("a session subject"),
                None,
                Some(Link::Session(session())),
            ),
            (
                serde_json::from_value(
                    serde_json::json!({"kind": "subagent", "run": "r", "session": "s-2"}),
                )
                .expect("a subagent subject"),
                None,
                Some(Link::Subagent {
                    session: session(),
                    title: "done".into(),
                }),
            ),
            (
                serde_json::from_value(serde_json::json!({"kind": "subagent", "run": "r"}))
                    .expect("a subagent subject"),
                None,
                None,
            ),
            (
                serde_json::from_value(serde_json::json!({"kind": "process", "id": "p-1"}))
                    .expect("a process subject"),
                None,
                None,
            ),
        ];
        for (subject, chip, link) in cases {
            let item = serde_json::from_value::<NotificationItem>(serde_json::json!({
                "outcome": "completed", "subject": subject, "text": "done"
            }))
            .expect("an item");
            let line = Line::of(&item, Urgency::Routine, NoticeTone::Neutral);
            assert_eq!(
                (line.chip().as_deref(), line.link),
                (chip, link),
                "{subject:?}"
            );
        }
    }
}
