//! What the user reads and puts in the message with **Add to prompt**: a
//! passage of the transcript, or lines of a change or a file.
//!
//! While something is selected in a view that [`Quotes`], the message box
//! offers it as a [`chip`] at the end of its first line of text. A click, or
//! [`crate::AddToPrompt`], moves the chip over the text, where it stays with a
//! remove control. Where the right panel lies over the message box, as on a
//! phone, the panel offers it at its foot ([`render_bar`]).
//!
//! Text that reaches the chip fades out under it, but the cursor never goes
//! there: the offer then waits over the text, where it would go.

mod motion;

use std::{cell::Cell, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::motion::{transition, Transition};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    tooltip::Tooltip,
    ActiveTheme as _, ElementExt as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, linear_color_stop, linear_gradient, AnyElement, App, Bounds, Context,
    DispatchPhase, Div, Entity, EntityId, Focusable as _, Hsla, InteractiveElement as _,
    IntoElement, LongPressEvent, MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Rems,
    SharedString, StatefulInteractiveElement as _, Styled, TouchDragEvent, TouchPhase, WeakEntity,
    Window,
};
use web_time::Instant;

use self::motion::{Fly, Grow};
use super::{Composer, ComposerState, LINE};
use crate::{
    design::{ghost_on_secondary, space, FINGER, TOOL},
    motion::still_entering,
    right_panel::PanelLayout,
    window_fit::Room,
    AddToPrompt,
};

/// The height of a [`chip`]: a [`TOOL`] button's.
pub(super) const CHIP: Rems = Rems(1.75);

/// The widest a chip's name gets: a file's name of 25 letters and its lines.
const NAME: Rems = Rems(13.);

/// The same in the text of a phone's message box, which leaves the text half
/// of a 390 px page.
const NAME_ON_PAGE: Rems = Rems(7.);

/// A chip's text starts this far from its edge: after its padding, its icon
/// and the gap between them.
const NAME_AT: Rems = Rems(1.875);

/// How much of a quote its tooltip shows.
const PEEK_LINES: usize = 12;

/// What a quote is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Passage,
    Lines,
}

/// Something quoted, or ready to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Quoted {
    kind: Kind,
    /// What its chip says.
    name: SharedString,
    /// What the message says, before each line is marked as quoted.
    pub(super) text: String,
    /// Why less of it is in the text than was selected.
    left_out: Option<String>,
}

impl Quoted {
    /// `text`, without the blank lines around it, named by its first words;
    /// `None` if it is blank.
    pub(crate) fn passage(text: &str) -> Option<Self> {
        /// More than fit in [`NAME`].
        const MOST_WORDS: usize = 12;
        let text = trim(text)?;
        let words: Vec<_> = text.split_whitespace().take(MOST_WORDS).collect();
        Some(Self {
            kind: Kind::Passage,
            name: words.join(" ").into(),
            text: text.to_owned(),
            left_out: None,
        })
    }

    /// `text` about a file, which `name` says the lines of.
    pub(crate) fn lines(name: String, text: String) -> Self {
        Self {
            kind: Kind::Lines,
            name: name.into(),
            text,
            left_out: None,
        }
    }

    /// Says `why` not all of what was selected is in the text, as it is added.
    pub(crate) fn leaving_out(mut self, why: String) -> Self {
        self.left_out = Some(why);
        self
    }

    /// What its chip says, for tests.
    #[cfg(test)]
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// What the message says, for tests.
    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Why less is in the text than was selected, for tests.
    #[cfg(test)]
    pub(crate) fn left_out(&self) -> Option<&str> {
        self.left_out.as_deref()
    }

    /// The start of its text, for a tooltip.
    fn peek(&self) -> SharedString {
        let mut lines = self.text.lines();
        let mut peek: Vec<_> = lines.by_ref().take(PEEK_LINES).collect();
        if lines.next().is_some() {
            peek.push("…");
        }
        peek.join("\n").into()
    }
}

