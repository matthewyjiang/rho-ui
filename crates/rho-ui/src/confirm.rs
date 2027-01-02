//! How dialogs open, the confirmation every question before a loss asks
//! through, and the button a dialog opens on.
//!
//! In any dialog Enter is the focused control's: it presses the button that
//! has the keyboard, and submits the field. Kit confirms a dialog on an
//! Enter its controls leave, which closes one without an `on_ok`, so each
//! dialog here opens with one that does nothing.

use std::{
    cell::Cell,
    rc::{Rc, Weak},
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::{Dialog, DialogDescription, DialogEntrance, DialogFooter, DialogId},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex, window_paddings, ActiveTheme as _, FocusableExt as _, Icon, Sizable as _,
    ThemeStyled as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, BoxShadow, Edges, FocusHandle, FontWeight, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Rems, SharedString, StatefulInteractiveElement as _,
    Styled, Window,
};

use crate::{design::space, keys, view_focus::leave_field, window_fit};

/// A dialog with a list, 544 px at 100%: room for "Keeps branch
/// rho/rho-ui-4c1be07a, with 4 commits found nowhere else" on a line.
const LIST_WIDTH_REMS: f32 = 34.;
/// How much of the window's height a list takes before it scrolls: at
/// rho-ui's least, 480 px, it leaves the title, the note and the buttons
/// their room.
const LIST_SHARE: f32 = 0.4;

/// Between a dialog's title and its body, with the 8 px Kit leaves there:
/// 16 px, more than between the groups of the body. Kit names a dialog by its
/// title only where that is plain text, so the title can't have it.
const UNDER_TITLE: Rems = space::SIBLING;

/// Opens a dialog `build` lays out, which Enter in a field or on nothing
/// leaves open. Every dialog but a [`Confirmation`] opens through this.
#[expect(
    clippy::disallowed_methods,
    reason = "the one place that opens Kit's dialogs"
)]
pub(crate) fn open_dialog(
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
) -> DialogId {
    let over = window.has_active_dialog(cx);
    let open = count_open(cx);
    let tapped = keys::raises_keyboard(window, cx);
    leave_field(window, cx);
    let unopened = Rc::new(Cell::new(None));
    let opening = Rc::clone(&unopened);
    let id = window.open_dialog(cx, move |dialog, window, cx| {
        // Held for as long as Kit keeps the dialog.
        let _ = &open;
        let dialog = build(dialog.on_ok(|_, _, _| false), window, cx);
        if let Some(itself) = opening.take() {
            keep_on_dialog(itself, window, cx);
        }
        dialog.when(over, |dialog| dims_below(dialog, window, cx))
    });
    if tapped {
        // Kit gives a dialog it opens the keyboard.
        unopened.set(window.focused(cx));
    }
    id
}

/// Leaves the keyboard on `itself`, the dialog that opens, where Kit would
/// move it on to the first control, often a search, which raises a phone's
/// keyboard. Not where the dialog chose a field itself, such as the one to
/// rename in: there the tap asked for it.
fn keep_on_dialog(itself: FocusHandle, window: &Window, cx: &mut App) {
    if !itself.is_focused(window) {
        return;
    }
    // Kit moves it once this frame is drawn, by a `defer` it asks for after
    // this one: the second goes after that.
    window.defer(cx, |window, cx| {
        window.defer(cx, move |window, cx| itself.focus(window, cx));
    });
}

/// Has `dialog` hold what `draw` draws, which gives way to a short window
/// itself, as a palette's list does. Anything else is the dialog's child:
/// Kit scrolls those, and cuts this off.
#[expect(
    clippy::disallowed_methods,
    reason = "the one place that sets a dialog's content"
)]
pub(crate) fn holding<E: IntoElement>(dialog: Dialog, draw: impl Fn() -> E + 'static) -> Dialog {
    dialog.content(move |content, _, _| content.min_h_0().child(draw()))
}

/// Has `dialog` show `body`, which Kit scrolls, under `title`. Every title
/// Kit draws is set here or in [`titled_holding`], which keep the body its
/// distance ([`UNDER_TITLE`]).
#[expect(
    clippy::disallowed_methods,
    reason = "one of the two places that set a dialog's title"
)]
pub(crate) fn titled(
    dialog: Dialog,
    title: impl Into<SharedString>,
    body: impl IntoElement,
) -> Dialog {
    dialog.title(title.into()).child(under_title(body))
}

