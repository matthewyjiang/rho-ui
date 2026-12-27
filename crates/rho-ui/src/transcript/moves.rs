//! What a message offers to move the session's conversation along its
//! tree, as the tree's [`Marks`] say it can: the menu of a message the
//! person wrote has Edit, and Rewind, if its turn took a workspace
//! checkpoint ([`MenuMoves`]); the card of one they didn't write has Rewind
//! alone, as a button; under a message is the switcher, when its prompt has
//! other versions; the menu of the last reply of a turn the conversation
//! went on past has Continue from this reply. The transcript draws them; the
//! session view reads the tree and carries out the [`Move`] a click asks for.
//!
//! A session whose runtime keeps its own conversation has no tree: its user
//! messages' menus show Edit and Rewind greyed out, with the daemon's reason.
//!
//! While a turn runs, or until the tree is read again after it may have
//! changed, the moves wait: the menus leave them out, and the switcher stays
//! in place disabled, so no row changes height as turns start and end.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Rems,
    SharedString, Styled as _, Window,
};

use super::Ix;

/// The most width the reason that moves are greyed out takes in a menu: it
/// wraps, rather than widen the menu past a phone's page.
const WHY_WIDTH: Rems = Rems(16.);

/// A move along the session's tree that a message's action asks for, of
/// the prompt whose user message has the ID `prompt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Move {
    pub(crate) prompt: SharedString,
    pub(crate) kind: MoveKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MoveKind {
    /// Ask the prompt again: continue from before it, with its text in the
    /// composer.
    Edit,
    /// Put back the files the prompt's turn and every later one changed,
    /// and continue from before it.
    Rewind,
    /// Continue from the end of the prompt's turn.
    Continue,
    /// Show the prompt's next older version.
    Older,
    /// Show the prompt's next newer version.
    Newer,
}

/// Carries out a [`Move`]; the session view owns the tree.
pub(crate) type MoveHandler = Rc<dyn Fn(Move, &mut Window, &mut App)>;

/// What the session's tree lets a prompt's message do, for a prompt on the
/// conversation's current path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Marks {
    /// Which version of the prompt it is, from 0, and how many there are,
    /// when there are others.
    pub(crate) version: Option<(usize, usize)>,
    /// Its turn took a workspace checkpoint, which a rewind puts back.
    pub(crate) rewinds: bool,
    /// A later turn is on the conversation's current path, so the turn's
    /// last reply can be continued from.
    pub(crate) continues: bool,
    /// It can be edited and sent again: the person wrote it, or as far as
    /// this client knows, as it hasn't the message.
    pub(crate) edits: bool,
}

/// Whether the marks are the session's tree as the daemon has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreeRead {
    /// Read since it last may have changed: the moves take clicks.
    Current,
    /// It may have changed since: the moves stay drawn, but take no
    /// clicks until it is read again.
    Stale,
}

/// What a message offers, as drawn.
pub(super) struct Offer<'a> {
    pub(super) marks: Marks,
    /// The ID of the user message of the prompt the moves are of.
    pub(super) prompt: SharedString,
    pub(super) moves: Moves<'a>,
    pub(super) on_move: &'a MoveHandler,
}

/// Whether a message's moves take clicks now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Moves<'a> {
    /// No turn runs and the tree is as the daemon has it.
    Live,
    /// A turn runs, or the tree may have changed since it was read.
    Waiting,
    /// The session has no moves at all, as when its runtime keeps its own
    /// conversation: they show greyed out, saying why.
    Refused(&'a SharedString),
}

impl Offer<'_> {
    fn button(&self, id: &str, ix: Ix, icon: Lucide, tip: &'static str, kind: MoveKind) -> Button {
        let on_move = Rc::clone(self.on_move);
        let action = Move {
            prompt: self.prompt.clone(),
            kind,
        };
        Button::new(SharedString::from(format!("{id}-{ix}")))
            .ghost()
            .xsmall()
            .icon(icon)
            .tooltip(match self.moves {
                Moves::Refused(why) => why.clone(),
                Moves::Live | Moves::Waiting => tip.into(),
            })
            .accessibility_label(tip)
            .disabled(self.moves != Moves::Live)
            .on_click(move |_, window, cx| on_move(action.clone(), window, cx))
    }
}

