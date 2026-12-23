//! Keeps text selected in the transcript as it scrolls away.
//!
//! GPUI Kit clears the window's whole selection once the text holding
//! either of its ends is no longer drawn, and copies only from texts that
//! are (`endpoint_departed` and `copy_items` in gpui-base's
//! `text_selection.rs`). The transcript's list draws only the rows in view.
//! So [`Holding`] draws the rows the two ends are in past the list's edges
//! once the list lets them go, and Copy reads the messages between them
//! ([`SessionView::selected_text`]). That is two rows at most, or three
//! during a drag ([`Holding::past_edges`]).
//!
//! Delete this once Kit keeps a selection whose ends a virtual list still
//! has, and asks the list for the text of the rows it doesn't draw. What
//! [`Holding::listen`] tells `quote.rs` then goes there.
//!
//! Kit doesn't say which texts hold the ends, so this finds them as Kit
//! does: by the pointer, over the bounds the texts were last drawn at. Only
//! Markdown texts are held. A selection that starts or ends on a tool call's
//! plain lines goes with them.

use std::{cell::RefCell, collections::BTreeSet, ops::RangeInclusive, rc::Rc};

use gpui_kit::base::{SelectableText, TextSelection};
use gpui_kit::component::{text::TextViewState, ElementExt as _, GlobalState};
use gpui_kit::{
    div, point, size, AnyElement, App, AvailableSpace, Bounds, ClipboardItem, ContentMask, Context,
    DispatchPhase, Element, ElementId, Entity, EntityId, Global, GlobalElementId, Hitbox,
    HitboxBehavior, HitboxId, InputEvent as _, InspectorElementId, IntoElement, LayoutId,
    ListOffset, LongPressEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, ScrollEvent, Styled, TouchDragEvent, TouchPhase, WeakEntity,
    Window,
};

use super::SessionView;
use crate::transcript::{pad_row, BuildItem};

/// Where the selection's ends are, and what the last frame drew.
#[derive(Default)]
pub(super) struct HeldRows {
    /// The items the list drew and where, from the top down.
    drawn: Vec<(usize, Bounds<Pixels>)>,
    /// The items drawn past its edges and at what height, from the top down.
    held: Vec<(usize, Pixels)>,
    /// Where the list is.
    area: Bounds<Pixels>,
    /// The selection's ends, for as long as Kit has them.
    ends: Option<Ends>,
    /// The ends before a Shift press, until that reaches the text to extend
    /// them. A control that stops the press loses them, as Kit's anchor.
    extended: Option<Ends>,
    /// The pointer, while a press that began a selection is held, and until
    /// the frame after shows what it selected.
    drag: Option<Drag>,
    /// Whether Kit left the selection alone at the press under way, as one
    /// on the "Add to prompt" button.
    press_kept: bool,
}

/// Where the press that began the selection was, and where it is now.
struct Ends {
    anchor: End,
    /// Where the press that made the anchor was.
    began: Began,
    cursor: End,
    reach: Reach,
    /// What was selected of the two ends' texts as the button was let go.
    /// It stays, or what is selected isn't certain any more.
    selected: [String; 2],
}

/// Where a press was, for how sure it is that Kit's anchor is this one. Kit
/// has one selection for all the window's texts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Began {
    /// On the anchor's text: a letter of it or, for an anchor, beside one.
    Text,
    /// On no letter: Kit may have taken a tool call's plain line, and a click
    /// leaves no anchor.
    Blank,
    /// Outside the transcript, which leaves no ends in it, or on a text it
    /// doesn't list.
    Elsewhere,
    /// Kit has moved an end since, or never had it: nothing is held for it.
    Moved,
}

/// What was selected once the press was let go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// Nothing: the anchor waits for a Shift+click, or the drag goes on.
    Nothing,
    /// Text of the anchor's text alone. A drag from a table cell stays here
    /// however far it goes, as Kit keeps it to the cell.
    Anchor,
    /// Another text's too, so all of those between the ends.
    Across,
}

#[derive(Clone, Copy)]
struct Drag {
    pointer: Point<Pixels>,
    began: Began,
    /// Where the list was scrolled to before a scroll the drag made or met,
    /// until the text under the pointer is selected.
    scrolled_from: Option<(usize, Pixels)>,
    /// Whether the button is up, and only the next frame is waited for.
    is_released: bool,
    /// Whether text was selected as it was let go.
    has_selected: bool,
    /// Whether a triple click began it, whose line Kit finds as it paints:
    /// let go before, what it selected isn't known yet.
    is_triple: bool,
}

impl Drag {
    const fn new(pointer: Point<Pixels>, began: Began) -> Self {
        Self {
            pointer,
            began,
            scrolled_from: None,
            is_released: false,
            has_selected: false,
            is_triple: false,
        }
    }

    /// Whether what it selected isn't known until it settles.
    const fn is_unknown(&self) -> bool {
        self.is_triple && !self.has_selected
    }
}

/// The transcript the last press was in, of those the window shows: the
/// session's and a side chat's.
struct PressedIn(Option<EntityId>);