/// [`titled`] for a body that gives way to a short window itself, as
/// [`holding`] has it.
#[expect(
    clippy::disallowed_methods,
    reason = "one of the two places that set a dialog's title"
)]
pub(crate) fn titled_holding<E: IntoElement>(
    dialog: Dialog,
    title: impl Into<SharedString>,
    draw: impl Fn() -> E + 'static,
) -> Dialog {
    dialog
        .title(title.into())
        .content(move |content, _, _| content.min_h_0().pt(UNDER_TITLE).child(draw()))
}

/// `body`, [`UNDER_TITLE`] below a dialog's title.
fn under_title(body: impl IntoElement) -> impl IntoElement {
    v_flex().w_full().pt(UNDER_TITLE).child(body)
}

/// Has `dialog`, opened over another, dim that one. GPUI Kit 1.1.0 draws a
/// dialog's backdrop under every dialog, so that it fades in (its #4497),
/// and one below a question would look as live as the question. Drop this
/// once Kit's backdrop covers the dialogs below again.
fn dims_below<D: Styled>(dialog: D, window: &Window, cx: &App) -> D {
    // A shadow, as it is drawn just under the dialog, takes no clicks, and
    // fades with it. It covers the window from wherever that is, so not where
    // the app draws the window's own shadow (GNOME on Wayland): that would
    // turn into a dark frame around the window.
    if window_paddings(window) != Edges::default() {
        return dialog;
    }
    let size = window.viewport_size();
    let mut dialog = dialog.shadow_xl();
    dialog.style().box_shadow.get_or_insert_default().push(
        BoxShadow::new(Pixels::ZERO, Pixels::ZERO, cx.theme().overlay)
            .spread_radius(size.width + size.height),
    );
    dialog
}

/// What confirming does, which its icon's and its button's colors say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stakes {
    /// Something is lost.
    Loss,
    /// Something changes, and nothing is lost.
    Change,
    /// Nothing is lost, but others can do more.
    Risk,
}

/// A question asked before something happens. It opens on Cancel, so Enter
/// straight away changes nothing; Tab reaches the button that confirms.
///
/// ```ignore
/// Confirmation {
///     icon: Lucide::Trash,
///     stakes: Stakes::Loss,
///     title: format!("Delete “{title}”?").into(),
///     consequence: "This can't be undone.".into(),
///     confirm: "Delete".into(),
/// }
/// .ask(window, cx, move |_, cx| delete(&id, cx));
/// ```
pub(crate) struct Confirmation {
    pub(crate) icon: Lucide,
    pub(crate) stakes: Stakes,
    pub(crate) title: SharedString,
    /// What is lost, or what happens.
    pub(crate) consequence: SharedString,
    /// The button that confirms: the title's verb.
    pub(crate) confirm: SharedString,
}

impl Confirmation {
    /// Asks over the window; `confirmed` runs once the user confirms and
    /// the dialog has closed. Returns the dialog, to take the question back.
    pub(crate) fn ask(
        self,
        window: &mut Window,
        cx: &mut App,
        confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
    ) -> DialogId {
        self.ask_with(Extras::default(), window, cx, confirmed)
    }

    /// Asks as [`Self::ask`] does, with `extras`.
    pub(crate) fn ask_with(
        self,
        extras: Extras,
        window: &mut Window,
        cx: &mut App,
        confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
    ) -> DialogId {
        let question = Question {
            stakes: self.stakes,
            title: self.title,
            consequence: Some(self.consequence),
            confirm: self.confirm,
            about: About::Icon {
                icon: self.icon,
                warning: extras.warning,
            },
        };
        let other = extras.other.map(|(label, chosen)| Other {
            label,
            chosen: Rc::new(Cell::new(Some(chosen))),
        });
        ask(question, other, window, cx, confirmed)
    }
}

/// What few questions have besides a [`Confirmation`].
#[derive(Default)]
pub(crate) struct Extras {
    /// Below the consequence, in the warning color.
    pub(crate) warning: Option<SharedString>,
    /// A second way to answer: a button's label, and what it does.
    pub(crate) other: Option<(SharedString, Chosen)>,
}

