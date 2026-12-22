//! What a message offers to move the session's conversation along its
//! tree, as the tree's [`Marks`] say it can: on hover, or with the keyboard
//! on them ([`OnReach`]), a user message shows
//! Edit, if the person wrote it, and Rewind, if its turn took a workspace
//! checkpoint; under it, the switcher, when its prompt has other versions;
//! the last reply of
//! a turn the conversation went on past shows Continue from this reply,
//! under its time. The transcript draws them; the session view reads the
//! tree and carries out the [`Move`] a click asks for.
//!
//! A session whose runtime keeps its own conversation has no tree: its user
//! messages show Edit and Rewind greyed out, with the daemon's reason.
//!
//! While a turn runs, or until the tree is read again after it may have
//! changed, the moves wait: the hover actions hide, the switcher stays in
//! place disabled, and Continue keeps its place hidden, so no row changes
//! height as turns start and end.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window,
};

use super::MESSAGE_GROUP;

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
    fn button(
        &self,
        id: &str,
        ix: usize,
        icon: Lucide,
        tip: &'static str,
        kind: MoveKind,
    ) -> Button {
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

/// Buttons drawn only while the pointer is on the `group` they are in, or
/// the keyboard is on one of them. They keep their place while hidden.
#[derive(IntoElement)]
pub(crate) struct OnReach {
    id: SharedString,
    group: &'static str,
    /// `false` keeps them hidden whatever is on them.
    live: bool,
    buttons: AnyElement,
}

impl OnReach {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        group: &'static str,
        buttons: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            group,
            live: true,
            buttons: buttons.into_any_element(),
        }
    }
}

impl RenderOnce for OnReach {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Around the buttons, to tell when one of them has the keyboard.
        let focus = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let focused = focus.contains_focused(window, cx);
        div()
            .id(self.id)
            .test_support()
            .flex_none()
            .track_focus(&focus)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .opacity(0.)
            .when(self.live, |this| {
                this.when(focused, |this| this.opacity(1.))
                    .group_hover(self.group, |style| style.opacity(1.))
            })
            .child(self.buttons)
    }
}

/// User message `ix`'s actions, left of its time: shown while the pointer
/// is on the message, as the time is, or the keyboard is on them, and while
/// no turn runs.
pub(super) fn user_actions(ix: usize, offer: &Offer<'_>) -> Option<AnyElement> {
    (offer.moves != Moves::Waiting).then(|| {
        let buttons = h_flex()
            .gap_0p5()
            .child(offer.button(
                "edit",
                ix,
                Lucide::Pencil,
                "Edit: ask again from before this message",
                MoveKind::Edit,
            ))
            .when(offer.marks.rewinds, |this| {
                this.child(rewind_button(ix, offer))
            });
        OnReach::new(format!("user-{ix}-moves"), MESSAGE_GROUP, buttons).into_any_element()
    })
}

/// Rewind, for user message `ix`, one the person didn't write, which
/// offers no Edit: when its turn took a workspace checkpoint, and no turn
/// runs. Its row shows it as a [`OnReach`].
pub(super) fn rewind(ix: usize, offer: &Offer<'_>) -> Option<AnyElement> {
    (offer.moves != Moves::Waiting && offer.marks.rewinds)
        .then(|| rewind_button(ix, offer).into_any_element())
}

/// The Rewind button of user message `ix`.
fn rewind_button(ix: usize, offer: &Offer<'_>) -> Button {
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
    ix: usize,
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

/// Continue from this reply, for reply `ix`, under its time: shown while
/// the pointer is on the reply or the keyboard on the button, and the moves
/// take clicks. Its place stays while it hides, so the reply keeps its
/// height.
pub(super) fn continue_button(ix: usize, offer: &Offer<'_>) -> AnyElement {
    let button = offer.button(
        "continue",
        ix,
        Lucide::GitFork,
        "Continue from this reply",
        MoveKind::Continue,
    );
    OnReach {
        live: offer.moves == Moves::Live,
        ..OnReach::new(format!("reply-{ix}-moves"), MESSAGE_GROUP, button)
    }
    .into_any_element()
}