impl Global for PressedIn {}

fn pressed_in(cx: &App) -> Option<EntityId> {
    cx.try_global::<PressedIn>()?.0
}

/// An end of the selection: the text holding it, and where in the text.
#[derive(Clone)]
struct End {
    text: Entity<TextViewState>,
    offset: Point<Pixels>,
}

impl End {
    fn position(&self, cx: &App) -> Point<Pixels> {
        self.text.read(cx).bounds().origin + self.offset
    }
}

impl Ends {
    /// What is selected of the two texts, but for white space: an empty table
    /// cell gives a space or nothing, by whether the table was painted.
    fn selected_now(&self, cx: &App) -> [String; 2] {
        [&self.anchor, &self.cursor].map(|end| {
            let text = end.text.read(cx).selected_text();
            text.split_whitespace().collect()
        })
    }
}

impl HeldRows {
    /// The list drew `item`. It draws from the top down, and starts over
    /// when a text it drew asks to be scrolled to.
    fn drew(&mut self, item: usize, bounds: Bounds<Pixels>) {
        if self.drawn.last().is_some_and(|&(last, _)| last >= item) {
            self.drawn.clear();
        }
        self.drawn.push((item, bounds));
    }

    /// The items drawn, by the list and past its edges.
    fn all_drawn(&self) -> impl Iterator<Item = usize> + '_ {
        let listed = self.drawn.iter().map(|&(item, _)| item);
        listed.chain(self.held.iter().map(|&(item, _)| item))
    }

    fn is_listed(&self, item: usize) -> bool {
        self.drawn.iter().any(|&(drawn, _)| drawn == item)
    }

    fn is_drawn(&self, item: usize) -> bool {
        self.all_drawn().any(|drawn| drawn == item)
    }

    /// The drag whose button is still down.
    fn held_drag(&mut self) -> Option<&mut Drag> {
        self.drag.as_mut().filter(|drag| !drag.is_released)
    }

    /// Whether no button is down for the selection.
    fn is_let_go(&self) -> bool {
        self.drag.is_none_or(|drag| drag.is_released)
    }

    /// Whether a drag that is over selected text.
    fn has_selected(&self) -> bool {
        self.drag.is_none()
            && self
                .ends
                .as_ref()
                .is_some_and(|ends| ends.reach != Reach::Nothing)
    }

    /// Where the list is, for what must stay inside it.
    pub(super) fn area(&self) -> Bounds<Pixels> {
        self.area
    }
}

fn is_selected(text: &Entity<TextViewState>, cx: &App) -> bool {
    !text.read(cx).selected_text().is_empty()
}

impl SessionView {
    /// The end a press or drag at `at` makes, as Kit's `endpoint` finds it:
    /// in the smallest text there, else the last that starts above, else the
    /// first. Also whether it is in that text.
    fn end_at(&self, at: Point<Pixels>, cx: &App) -> Option<(End, bool)> {
        let entries = self.loading.drawn(&self.session)?;
        let rows = self.held_rows.borrow();
        let (mut inside, mut above, mut first) = (None, None, None);
        for item in rows.all_drawn() {
            // A step's text is cut off where the step ends, not its bounds.
            let mut listed = rows.drawn.iter();
            let on_item = listed.any(|(drawn, bounds)| *drawn == item && bounds.contains(&at));
            for text in self.transcript.texts_at(item, entries) {
                let bounds = text.read(cx).bounds();
                // Never drawn, as a reply whose first paragraph is held back.
                if bounds.size.height == Pixels::ZERO {
                    continue;
                }
                let top = bounds.top();
                let area =
                    |bounds: Bounds<Pixels>| bounds.size.width * f32::from(bounds.size.height);
                if on_item
                    && bounds.contains(&at)
                    && rows.area.contains(&at)
                    && inside.is_none_or(|(_, best)| area(bounds) < area(best))
                {
                    inside = Some((text, bounds));
                }
                if top <= at.y
                    && above.is_none_or(|(_, best): (_, Bounds<Pixels>)| top > best.top())
                {
                    above = Some((text, bounds));
                }
                if first.is_none_or(|(_, best): (_, Bounds<Pixels>)| top < best.top()) {
                    first = Some((text, bounds));
                }
            }
        }
        let (text, bounds) = inside.or(above).or(first)?;
        let end = End {
            text: text.clone(),
            offset: at - bounds.origin,
        };
        Some((end, inside.is_some()))
    }

    /// Starts over at a Shift press, `drag`, if Kit did: it forgets an anchor
    /// as a dialog opens. Else it has a selection at once.
    fn start_over(&self, drag: Drag, window: &mut Window, cx: &mut Context<'_, Self>) {
        if TextSelection::has_selection(window, cx) {
            return;
        }
        let end = self.end_at(drag.pointer, cx);
        let mut rows = self.held_rows.borrow_mut();
        if let Some((ends, (cursor, _))) = rows.ends.as_mut().zip(end) {
            if ends.began == Began::Text {
                ends.anchor = cursor;
                ends.began = Began::Blank;
            }
        }
    }