/// A [`Confirmation`] of losing several things at once, or one with more to
/// say than a sentence: a list of what each loses, which scrolls while the
/// buttons stay in view.
pub(crate) struct ListedLosses {
    pub(crate) title: SharedString,
    /// What is lost in all.
    pub(crate) consequence: SharedString,
    pub(crate) items: Vec<ListedLoss>,
    /// What else goes, under the list.
    pub(crate) note: Option<SharedString>,
    pub(crate) confirm: SharedString,
}

/// One thing a [`ListedLosses`] asks about.
pub(crate) struct ListedLoss {
    pub(crate) title: SharedString,
    /// Facts to know it by, at the end of the title's line.
    pub(crate) facts: SharedString,
    /// What of it is lost for good.
    pub(crate) loses: Option<SharedString>,
    /// What of it stays, or that nothing is lost.
    pub(crate) keeps: SharedString,
}

impl ListedLosses {
    /// Asks as [`Confirmation::ask`] does.
    pub(crate) fn ask(
        self,
        window: &mut Window,
        cx: &mut App,
        confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        let Self {
            title,
            consequence,
            items,
            note,
            confirm,
        } = self;
        ask(
            Question {
                stakes: Stakes::Loss,
                title,
                consequence: Some(consequence),
                confirm,
                about: About::List { items, note },
            },
            None,
            window,
            cx,
            confirmed,
        );
    }
}

/// A [`Confirmation`] of deleting something with many parts: what goes, a
/// line each, and what stays.
pub(crate) struct ListedParts {
    pub(crate) title: SharedString,
    pub(crate) deleted: Vec<(Lucide, SharedString)>,
    pub(crate) kept: SharedString,
    pub(crate) confirm: SharedString,
}

impl ListedParts {
    /// Asks as [`Confirmation::ask`] does.
    pub(crate) fn ask(
        self,
        window: &mut Window,
        cx: &mut App,
        confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        let Self {
            title,
            deleted,
            kept,
            confirm,
        } = self;
        ask(
            Question {
                stakes: Stakes::Loss,
                title,
                consequence: None,
                confirm,
                about: About::Parts { deleted, kept },
            },
            None,
            window,
            cx,
            confirmed,
        );
    }
}

/// A question whose contents, including the details being approved, scroll
/// together while the answers stay visible.
pub(crate) struct Review {
    pub(crate) stakes: Stakes,
    pub(crate) icon: Lucide,
    pub(crate) title: SharedString,
    pub(crate) confirm: SharedString,
    pub(crate) other: Option<(SharedString, Chosen)>,
}

impl Review {
    pub(crate) fn ask(
        self,
        window: &mut Window,
        cx: &mut App,
        contents: impl Fn(&Window, &App) -> gpui_kit::Div + 'static,
        confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
    ) -> DialogId {
        let question = Question {
            stakes: self.stakes,
            title: self.title,
            confirm: self.confirm,
            consequence: None,
            about: About::Review {
                icon: self.icon,
                contents: Box::new(contents),
            },
        };
        let other = self.other.map(|(label, chosen)| Other {
            label,
            chosen: Rc::new(Cell::new(Some(chosen))),
        });
        ask(question, other, window, cx, confirmed)
    }
}

type ReviewContents = Box<dyn Fn(&Window, &App) -> gpui_kit::Div>;

/// What a dialog asks, however it shows what it asks about.
struct Question {
    stakes: Stakes,
    title: SharedString,
    /// `None` where what it is about says it all.
    consequence: Option<SharedString>,
    confirm: SharedString,
    about: About,
}

/// A second answer beside the one that confirms.
struct Other {
    label: SharedString,
    chosen: Rc<Cell<Option<Chosen>>>,
}

/// What runs once a person has chosen it.
pub(crate) type Chosen = Box<dyn FnOnce(&mut Window, &mut App)>;

enum About {
    Review {
        icon: Lucide,
        contents: ReviewContents,
    },
    Icon {
        icon: Lucide,
        warning: Option<SharedString>,
    },
    List {
        items: Vec<ListedLoss>,
        note: Option<SharedString>,
    },
    Parts {
        deleted: Vec<(Lucide, SharedString)>,
        kept: SharedString,
    },
}

/// The dialogs open, which Kit doesn't tell: each holds its own and drops it
/// once closed. A question's is false from its answer on, as it fades out.
#[derive(Default)]
struct OpenDialogs(Vec<Weak<Cell<bool>>>);