/// `text` without the blank lines around it, its first line keeping its
/// indent, as code does; `None` if it is blank.
fn trim(text: &str) -> Option<&str> {
    let first = text.find(|c: char| !c.is_whitespace())?;
    let start = text[..first].rfind('\n').map_or(0, |newline| newline + 1);
    Some(text[start..].trim_end())
}

/// A view whose selection can go in a message.
pub(crate) trait Quotes: Sized + 'static {
    /// The message it goes in, unless none can be written.
    fn composer(&self, cx: &App) -> Option<Entity<ComposerState>>;

    /// What is selected now, if anything.
    fn quoted(&self, window: &mut Window, cx: &mut App) -> Option<Quoted>;

    fn deselect(&mut self, window: &mut Window, cx: &mut Context<'_, Self>);
}

/// Whether a phone's page has room for the quotes over the text.
#[derive(Clone, Copy)]
pub(super) enum ForQuotes {
    Enough,
    /// Attach counts them.
    None,
}

/// What the message box offers to add.
pub(super) struct Offer {
    by: EntityId,
    kind: Kind,
    name: SharedString,
    /// Whether it was taken back, and only fades out.
    is_gone: bool,
    /// Whether it waits over the text, as the cursor would be under it.
    is_aside: bool,
    /// Where its name was last drawn, which it leaves from as it is added.
    at: Rc<Cell<Bounds<Pixels>>>,
    /// Reads what is selected by now, as a reply still being written may have
    /// grown under it, and deselects it.
    take: Rc<Take>,
}

type Take = dyn Fn(&mut Window, &mut App) -> Option<Quoted>;
type Add = dyn Fn(&mut Window, &mut App);

/// A quote in the message.
pub(super) struct Quote {
    pub(super) id: u64,
    pub(super) quoted: Quoted,
    /// Where its name was as it was added, and when.
    from: Bounds<Pixels>,
    added: Instant,
}

impl ComposerState {
    /// Offers `quoted`, what is selected in `by`.
    pub(crate) fn offer<T: Quotes>(
        &mut self,
        by: &Entity<T>,
        quoted: &Quoted,
        cx: &mut Context<'_, Self>,
    ) {
        let same = (self.offer.take()).filter(|offer| offer.by == by.entity_id() && !offer.is_gone);
        let from = by.downgrade();
        self.offer = Some(Offer {
            by: by.entity_id(),
            kind: quoted.kind,
            name: quoted.name.clone(),
            is_gone: false,
            is_aside: same.is_some_and(|offer| offer.is_aside),
            at: Rc::default(),
            take: Rc::new(move |window, cx| {
                let from = from.upgrade()?;
                let quoted = from.update(cx, |from, cx| from.quoted(window, cx));
                from.update(cx, |from, cx| from.deselect(window, cx));
                quoted
            }),
        });
        cx.notify();
    }

    /// Takes back what `by` offers, if it does.
    pub(crate) fn take_back(&mut self, by: EntityId, cx: &mut Context<'_, Self>) {
        if !self.is_offered_by(by) {
            return;
        }
        if let Some(offer) = &mut self.offer {
            offer.is_gone = true;
            cx.notify();
        }
    }

    pub(crate) fn is_offered_by(&self, by: EntityId) -> bool {
        self.live_offer().is_some_and(|offer| offer.by == by)
    }

    /// Whether [`add_to_prompt`] has something to add.
    pub(crate) fn has_offer(&self) -> bool {
        self.live_offer().is_some()
    }

    fn live_offer(&self) -> Option<&Offer> {
        self.offer.as_ref().filter(|offer| !offer.is_gone)
    }

    fn aside(&self) -> Option<&Offer> {
        self.live_offer().filter(|offer| offer.is_aside)
    }

    /// Whether there is a row of chips over the text.
    pub(super) fn has_chips(&self) -> bool {
        !self.quotes.is_empty() || self.aside().is_some()
    }