    /// Begins `drag`, from the anchor there is, if any.
    fn press(&self, mut drag: Drag, cx: &Context<'_, Self>) {
        let is_over = pressed_in(cx) == Some(cx.entity_id());
        let end = self.end_at(drag.pointer, cx);
        let old = self.held_rows.borrow_mut().extended.take();
        // Kit forgets an anchor whose text isn't drawn any more. One that isn't
        // known here may still be there, and the next is no surer for it.
        let old = old.filter(|old| {
            matches!(old.began, Began::Elsewhere | Began::Moved)
                || self.any_drawn(|text| *text == old.anchor.text)
        });
        let mut rows = self.held_rows.borrow_mut();
        // Kit starts over there, even with Shift.
        if drag.began == Began::Elsewhere {
            rows.drag = Some(drag);
            return;
        }
        rows.ends = end.map(|(cursor, is_inside)| {
            // On a tool call's plain lines.
            if drag.began == Began::Text && !is_inside {
                drag.began = Began::Elsewhere;
            }
            let began = match drag.began {
                // A step's text is longer than what of it shows, so this may
                // be a press on the line of the step after.
                Began::Text if self.transcript.may_clip(&cursor.text) => Began::Blank,
                Began::Blank if is_inside && is_over && !self.transcript.may_clip(&cursor.text) => {
                    Began::Text
                }
                began => began,
            };
            let (anchor, began) =
                old.map_or_else(|| (cursor.clone(), began), |old| (old.anchor, old.began));
            Ends {
                anchor,
                began,
                cursor,
                reach: Reach::Nothing,
                selected: Default::default(),
            }
        });
        rows.drag = Some(drag);
        let is_blank = rows
            .ends
            .as_ref()
            .is_some_and(|ends| ends.began == Began::Blank);
        drop(rows);
        if is_blank && self.may_grow_at(drag.pointer) {
            self.leave_to_kit();
        }
    }

    fn drag_to(&self, at: Point<Pixels>, cx: &App) {
        if self.held_rows.borrow_mut().held_drag().is_none() {
            return;
        }
        let end = self.end_at(at, cx);
        let mut rows = self.held_rows.borrow_mut();
        if let Some((ends, (cursor, _))) = rows.ends.as_mut().zip(end) {
            ends.cursor = cursor;
        }
        if let Some(drag) = rows.held_drag() {
            drag.pointer = at;
        }
    }