impl Global for OpenDialogs {}

/// How many dialogs are open. One that opens by itself over another takes
/// the clicks meant for that one.
pub(crate) fn open_dialogs(cx: &App) -> usize {
    cx.try_global::<OpenDialogs>().map_or(0, |dialogs| {
        dialogs
            .0
            .iter()
            .filter(|dialog| dialog.upgrade().is_some_and(|open| open.get()))
            .count()
    })
}

/// Counts a dialog in [`open_dialogs`] while it holds what this returns.
fn count_open(cx: &mut App) -> Rc<Cell<bool>> {
    let open = Rc::new(Cell::new(true));
    let dialogs = &mut cx.default_global::<OpenDialogs>().0;
    dialogs.retain(|dialog| dialog.strong_count() > 0);
    dialogs.push(Rc::downgrade(&open));
    open
}

/// Opens `question` on Cancel.
#[expect(
    clippy::disallowed_methods,
    reason = "the one place that opens Kit's alert dialogs"
)]
fn ask(
    question: Question,
    other: Option<Other>,
    window: &mut Window,
    cx: &mut App,
    confirmed: impl FnOnce(&mut Window, &mut App) + 'static,
) -> DialogId {
    let cancel = cx.focus_handle();
    let opens_on = cancel.clone();
    let confirmed = Rc::new(Cell::new(Some(confirmed)));
    let over = window.has_active_dialog(cx);
    let open = count_open(cx);
    leave_field(window, cx);
    let id = window.open_alert_dialog(cx, move |alert, window, cx| {
        let confirmed = Rc::clone(&confirmed);
        let (answered, cancelled) = (Rc::clone(&open), Rc::clone(&open));
        let compact = matches!(question.about, About::Review { .. })
            && crate::window_fit::Room::of(window) == crate::window_fit::Room::Page;
        let button = |id: &'static str| {
            Button::new(id).when(compact, |button| button.with_size(crate::design::TOOL))
        };
        let (color, ok) = (cx.theme(), button("confirm-ok"));
        let (color, ok) = match question.stakes {
            Stakes::Loss => (color.danger, ok.danger()),
            Stakes::Change => (color.primary, ok.primary()),
            Stakes::Risk => (color.warning, ok.primary()),
        };
        let ok = answers(ok.label(question.confirm.clone()), answered, confirmed);
        let other = other.as_ref().map(|other| {
            let button = button("confirm-other").label(other.label.clone());
            answers(button, Rc::clone(&open), Rc::clone(&other.chosen))
        });
        let cancel = button("confirm-cancel")
            .label("Cancel")
            .on_click(move |_, window, cx| {
                cancelled.set(false);
                window.close_dialog(cx);
            });
        // Kit cuts a description off where it has no room, and scrolls a child.
        let alert = match question.consequence.clone() {
            None => alert,
            Some(says) if window_fit::is_short(window) => alert.child(
                div()
                    .id("confirm-says")
                    .test_support()
                    // It is no longer the dialog's description.
                    .aria_label(says.clone())
                    .child(DialogDescription::new().child(says)),
            ),
            Some(says) => alert.description(says),
        };
        let alert = match &question.about {
            About::Review { icon, contents } => alert
                .icon(Icon::new(*icon).text_color(color))
                .child(under_title(contents(window, cx))),
            About::Icon { icon, warning } => alert
                .icon(Icon::new(*icon).text_color(color))
                .children(warning.clone().map(|warning| {
                    div()
                        .id("confirm-warning")
                        .test_support()
                        .aria_label(warning.clone())
                        // Under the consequence: past Kit's icon and gap.
                        .pl_6()
                        .text_sm()
                        .text_color(cx.theme().warning)
                        .child(warning)
                })),
            About::List { items, note } => alert
                .width(window.rem_size() * LIST_WIDTH_REMS)
                .child(losses(items, note.as_ref(), window, cx)),
            About::Parts { deleted, kept } => alert.child(under_title(parts(deleted, kept, cx))),
        };
        alert
            .on_ok(|_, _, _| false)
            .entrance(DialogEntrance::Fade)
            .title(question.title.clone())
            .footer(
                DialogFooter::new()
                    .when(compact, |footer| footer.gap(space::PART))
                    .flex_wrap()
                    .child(opened_on(cancel, &opens_on, window, cx))
                    .children(other)
                    .child(ok),
            )
            .when(over, |alert| dims_below(alert, window, cx))
            // What little there is goes to the text.
            .when(window_fit::is_strip(window), |alert| {
                let width = window.viewport_size().width;
                alert.centered().width(width).py(space::SIBLING)
            })
    });
    cancel.focus(window, cx);
    id
}