/// The moves in a message's menu, under its Copy.
#[derive(Clone)]
pub(super) struct MenuMoves {
    moves: Vec<(MoveKind, &'static str, Lucide)>,
    prompt: SharedString,
    /// Why they are greyed out, if they are.
    refused: Option<SharedString>,
    on_move: MoveHandler,
}

impl MenuMoves {
    /// `moves`, of what `offer` offers, unless they wait.
    fn of(offer: &Offer<'_>, moves: Vec<(MoveKind, &'static str, Lucide)>) -> Option<Self> {
        let refused = match offer.moves {
            Moves::Live => None,
            Moves::Refused(why) => Some(why.clone()),
            Moves::Waiting => return None,
        };
        Some(Self {
            moves,
            prompt: offer.prompt.clone(),
            refused,
            on_move: Rc::clone(offer.on_move),
        })
    }

    /// Those of a message the person wrote: Edit, and Rewind when its turn
    /// took a workspace checkpoint.
    pub(super) fn of_prompt(offer: &Offer<'_>) -> Option<Self> {
        let mut moves = vec![(MoveKind::Edit, "Edit", Lucide::Pencil)];
        if offer.marks.rewinds {
            let label = "Rewind files and conversation…";
            moves.push((MoveKind::Rewind, label, Lucide::Undo2));
        }
        Self::of(offer, moves)
    }

    /// That of a turn's last reply.
    pub(super) fn of_reply(offer: &Offer<'_>) -> Option<Self> {
        let label = "Continue from this reply";
        Self::of(offer, vec![(MoveKind::Continue, label, Lucide::GitFork)])
    }

    /// `menu` with them, and why they are greyed out.
    pub(super) fn add_to(&self, menu: PopupMenu) -> PopupMenu {
        let menu = self.moves.iter().fold(menu, |menu, &(kind, label, icon)| {
            let on_move = Rc::clone(&self.on_move);
            let action = Move {
                prompt: self.prompt.clone(),
                kind,
            };
            menu.item(
                PopupMenuItem::new(label)
                    .icon(icon)
                    .disabled(self.refused.is_some())
                    .on_click(move |_, window, cx| on_move(action.clone(), window, cx)),
            )
        });
        let Some(why) = self.refused.clone() else {
            return menu;
        };
        let said = why.clone();
        let why = PopupMenuItem::element(move |_, cx| {
            div()
                .max_w(WHY_WIDTH)
                .py_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(why.clone())
        });
        menu.item(why.accessibility_label(said).disabled(true))
    }
}

/// Rewind, for user message `ix`, one the person didn't write, which
/// offers no Edit: when its turn took a workspace checkpoint, and no turn
/// runs. Its row shows it once it is reached for.
pub(super) fn rewind(ix: Ix, offer: &Offer<'_>) -> Option<AnyElement> {
    (offer.moves != Moves::Waiting && offer.marks.rewinds)
        .then(|| rewind_button(ix, offer).into_any_element())
}

/// The Rewind button of user message `ix`.
fn rewind_button(ix: Ix, offer: &Offer<'_>) -> Button {
    offer.button(
        "rewind",
        ix,
        Lucide::Undo2,
        "Rewind files and conversation to before this message",
        MoveKind::Rewind,
    )
}

/// The switcher under user message `ix`, version `at` of `of`: "‹ 2 / 3 ›",
/// its arrows showing the next older and newer versions.
pub(super) fn switcher(
    ix: Ix,
    (at, of): (usize, usize),
    offer: &Offer<'_>,
    cx: &App,
) -> AnyElement {
    let older = offer
        .button(
            "older",
            ix,
            Lucide::ChevronLeft,
            "Older version",
            MoveKind::Older,
        )
        .when(at == 0, |button| button.disabled(true));
    let newer = offer
        .button(
            "newer",
            ix,
            Lucide::ChevronRight,
            "Newer version",
            MoveKind::Newer,
        )
        .when(at + 1 == of, |button| button.disabled(true));
    h_flex()
        .w_full()
        .justify_end()
        .items_center()
        .gap_0p5()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(older)
        .child(
            div()
                .id(SharedString::from(format!("version-{ix}")))
                .test_support()
                .child(format!("{} / {of}", at + 1)),
        )
        .child(newer)
        .into_any_element()
}