    /// Ends the drag, if there is one, and gives it. Notes what it selected
    /// of its ends' texts, before anything there changes.
    fn end_drag(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> Option<Drag> {
        let at = self.held_rows.borrow_mut().held_drag()?.pointer;
        let has_selected = !TextSelection::selected_text(window, cx).trim().is_empty();
        if self.may_grow_at(at) {
            self.leave_to_kit();
        }
        let mut rows = self.held_rows.borrow_mut();
        if let Some(ends) = &mut rows.ends {
            ends.selected = ends.selected_now(cx);
        }
        let drag = rows.held_drag()?;
        drag.is_released = true;
        drag.has_selected = has_selected;
        // For the frame that settles it.
        cx.notify();
        Some(*drag)
    }

    /// Decides how far a drag that ended reaches, once that is painted, and
    /// what a triple click selected, which Kit finds only then. A press that
    /// selected nothing and was on no letter leaves no ends, as in Kit.
    fn settle_drag(&self, window: &mut Window, cx: &mut App) {
        let drag = {
            let mut rows = self.held_rows.borrow_mut();
            rows.drag.take_if(|drag| drag.is_released)
        };
        let Some(drag) = drag else {
            return;
        };
        // Without the text held above for the drag.
        window.request_animation_frame();
        let reach = if TextSelection::has_selection(window, cx) {
            self.reach(cx)
        } else {
            Reach::Nothing
        };
        let mut rows = self.held_rows.borrow_mut();
        if let Some(ends) = &mut rows.ends {
            ends.reach = reach;
            if drag.is_unknown() {
                ends.selected = ends.selected_now(cx);
            }
        }
        // Kit has no anchor left once it dropped what was selected.
        if reach == Reach::Nothing && (drag.began == Began::Blank || drag.has_selected) {
            rows.ends = None;
        }
    }

    /// Whether a drag may have an end at `at` on text the ends' texts
    /// don't show the growth of: that of a row between the cursor's and `at`.
    fn may_grow_at(&self, at: Point<Pixels>) -> bool {
        let rows = self.held_rows.borrow();
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        let cursor = rows.ends.as_ref().map(|ends| &ends.cursor.text);
        let above = rows.drawn.iter().rev();
        let mut above = above
            .skip_while(|(_, bounds)| bounds.top() > at.y)
            .map(|&(item, _)| item);
        // The cursor's own row too: a turn's steps are one.
        let mut is_past = false;
        above.any(|item| {
            let may_grow = !is_past && self.transcript.may_grow_at(item, entries);
            is_past |=
                cursor.is_some_and(|it| self.transcript.texts_at(item, entries).contains(&it));
            may_grow
        })
    }

    /// Whether something else is selected than as the drag ended: more of
    /// the ends' texts, as when one let go below a reply's last line and the
    /// reply grew, or a text not between them.
    fn has_changed(&self, cx: &App) -> Option<bool> {
        let items = self.held_items()?;
        let rows = self.held_rows.borrow();
        let ends = rows.ends.as_ref()?;
        let entries = self.loading.drawn(&self.session)?;
        let is_past = rows
            .all_drawn()
            .filter(|item| !items.contains(item))
            .flat_map(|item| self.transcript.texts_at(item, entries))
            .any(|text| is_selected(text, cx));
        Some(is_past || ends.selected != ends.selected_now(cx))
    }

    /// Leaves the selection to Kit, whose ends aren't known here, as after a
    /// touch handle's drag or the edit menu's Select All. It goes once out of
    /// view, then: held on to, it could give letters that never were selected.
    fn leave_to_kit(&self) {
        if let Some(ends) = &mut self.held_rows.borrow_mut().ends {
            ends.began = Began::Moved;
        }
    }

    /// The items the selection's ends are in, the first one first. One that
    /// the transcript has no more, as after a rewind, has none, nor has one
    /// whose ends aren't known.
    fn held_items(&self) -> Option<RangeInclusive<usize>> {
        let rows = self.held_rows.borrow();
        let ends = rows.ends.as_ref()?;
        if matches!(ends.began, Began::Elsewhere | Began::Moved) {
            return None;
        }
        let entries = self.loading.drawn(&self.session)?;
        // Among the rows drawn, nearly always: a session may have thousands
        // of messages, and this runs on every frame.
        let item_of = |text| {
            let holds = |item: &usize| self.transcript.texts_at(*item, entries).contains(&text);
            let drawn = rows.all_drawn().find(holds);
            drawn.or_else(|| self.transcript.item_of(text))
        };
        let (anchor, cursor) = (item_of(&ends.anchor.text)?, item_of(&ends.cursor.text)?);
        Some(anchor.min(cursor)..=anchor.max(cursor))
    }

    /// The text selected in the window: Kit's, but read from the messages
    /// when the selection runs past the rows that are drawn.
    pub(super) fn selected_text(&self, window: &mut Window, cx: &mut App) -> String {
        self.selected_past_view(window, cx)
            .unwrap_or_else(|| TextSelection::selected_text(window, cx))
    }

    /// [`Self::selected_text`] if some of it isn't drawn. The texts join as
    /// Kit joins them.
    pub(super) fn selected_past_view(&self, window: &mut Window, cx: &mut App) -> Option<String> {
        if !self.runs_past_view(window, cx) {
            return None;
        }
        let entries = self.loading.drawn(&self.session)?;
        let rows = self.held_rows.borrow();
        let ends = self.held_items()?;
        let (start, end) = (*ends.start(), *ends.end());
        let texts = ends.flat_map(|item| {
            // The text above that a drag holds is all selected, though Kit
            // may not have it in its order yet.
            let is_drawn = item == start || item == end || rows.is_listed(item);
            let texts = self.transcript.texts_at(item, entries).into_iter();
            texts.map(move |text| (text, is_drawn))
        });
        let texts = texts.map(|(text, is_drawn)| {
            let text = text.read(cx);
            if is_drawn {
                text.selected_text()
            } else {
                text.rendered_text().as_str().to_owned()
            }
        });
        let texts: Vec<_> = texts.filter(|text| !text.trim().is_empty()).collect();
        Some(texts.join("\n"))
    }

    /// Whether rows between the selection's ends aren't drawn, and are
    /// certain to be selected: Copy may leave text out, but never adds any.
    fn runs_past_view(&self, window: &mut Window, cx: &mut App) -> bool {
        // The window's selection may since be another panel's.
        if !TextSelection::has_selection(window, cx) {
            return false;
        }
        let rows = self.held_rows.borrow();
        if rows.is_let_go() {
            // While the list still scrolls, a text says what was selected of
            // it where it was a frame ago. Reading it anew sets that right.
            TextSelection::selected_text(window, cx);
        }
        if !self.any_drawn(|text| is_selected(text, cx)) {
            return false;
        }
        let reach = match (&rows.drag, &rows.ends) {
            (_, None) => return false,
            (Some(drag), _) if !drag.is_released => self.reach(cx),
            (_, Some(ends)) if ends.selected != ends.selected_now(cx) => return false,
            (Some(_), _) => self.reach(cx),
            (None, Some(ends)) => ends.reach,
        };
        reach == Reach::Across
            && self
                .held_items()
                .is_some_and(|mut items| items.any(|item| !rows.is_drawn(item)))
    }

    /// How far the selection goes, by the texts drawn, which the text at
    /// the pointer is among while it is dragged.
    fn reach(&self, cx: &App) -> Reach {
        if self.reaches_across(cx).unwrap_or_default() {
            Reach::Across
        } else {
            Reach::Anchor
        }
    }

    /// Whether all between the two ends is certain to be selected. `None`
    /// without two ends.
    fn reaches_across(&self, cx: &App) -> Option<bool> {
        let rows = self.held_rows.borrow();
        let ends = rows.ends.as_ref()?;
        let entries = self.loading.drawn(&self.session)?;
        let items: BTreeSet<_> = rows.all_drawn().collect();
        let texts = items.iter();
        let texts: Vec<_> = texts
            .flat_map(|&item| self.transcript.texts_at(item, entries))
            .collect();
        let place = |end: &End| texts.iter().position(|text| **text == end.text);
        let (anchor, cursor) = (place(&ends.anchor)?, place(&ends.cursor)?);
        // Those after the anchor, up to the cursor's.
        let (span, between) = if anchor < cursor {
            (anchor + 1..cursor + 1, anchor + 1..cursor)
        } else {
            (cursor..anchor, (cursor + 1).min(anchor)..anchor)
        };
        let reaches = texts[span].iter().any(|text| is_selected(text, cx));
        let is_certain = match ends.began {
            Began::Text => true,
            Began::Elsewhere | Began::Moved => false,
            // Kit's anchor is this one if the selection has no gap up to it.
            Began::Blank => {
                let is_blank = |text: &Entity<TextViewState>| {
                    text.read(cx).rendered_text().as_str().trim().is_empty()
                };
                let has_gap = |text: &Entity<TextViewState>| {
                    // One never drawn, as a reply held back, is no gap.
                    let is_shown = text.read(cx).bounds().size.height > Pixels::ZERO;
                    is_shown && !is_selected(text, cx) && !is_blank(text)
                };
                // A press below all of the anchor's letters selects none of
                // them going down, but does those of the text after.
                let is_next_selected = || {
                    let anchor = texts[anchor];
                    let from = self.transcript.item_of(anchor)?;
                    let next = (from..=*items.last()?)
                        .flat_map(|item| {
                            let texts = self.transcript.texts_at(item, entries);
                            texts.into_iter().map(move |text| (item, text))
                        })
                        .skip_while(|(_, text)| *text != anchor)
                        .skip(1)
                        .find(|(_, text)| !is_blank(text));
                    next.map(|(item, text)| items.contains(&item) && is_selected(text, cx))
                };
                (is_selected(texts[anchor], cx)
                    || (anchor < cursor && is_next_selected() == Some(true)))
                    && !texts[between].iter().any(|text| has_gap(text))
            }
        };
        Some(reaches && is_certain)
    }

    /// Whether `is` holds for a text of a drawn row, as both ends' are.
    fn any_drawn(&self, is: impl Fn(&Entity<TextViewState>) -> bool) -> bool {
        let entries = self.loading.drawn(&self.session).unwrap_or_default();
        self.held_rows.borrow().all_drawn().any(|item| {
            let mut texts = self.transcript.texts_at(item, entries).into_iter();
            texts.any(&is)
        })
    }

    /// Copies a selection that runs past the rows drawn, which Kit's own
    /// Copy would cut short. False leaves any other to Kit.
    pub(super) fn copy_past_view(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(text) = self.selected_past_view(window, cx) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text.trim().to_owned()));
        true
    }

    /// Whether any text is selected. It reads none that isn't drawn.
    pub(super) fn selects_text(&self, window: &mut Window, cx: &mut App) -> bool {
        self.runs_past_view(window, cx)
            || !TextSelection::selected_text(window, cx).trim().is_empty()
    }

    /// Where a selection's drag ended, if any of the selection is in view.
    /// None for one that began elsewhere, whose end isn't in the transcript.
    pub(super) fn selection_in_view(
        &self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<Point<Pixels>> {
        if !TextSelection::has_selection(window, cx)
            || !self.any_drawn(|text| is_selected(text, cx))
        {
            return None;
        }
        let rows = self.held_rows.borrow();
        let ends = rows.ends.as_ref()?;
        if ends.began == Began::Elsewhere || pressed_in(cx).is_some_and(|it| it != cx.entity_id()) {
            return None;
        }
        let (anchor, cursor) = (ends.anchor.position(cx), ends.cursor.position(cx));
        let (top, bottom) = (anchor.y.min(cursor.y), anchor.y.max(cursor.y));
        (top < rows.area.bottom() && bottom > rows.area.top()).then_some(cursor)
    }
}