    /// Adds `quoted`, whose name was at `from`, after any quoted already.
    fn quote(&mut self, quoted: Quoted, from: Bounds<Pixels>, cx: &mut Context<'_, Self>) {
        self.next_id += 1;
        if let Some(why) = &quoted.left_out {
            self.refusal = Some(why.clone().into());
        }
        self.quotes.push(Quote {
            id: self.next_id,
            quoted,
            from,
            added: cx.background_executor().now(),
        });
        cx.notify();
    }

    /// Moves the offer over the text if the cursor is at `chip`, where it is
    /// drawn.
    fn clear_cursor(&mut self, chip: Bounds<Pixels>, cx: &mut Context<'_, Self>) {
        // As it is drawn: at the end of a line that wraps, its place in the
        // text is the next line's start too.
        let caret = self.input.read(cx).prepaint_caret_geometry();
        let is_under = caret.is_some_and(|caret| {
            let cursor = caret.cursor_bounds();
            cursor.right() >= chip.left()
                && cursor.top() < chip.bottom()
                && cursor.bottom() > chip.top()
        });
        if let Some(offer) = self.offer.as_mut().filter(|offer| !offer.is_gone) {
            if is_under && !offer.is_aside {
                offer.is_aside = true;
                cx.notify();
            }
        }
    }
}

/// Puts what `composer` offers in its message, and the cursor in its text.
pub(crate) fn add_to_prompt(composer: &Entity<ComposerState>, window: &mut Window, cx: &mut App) {
    let offer = composer.update(cx, |state, _| state.offer.take_if(|offer| !offer.is_gone));
    let Some(offer) = offer else {
        return;
    };
    let quoted = (offer.take)(window, cx);
    composer.update(cx, |state, cx| {
        if let Some(quoted) = quoted {
            state.quote(quoted, offer.at.get(), cx);
        }
        cx.notify();
    });
    window.focus(&composer.focus_handle(cx), cx);
}

/// Offers what is selected in `from`, or takes the offer back if nothing is.
pub(crate) fn offer_selected<T: Quotes>(from: &Entity<T>, window: &mut Window, cx: &mut App) {
    let Some(composer) = from.read(cx).composer(cx) else {
        return;
    };
    let quoted = from.update(cx, |from, cx| from.quoted(window, cx));
    composer.update(cx, |state, cx| match quoted {
        Some(quoted) => state.offer(from, &quoted, cx),
        None => state.take_back(from.entity_id(), cx),
    });
}

/// Offers anew what `from` offers, as its text was replaced: it may be
/// elsewhere now, or gone.
pub(crate) fn offer_anew<T: Quotes>(from: &Entity<T>, window: &Window, cx: &mut App) {
    window.defer(
        cx,
        deferred(from.downgrade(), |from, window, cx| {
            let id = from.entity_id();
            let composer = from.read(cx).composer(cx);
            if composer.is_some_and(|composer| composer.read(cx).is_offered_by(id)) {
                offer_selected(from, window, cx);
            }
        }),
    );
}

/// [`offer_selected`], unless something else is offered.
fn offer_back<T: Quotes>(from: &Entity<T>, window: &mut Window, cx: &mut App) {
    let composer = from.read(cx).composer(cx);
    if composer.is_some_and(|composer| !composer.read(cx).has_offer()) {
        offer_selected(from, window, cx);
    }
}

/// Takes back what `from` offers once something else is selected there.
fn withdraw_changed<T: Quotes>(from: &Entity<T>, window: &mut Window, cx: &mut App) {
    let id = from.entity_id();
    let composer = (from.read(cx).composer(cx)).filter(|it| it.read(cx).is_offered_by(id));
    let Some(composer) = composer else {
        return;
    };
    let quoted = from.update(cx, |from, cx| from.quoted(window, cx));
    composer.update(cx, |state, cx| {
        let offered = state.live_offer().map(|offer| &offer.name);
        if quoted.as_ref().map(|quoted| &quoted.name) != offered {
            state.take_back(id, cx);
        }
    });
}

/// Kept for as long as what it follows is drawn.
struct Followed {
    /// Whether the pointer, or a finger, went down there and is still held.
    is_pressed: Rc<Cell<bool>>,
    /// Where it is offered.
    composer: Option<WeakEntity<ComposerState>>,
}