/// `button` as an answer to the question that is `open`: it closes that and
/// runs `chosen`, once.
fn answers<F: FnOnce(&mut Window, &mut App) + 'static>(
    button: Button,
    open: Rc<Cell<bool>>,
    chosen: Rc<Cell<Option<F>>>,
) -> Button {
    button.on_click(move |click, window, cx| {
        // The second click of a double-click on what opened the dialog,
        // which may lie under this button: not an answer.
        if click.click_count() > 1 {
            return;
        }
        open.set(false);
        window.close_dialog(cx);
        if let Some(chosen) = chosen.take() {
            chosen(window, cx);
        }
    })
}

/// The lines `deleted` under their name, and what is `kept` under its own.
fn parts(deleted: &[(Lucide, SharedString)], kept: &SharedString, cx: &App) -> impl IntoElement {
    let named = |name: &'static str| {
        let name = div().text_color(cx.theme().muted_foreground).child(name);
        v_flex().gap(space::PART).child(name)
    };
    let lines = deleted.iter().enumerate().map(|(ix, (icon, line))| {
        h_flex()
            .id(("confirm-deleted", ix))
            .test_support()
            .aria_label(line.clone())
            .items_start()
            .gap(space::SIBLING)
            // As tall as its first line, to stay beside it.
            .child(h_flex().h_5().child(Icon::new(*icon).small()))
            .child(div().flex_1().min_w_0().child(line.clone()))
    });
    let kept_line = div()
        .id("confirm-kept")
        .test_support()
        .aria_label(kept.clone())
        .child(kept.clone());
    v_flex()
        .gap(space::GROUP)
        .text_sm()
        .line_height(rems(1.25))
        .children((!deleted.is_empty()).then(|| named("Deleted").children(lines)))
        .child(named("Kept").child(kept_line))
}

/// `items` in a box that scrolls past [`LIST_SHARE`] of the window, and
/// `note` under it.
fn losses(
    items: &[ListedLoss],
    note: Option<&SharedString>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let rows = items.iter().enumerate().map(|(ix, item)| {
        let spoken = [
            Some(&item.title),
            Some(&item.facts),
            item.loses.as_ref(),
            Some(&item.keeps),
        ];
        let spoken: Vec<&str> = spoken.into_iter().flatten().map(|text| &**text).collect();
        v_flex()
            .id(("confirm-item", ix))
            .test_support()
            .aria_label(spoken.join("\n"))
            .px_3()
            .py_2()
            .when(ix > 0, |row| row.border_t_1().border_color(theme.border))
            .child(
                h_flex()
                    .justify_between()
                    .gap(space::GROUP)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(item.title.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(muted)
                            .child(item.facts.clone()),
                    ),
            )
            .children(
                item.loses
                    .clone()
                    .map(|loses| div().text_color(theme.danger).child(loses)),
            )
            .child(div().text_color(muted).child(item.keeps.clone()))
    });
    v_flex()
        .gap(space::GROUP)
        .text_sm()
        .child(
            div()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .child(
                    v_flex()
                        .max_h(window.viewport_size().height * LIST_SHARE)
                        .overflow_y_scrollbar()
                        .children(rows),
                ),
        )
        .children(
            note.cloned()
                .map(|note| div().text_color(muted).child(note)),
        )
}

/// `button` as the one its dialog opens on: `focus`, which the caller
/// focuses as it opens the dialog, is its keyboard focus, and it shows that
/// it has it however the dialog was opened. Kit rings a focused button only
/// after a key press, so one opened with the mouse wouldn't say what Enter
/// does.
pub(crate) fn opened_on(
    button: Button,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let focused = focus.is_focused(window);
    let theme = cx.theme();
    // Around the button, as a button clips its children.
    div()
        .flex()
        .rounded(theme.radius)
        .child(
            button
                .track_focus(focus)
                .focus_ring(false)
                .when(focused, |button| button.border_color(theme.ring)),
        )
        .when(focused, |around| around.focus_ring_style(window, cx))
}