/// Holds the rows of a view's transcript.
#[derive(Clone)]
pub(crate) struct Holder {
    view: WeakEntity<SessionView>,
    rows: Rc<RefCell<HeldRows>>,
}

impl Holder {
    pub(super) const fn new(view: WeakEntity<SessionView>, rows: Rc<RefCell<HeldRows>>) -> Self {
        Self { view, rows }
    }

    /// `row`, what the list draws for `item`, noting that it does.
    pub(crate) fn note(&self, row: impl IntoElement, item: usize) -> impl IntoElement {
        let rows = Rc::clone(&self.rows);
        // Only a row the list draws is prepainted: it measures others.
        let drew = gpui_kit::canvas(
            move |bounds, _, _| rows.borrow_mut().drew(item, bounds),
            |_, (), _, _| {},
        );
        div()
            .relative()
            .w_full()
            .child(row)
            .child(drew.absolute().inset_0())
    }

    /// `list`, whose items `build` builds, with the rows it holds.
    pub(crate) fn hold(self, build: BuildItem, list: impl IntoElement) -> impl IntoElement {
        let holding = Holding {
            view: self.view,
            rows: self.rows,
            build,
            list: list.into_any_element(),
        };
        // Else a drag into a side chat has its end there, and what is selected
        // here changes with the scroll.
        div()
            .size_full()
            .child(holding)
            .contain_text_selection("transcript-text")
    }
}