/// Has the message box offer what is selected in `from`, once the pointer or
/// the key that selected it is let go, and only while `from` is drawn and
/// shows the same `text`. `root` is all of `from`, and `relative`.
pub(crate) fn follow<T: Quotes>(
    root: Div,
    from: &T,
    text: &str,
    window: &mut Window,
    cx: &mut Context<'_, T>,
) -> Div {
    let id = cx.entity_id();
    let composer = from.composer(cx).map(|composer| composer.downgrade());
    let from = cx.weak_entity();
    let key = SharedString::from(format!("quotes-{id}-{text}"));
    let followed = window.use_keyed_state(key, cx, |window, cx| {
        // It may come back in sight with its selection.
        window.defer(cx, deferred(from.clone(), offer_back));
        cx.on_release(move |followed: &mut Followed, cx| {
            if let Some(composer) = followed.composer.as_ref().and_then(WeakEntity::upgrade) {
                composer.update(cx, |state, cx| state.take_back(id, cx));
            }
        })
        .detach();
        Followed {
            is_pressed: Rc::default(),
            composer: None,
        }
    });
    let is_pressed = followed.update(cx, |followed, _| {
        followed.composer = composer;
        Rc::clone(&followed.is_pressed)
    });
    let (by_key, by_modifier) = (from.clone(), from.clone());
    let presses = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| listen(&from, bounds, &is_pressed, window),
    );
    root.capture_key_up(move |_, window, cx| {
        window.defer(cx, deferred(by_key.clone(), offer_selected));
    })
    // macOS tells of no key let go while Cmd is held, as after Cmd+A.
    .on_modifiers_changed(move |_, window, cx| {
        window.defer(cx, deferred(by_modifier.clone(), offer_selected));
    })
    .child(presses.absolute().inset_0())
}

/// Runs `then` with `from`, if it is still there. Deferred, it runs once
/// every listener had the event: Kit selects in its own.
fn deferred<T: 'static>(
    from: WeakEntity<T>,
    then: fn(&Entity<T>, &mut Window, &mut App),
) -> impl FnOnce(&mut Window, &mut App) + 'static {
    move |window, cx| {
        if let Some(from) = from.upgrade() {
            then(&from, window, cx);
        }
    }
}

fn listen<T: Quotes>(
    from: &WeakEntity<T>,
    bounds: Bounds<Pixels>,
    is_pressed: &Rc<Cell<bool>>,
    window: &mut Window,
) {
    // On capture, as Kit stops some of these.
    let pressed = Rc::clone(is_pressed);
    let view = from.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            pressed.set(bounds.contains(&event.position));
            window.defer(cx, deferred(view.clone(), withdraw_changed));
        }
    });
    let pressed = Rc::clone(is_pressed);
    let view = from.clone();
    let let_go = Rc::new(move |window: &Window, cx: &mut App| {
        if pressed.take() {
            window.defer(cx, deferred(view.clone(), offer_selected));
        }
    });
    let released = Rc::clone(&let_go);
    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            released(window, cx);
        }
    });
    // A long press selects, and a drag moves an end of what it selected.
    let touched = {
        let pressed = Rc::clone(is_pressed);
        Rc::new(
            move |phase, at, window: &Window, cx: &mut App| match phase {
                TouchPhase::Started => pressed.set(bounds.contains(&at)),
                TouchPhase::Moved => {}
                TouchPhase::Ended | TouchPhase::Cancelled => let_go(window, cx),
            },
        )
    };
    let dragged = Rc::clone(&touched);
    window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            touched(event.phase, event.start_position, window, cx);
        }
    });
    window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            dragged(event.phase, event.start_position, window, cx);
        }
    });
}

/// What a chip stands on: a tint, as the message box is a surface already.
fn fill(cx: &App) -> Hsla {
    cx.theme().foreground.alpha(0.1)
}

/// `kind`'s name, cut to `most`: a file's in the middle, as it ends in the
/// lines.
fn render_name(kind: Kind, name: SharedString, most: Rems) -> Div {
    div()
        .min_w_0()
        .max_w(most)
        .truncate()
        .when(kind == Kind::Lines, Styled::text_ellipsis_middle)
        .child(name)
}

impl Offer {
    /// The chip that adds it, which `add` does.
    fn render(&self, id: &'static str, most: Rems, cx: &App, add: Rc<Add>) -> Div {
        let at = Rc::clone(&self.at);
        let name = render_name(self.kind, self.name.clone(), most)
            .on_prepaint(move |bounds, _, _| at.set(bounds));
        let button = Button::new(id)
            .custom(ghost_on_secondary(cx))
            .with_size(TOOL)
            .h(CHIP)
            .pl_2()
            .pr(Rems(0.625))
            .text_sm()
            .text_color(cx.theme().foreground)
            .icon(Icon::new(Lucide::Plus).size_4())
            .accessibility_label(format!("Add to prompt: {}", self.name))
            .tooltip_with_action("Add to prompt", &AddToPrompt, Some("RhoApp"))
            .child(name)
            .on_click(move |_, window, cx| add(window, cx));
        h_flex()
            .flex_shrink_0()
            .child(div().rounded(cx.theme().radius).bg(fill(cx)).child(button))
            // The press leaves it selected, for the click.
            .keep_text_selection("offer-keeps")
    }
}

/// `chip`, which `add` adds wherever a finger's height around it is tapped on
/// a phone's page: the text's line has no room to draw that.
fn within_reach(chip: Div, id: &'static str, window: &Window, add: Rc<Add>) -> AnyElement {
    if Room::of(window) != Room::Page {
        return chip.into_any_element();
    }
    chip.id(id)
        .min_h(FINGER)
        .occlude()
        .on_click(move |_, window, cx| add(window, cx))
        .into_any_element()
}

impl Quote {
    /// Its chip, on its way from where it was offered if it was just added.
    fn render(&self, state: &Entity<ComposerState>, window: &Window, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (id, state) = (self.id, state.clone());
        let icon = match self.quoted.kind {
            Kind::Passage => Lucide::TextQuote,
            Kind::Lines => Lucide::FileCode,
        };
        let peek = self.quoted.peek();
        let remove = Button::new(SharedString::from(format!("composer-quote-{id}-remove")))
            .custom(ghost_on_secondary(cx))
            .xsmall()
            // As much as a finger gets of the chip's height.
            .when(Room::of(window) == Room::Page, |it| it.size(CHIP))
            .icon(IconName::Close)
            .accessibility_label("Remove quote")
            .tooltip("Remove quote")
            .on_click(move |_, _, cx| state.update(cx, |state, cx| state.remove_quote(id, cx)));
        let chip = h_flex()
            .id(SharedString::from(format!("composer-quote-{id}")))
            .test_support()
            .aria_label(SharedString::from(self.quoted.text.clone()))
            .flex_shrink_0()
            .h(CHIP)
            .pl_2()
            .pr_1()
            .gap_1p5()
            .text_sm()
            .rounded(theme.radius)
            // Over the text it passes, and not only a tint of it.
            .bg(theme.secondary.blend(fill(cx)))
            .child(
                Icon::new(icon)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground),
            )
            .child(
                render_name(self.quoted.kind, self.quoted.name.clone(), NAME)
                    .id(SharedString::from(format!("composer-quote-{id}-name")))
                    .tooltip(crate::tooltip::unless_menu(move || {
                        Tooltip::new(peek.clone())
                    })),
            )
            .child(remove);
        let now = cx.background_executor().now();
        if !still_entering(now.saturating_duration_since(self.added), cx) {
            return chip.into_any_element();
        }
        Fly::new(chip, NAME_AT, self.from)
            .moving(("composer-quote-moves", id), cx)
            .into_any_element()
    }
}