/// The transcript's list, with the rows it holds.
struct Holding {
    view: WeakEntity<SessionView>,
    rows: Rc<RefCell<HeldRows>>,
    build: BuildItem,
    list: AnyElement,
}

impl Holding {
    /// The items to draw past the list's edges, `drawn` being those
    /// it drew: the selection's ends and, while it is dragged, the nearest
    /// text above. Kit scrolls a drag only while some text is cut off at the
    /// edge, so without that text one stops in the gap between two messages.
    /// Below, [`Self::cut_off`] is that text.
    fn past_edges(
        &self,
        view: &SessionView,
        ends: &RangeInclusive<usize>,
        drawn: RangeInclusive<usize>,
    ) -> BTreeSet<usize> {
        let mut items = BTreeSet::from([*ends.start(), *ends.end()]);
        if self.rows.borrow().drag.is_some() {
            let entries = view.loading.drawn(&view.session).unwrap_or_default();
            let has_text = |item: &usize| !view.transcript.texts_at(*item, entries).is_empty();
            items.extend((0..*drawn.start()).rev().find(has_text));
        }
        items.retain(|item| !drawn.contains(item));
        items
    }

    /// A text that the lower edge of the list, which is in `area`, cuts off. A
    /// message won't do: a bubble clips its own text, and Kit then takes the
    /// edge to be where the bubble is. It is blank, which Copy leaves out.
    fn cut_off(area: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> AnyElement {
        let mut text = SelectableText::new("held-rows-edge", " ").into_any_element();
        text.layout_as_root(AvailableSpace::min_size(), window, cx);
        // Below any pointer, which would make it the selection's end.
        let below = area.bottom() + window.viewport_size().height * 1000.;
        text.prepaint_at(point(area.left(), below), window, cx);
        text
    }

    /// Lays out the rows past the list's edges.
    fn hold(&self, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Held {
        let mut held = Held::default();
        let drawn = {
            let rows = self.rows.borrow();
            rows.drawn.first().copied().zip(rows.drawn.last().copied())
        };
        let (Some(view), Some(((first, first_bounds), (last, last_bounds)))) =
            (self.view.upgrade(), drawn)
        else {
            return held;
        };
        let (items, has_more) = {
            let view = view.read(cx);
            let Some(ends) = view.held_items() else {
                return held;
            };
            let count = view.transcript.scroller().read(cx).item_count();
            (
                self.past_edges(view, &ends, first..=last),
                last + 1 < count || last_bounds.bottom() > area.bottom(),
            )
        };
        let is_dragged = self.rows.borrow().drag.is_some();
        let space = size(
            AvailableSpace::Definite(area.size.width),
            AvailableSpace::MinContent,
        );
        let lay_out = |item, window: &mut Window, cx: &mut App| {
            let row = pad_row(div().w_full()).child((self.build)(item, window, cx));
            let mut row = row.into_any_element();
            let height = row.layout_as_root(space, window, cx).height;
            (row, height)
        };
        let between = |items, cx: &App| view.read(cx).transcript.height_of(items);
        // Where the list would have them: Kit takes a letter's place in the
        // window for its place in the selection.
        let (mut next, mut y) = (first, first_bounds.top());
        for &item in items.range(..first).rev() {
            let (mut row, height) = lay_out(item, window, cx);
            y -= between(item + 1..next, cx) + height;
            next = item;
            row.prepaint_at(point(area.left(), y), window, cx);
            held.items.insert(0, (item, y));
            held.above.insert(0, row);
        }
        let (mut next, mut y) = (last + 1, last_bounds.bottom());
        for &item in items.range(next..) {
            let (mut row, height) = lay_out(item, window, cx);
            y += between(next..item, cx);
            next = item + 1;
            row.prepaint_at(point(area.left(), y), window, cx);
            held.items.push((item, y));
            held.below.push(row);
            y += height;
        }
        // At its end a list has nothing to scroll to, and would bounce.
        if is_dragged && has_more {
            held.below.push(Self::cut_off(area, window, cx));
        }
        // Nothing out of sight scrolls the transcript to itself.
        window.take_autoscroll();
        held
    }

    /// Once a scroll moved the text under a drag's pointer, selects up to
    /// the pointer again: Kit only does as the pointer moves. Called while
    /// painting: Kit's selection layer paints first and defers dropping the
    /// rows that left, which must come before the move, or it may land on
    /// one of them and lose the selection.
    fn follow_scroll(&self, window: &Window, cx: &mut App) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let ListOffset {
            item_ix,
            offset_in_item,
        } = view
            .read(cx)
            .transcript
            .scroller()
            .read(cx)
            .logical_scroll_top();
        let mut rows = self.rows.borrow_mut();
        let Some(drag) = rows.held_drag() else {
            return;
        };
        if (drag.scrolled_from.take()).is_none_or(|from| from == (item_ix, offset_in_item)) {
            return;
        }
        let moved = MouseMoveEvent {
            position: drag.pointer,
            pressed_button: Some(MouseButton::Left),
            modifiers: window.modifiers(),
        };
        window.defer(cx, move |window, cx| {
            window.dispatch_event(moved.to_platform_input(), cx);
        });
    }

    /// Forgets the ends, and takes "Add to prompt" back, once Kit dropped the
    /// selection, as it does when the text selected is replaced: a path in it
    /// became a link. One that changed since its drag ended goes too, once
    /// out of view.
    fn forget_dropped(&self, window: &mut Window, cx: &mut App) {
        let is_due = |view: &SessionView| {
            let rows = view.held_rows.borrow();
            // Select All and the button have no ends.
            rows.is_let_go() && (rows.ends.is_some() || view.offers_quote())
        };
        let Some(view) = self.view.upgrade().filter(|view| is_due(view.read(cx))) else {
            return;
        };
        window.defer(cx, move |window, cx| {
            // A press may have come since, with ends of its own.
            if !is_due(view.read(cx)) {
                return;
            }
            if view.read(cx).held_items().is_some() && TextSelection::has_selection(window, cx) {
                // From where the texts are now, before anything can copy it.
                TextSelection::selected_text(window, cx);
                let this = view.read(cx);
                let is_known = !this
                    .held_rows
                    .borrow()
                    .drag
                    .is_some_and(|it| it.is_unknown());
                if is_known && this.has_changed(cx) == Some(true) {
                    if this.held_rows.borrow().held.is_empty() {
                        this.leave_to_kit();
                    } else {
                        this.held_rows.borrow_mut().ends = None;
                        TextSelection::clear(window, cx);
                    }
                }
            }
            let has_selected = {
                let rows = view.read(cx).held_rows.borrow();
                rows.has_selected() || (rows.drag.is_none() && view.read(cx).offers_quote())
            };
            if has_selected && !TextSelection::has_selection(window, cx) {
                view.update(cx, |this, cx| {
                    this.held_rows.borrow_mut().ends = None;
                    this.dismiss_quote(cx);
                });
            }
        });
    }

    /// Follows the presses and drags that Kit selects by, and tells the view
    /// when its "Add to prompt" button is due.
    fn listen(&self, hitbox: &Hitbox, window: &mut Window) {
        let view = self.view.clone();
        let area = hitbox.id;
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            let Some(view) = view.upgrade().filter(|_| event.button == MouseButton::Left) else {
                return;
            };
            if phase == DispatchPhase::Capture {
                // Kit's own listener ran before and cleared any selection
                // that this press doesn't leave alone.
                let is_kept = TextSelection::has_selection(window, cx);
                let extends = event.click_count == 1 && event.modifiers.shift;
                {
                    let mut rows = view.read(cx).held_rows.borrow_mut();
                    rows.press_kept = is_kept;
                    if !is_kept {
                        rows.extended = rows.ends.take().filter(|_| extends);
                    }
                }
                cx.set_global(PressedIn(None));
                return;
            }
            if view.read(cx).held_rows.borrow().press_kept {
                // On the edit menu, whose Select All comes with the release.
                if TextSelection::touch_selection(window, cx).is_some() {
                    view.read(cx).leave_to_kit();
                }
                return;
            }
            let is_over = area.is_hovered(window);
            if is_over {
                cx.set_global(PressedIn(Some(view.entity_id())));
            }
            // Kit takes no press that a control keeps from the text. Text that
            // selects a word or a line by itself does the same.
            let is_control =
                event.click_count == 1 && GlobalState::is_text_selection_suppressed(cx);
            let began = if !is_over || is_control {
                Began::Elsewhere
            } else if TextSelection::is_selectable_at(event.position, window, cx) {
                Began::Text
            } else {
                Began::Blank
            };
            view.update(cx, |this, cx| {
                this.dismiss_quote(cx);
                let mut drag = Drag::new(event.position, began);
                drag.is_triple = event.click_count >= 3;
                let extends = this.held_rows.borrow().extended.is_some();
                this.press(drag, cx);
                if extends {
                    // Kit's own listener comes after this one.
                    cx.defer_in(window, move |this, window, cx| {
                        this.start_over(drag, window, cx);
                    });
                }
            });
        });
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            let Some(view) = view.upgrade().filter(|_| phase == DispatchPhase::Bubble) else {
                return;
            };
            if view.read(cx).held_rows.borrow_mut().held_drag().is_none() {
                return;
            }
            if event.pressed_button == Some(MouseButton::Left) {
                view.read(cx).drag_to(event.position, cx);
            } else {
                // Let go where the window didn't hear of it.
                view.update(cx, |this, cx| this.end_drag(window, cx));
            }
        });
        self.listen_to_touch(window);
        self.listen_to_release(area, window);
        let view = self.view.clone();
        // On capture, before the list takes the event.
        window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !area.should_handle_scroll(window) {
                return;
            }
            let _ = view.update(cx, |this, cx| {
                let top = this.transcript.scroller().read(cx).logical_scroll_top();
                if let Some(drag) = this.held_rows.borrow_mut().held_drag() {
                    drag.scrolled_from = Some((top.item_ix, top.offset_in_item));
                    return;
                }
                this.hide_quote_while_scrolling(window, cx);
            });
        });
    }

    /// Follows a long press, which selects as a drag does, and notes when a
    /// handle of what it selected is dragged.
    fn listen_to_touch(&self, window: &mut Window) {
        let view = self.view.clone();
        window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
            let Some(view) = view.upgrade().filter(|_| phase == DispatchPhase::Capture) else {
                return;
            };
            match event.phase {
                TouchPhase::Started => {
                    if TextSelection::is_selectable_at(event.start_position, window, cx) {
                        // Each transcript knows whether the letter is its own.
                        cx.set_global(PressedIn(None));
                        view.update(cx, |this, cx| {
                            {
                                let mut rows = this.held_rows.borrow_mut();
                                (rows.ends, rows.extended) = (None, None);
                            }
                            this.press(Drag::new(event.start_position, Began::Text), cx);
                        });
                    }
                }
                TouchPhase::Moved => view.read(cx).drag_to(event.position, cx),
                _ => view.update(cx, |this, cx| {
                    this.end_drag(window, cx);
                }),
            }
        });
        // On capture: Kit stops the event.
        let handle_moved = |view: WeakEntity<SessionView>| {
            move |phase: DispatchPhase, window: &Window, cx: &App| {
                let is_dragged = phase == DispatchPhase::Capture
                    && TextSelection::touch_selection(window, cx)
                        .is_some_and(|touch| touch.dragging().is_some());
                if let Some(view) = view.upgrade().filter(|_| is_dragged) {
                    view.read(cx).leave_to_kit();
                }
            }
        };
        let moved = handle_moved(self.view.clone());
        window.on_mouse_event(move |_: &TouchDragEvent, phase, window, cx| {
            moved(phase, window, cx);
        });
        let moved = handle_moved(self.view.clone());
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            moved(phase, window, cx);
        });
    }

    /// Ends the drag as the button is let go, and offers what it selected.
    fn listen_to_release(&self, area: HitboxId, window: &mut Window) {
        let view = self.view.clone();
        // On capture: a control under the pointer may stop the release.
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                return;
            }
            let is_over = area.is_hovered(window);
            let _ = view.update(cx, |this, cx| {
                // One from another transcript or panel is not ours.
                let is_ours = match this.end_drag(window, cx) {
                    Some(_) => pressed_in(cx) == Some(cx.entity_id()),
                    // On the button or the edit menu, but not on the turn rail.
                    None => {
                        is_over
                            && (this.offers_quote()
                                || TextSelection::touch_selection(window, cx).is_some())
                    }
                };
                if is_ours && this.selects_text(window, cx) {
                    this.offer_quote(Some(event.position), cx);
                }
            });
        });
    }
}

/// The rows drawn past the list's edges.
#[derive(Default)]
pub(super) struct Held {
    items: Vec<(usize, Pixels)>,
    /// Whether a row isn't where the last frame had it, with a selection.
    has_moved: bool,
    above: Vec<AnyElement>,
    below: Vec<AnyElement>,
}

impl Element for Holding {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Held);

    fn id(&self) -> Option<ElementId> {
        Some("held-rows".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.list.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let before = std::mem::take(&mut self.rows.borrow_mut().drawn);
        self.list.prepaint(window, cx);
        let mut held = window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.hold(bounds, window, cx)
        });
        {
            let mut rows = self.rows.borrow_mut();
            rows.area = bounds;
            held.has_moved =
                rows.ends.is_some() && (rows.drawn != before || rows.held != held.items);
            rows.held = std::mem::take(&mut held.items);
        }
        (hitbox, held)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        (hitbox, held): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.listen(hitbox, window);
        // In the order of the transcript, which Kit takes for the texts'.
        let mask = ContentMask { bounds };
        window.with_content_mask(Some(mask), |window| {
            for row in &mut held.above {
                row.paint(window, cx);
            }
        });
        self.list.paint(window, cx);
        window.with_content_mask(Some(mask), |window| {
            for row in &mut held.below {
                row.paint(window, cx);
            }
        });
        self.follow_scroll(window, cx);
        if held.has_moved {
            // Kit painted a text that moved by where the selection was before,
            // and one that came as not selected: the next frame has it right.
            window.request_animation_frame();
        } else {
            let _ = self
                .view
                .update(cx, |this, cx| this.settle_drag(window, cx));
        }
        self.forget_dropped(window, cx);
    }
}