impl Composer {
    /// The offer, at the end of the first line of the text it is over.
    pub(super) fn render_offer(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<impl IntoElement> {
        let is_live = {
            let state = self.state.read(cx);
            state.has_offer() && state.aside().is_none()
        };
        let fade = Transition::new(cx.theme().motion_tokens().duration_fast);
        let target = if is_live { 1. } else { 0. };
        let shown: f32 = transition("composer-offer-shown", target, fade, window, cx);
        let offer = self.state.read(cx).offer.as_ref();
        let offer = offer.filter(|offer| !offer.is_aside && (is_live || shown > 0.))?;
        let most = match Room::of(window) {
            Room::Sides => NAME,
            Room::Page => NAME_ON_PAGE,
        };
        let (state, placed) = (self.state.clone(), self.state.downgrade());
        let add: Rc<Add> = Rc::new(move |window, cx| add_to_prompt(&state, window, cx));
        let chip = offer.render("composer-offer", most, cx, Rc::clone(&add));
        let chip = within_reach(chip, "composer-offer-reach", window, add);
        let ground = cx.theme().secondary;
        Some(
            h_flex()
                .absolute()
                // Level with the first line: Kit pads the text by as much.
                .top(space::SIBLING)
                .right_0()
                .h(LINE)
                .opacity(shown)
                .child(
                    div()
                        .pl_6()
                        .bg(linear_gradient(
                            90.,
                            linear_color_stop(ground.opacity(0.), 0.),
                            linear_color_stop(ground, 0.12),
                        ))
                        .child(chip)
                        .on_prepaint(move |bounds, _, cx| {
                            // Once the text is painted, which places the cursor.
                            cx.defer(move |cx| {
                                let _ =
                                    placed.update(cx, |state, cx| state.clear_cursor(bounds, cx));
                            });
                        }),
                ),
        )
    }

    /// The quotes, and the offer while the cursor is in its place, as chips
    /// with a gap under them.
    pub(super) fn render_chips(&self, room: ForQuotes, window: &Window, cx: &App) -> Grow {
        let state = self.state.read(cx);
        let quotes = state.quotes.iter();
        let quotes = quotes.map(|quote| quote.render(&self.state, window, cx));
        let offer = state.aside().map(|offer| {
            let state = self.state.clone();
            let add = Rc::new(move |window: &mut Window, cx: &mut App| {
                add_to_prompt(&state, window, cx);
            });
            let chip = offer.render("composer-offer", NAME, cx, add);
            chip.into_any_element()
        });
        let shows = matches!(room, ForQuotes::Enough) && state.has_chips();
        let row = shows.then(|| {
            h_flex()
                .flex_wrap()
                .gap(space::PART)
                .pb(space::SIBLING)
                .children(quotes)
                .children(offer)
        });
        Grow::new("composer-quotes", row)
    }
}

/// What `composer` offers from a tab of the right panel, at the foot of the
/// panel, which lies over the message box. Adding it shuts the panel.
pub(crate) fn render_bar(composer: &Entity<ComposerState>, window: &Window, cx: &App) -> Grow {
    let state = composer.read(cx);
    let theme = cx.theme();
    let bar = state.live_offer().map(|offer| {
        let composer = composer.clone();
        let add: Rc<Add> = Rc::new(move |window, cx| {
            if PanelLayout::is_over(cx) {
                PanelLayout::toggle(cx);
            }
            add_to_prompt(&composer, window, cx);
        });
        let chip = offer.render("panel-offer", NAME, cx, Rc::clone(&add));
        let chip = within_reach(chip, "panel-offer-reach", window, add);
        h_flex()
            .w_full()
            .px_3()
            .py_0p5()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(chip)
    });
    Grow::new("panel-offer-bar", bar)
}

#[cfg(test)]
mod tests {
    use super::trim;

    /// A selection loses the blank lines around it, not the indent of its
    /// first line.
    #[test]
    fn a_quote_keeps_its_first_indent() {
        let cases = [
            ("  \n\n", None),
            ("\n  let x = 1;\n  x\n\n", Some("  let x = 1;\n  x")),
            ("plain ", Some("plain")),
        ];
        for (selected, quoted) in cases {
            assert_eq!(trim(selected), quoted, "{selected:?}");
        }
    }
}
