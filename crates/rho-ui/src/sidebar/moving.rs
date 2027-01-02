//! Moving a row to a place of the user's own: a lead among the leads, a bot
//! among the bots, a pinned session among the pinned ones, or one of the
//! automatic order up among them; and pinning one from its menu. What moves
//! where is [`rho_ui_core::session_list`]'s to say; this follows the pointer.
//!
//! A mouse drags a row once it has moved more than a click may
//! ([`super::press`]), and a finger once a long press moves, which until then
//! has the row's menu open. The row then hangs from the pointer, and where it
//! would land, the others make room. Letting go puts it there, wherever the
//! pointer is; Escape puts it back. Near the ends, the list scrolls.

use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{separator::Separator, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, AnyElement, App, AppContext as _, Bounds, Context, CursorStyle, DispatchPhase,
    DragMoveEvent, Empty, InteractiveElement, IntoElement, LongPressEvent, MouseButton,
    MouseUpEvent, ParentElement, Pixels, Point, Rems, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, TouchPhase, Window,
};
use web_time::Instant;

use rho_ui_core::{
    Daemon, DaemonError, KeepsOrder, Kind, NewSessionMark, RowPlace, SessionId, SessionMark,
    TurnInstant,
};

use super::{keys::RowId, now, Clock, SidebarView, GUTTER_REMS};
use crate::{
    bot::{self, BotKey},
    design::space,
    failure,
    machines::{MachineStatus, SessionKey},
    row_keys::MoveRow,
    session_list::{Elsewhere, Item, Landing, Row, Spot, Step},
};

/// How far a finger may be from where it was pressed before it moves the row
/// rather than hold its menu: GPUI's own slop for a long press.
#[expect(
    clippy::disallowed_methods,
    reason = "how far a finger strays doesn't follow the UI scale"
)]
const FINGER_STILL: Pixels = px(8.);

/// How near the list's top or bottom a row held there scrolls it.
const EDGE: Rems = rems(2.5);

/// How fast it scrolls at the very end, in rems a second: some ten rows.
const SCROLL_REMS: f32 = 30.;

/// The most time one step of the scrolling makes up for, after a slow frame.
const LONGEST_STEP: Duration = Duration::from_millis(50);

/// A row the user moves.
pub(super) enum Moving {
    Held(Held),
    /// Let go, it stays over its neighbours while they make room.
    Settling(SessionKey, Slide),
}

/// The row the user moves, which [`crate::session_list::SessionList::lifted`]
/// knows.
pub(super) struct Held {
    pointer: Point<Pixels>,
    /// Where the pointer took it.
    taken: Point<Pixels>,
    /// How far under the row's top it was taken.
    grip: Pixels,
    by: Hold,
    /// Where it was before.
    from: Spot,
    /// Why it can't land anywhere else.
    blocked: Option<SharedString>,
    /// When the list last scrolled under it.
    scrolled: Option<Instant>,
    _escape: Subscription,
}

/// The layout and the drop target change at once. Only the displaced
/// rows move, from where they were drawn when the target changed.
pub(super) struct Slide {
    from: Pixels,
    start: Instant,
}

impl Slide {
    pub(super) fn offset(&self, cx: &App) -> Pixels {
        self.from * self.remaining(cx)
    }

    fn remaining(&self, cx: &App) -> f32 {
        remaining(self.start, cx)
    }
}

/// How much is left, of one, of the motion begun at `start`.
fn remaining(start: Instant, cx: &App) -> f32 {
    let elapsed = (cx.background_executor().now()).saturating_duration_since(start);
    let motion = cx.theme().motion_tokens();
    if cx.reduce_motion() || elapsed >= motion.duration_fast {
        return 0.;
    }
    let t = elapsed.as_secs_f32() / motion.duration_fast.as_secs_f32();
    1. - motion.easing_move.sample(t)
}

/// The line under the pinned sessions while one is dragged: let go above it,
/// it is pinned.
pub(super) struct PinsEnd {
    /// How far under the top of the list's first row.
    top: Pixels,
    /// It makes way for the dragged row as the others do.
    slide: Slide,
    fade: Fade,
}

enum Fade {
    In(Instant),
    Out(Instant),
}

impl PinsEnd {
    fn opacity(&self, cx: &App) -> f32 {
        match self.fade {
            Fade::In(start) => 1. - remaining(start, cx),
            Fade::Out(start) => remaining(start, cx),
        }
    }
}

/// What holds the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    Mouse,
    Finger,
}

/// What a mouse's drag of a row carries. It draws nothing: the list draws the
/// row, held by a finger too.
#[derive(Clone, Copy)]
pub(super) struct DraggedRow;

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        Empty
    }
}

/// How the user marks a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Marking {
    As(NewSessionMark),
    /// Pinned, here among the pinned ones. For a Rho that keeps their order.
    PinnedAt(RowPlace),
    /// Here among the others, its mark as it was. For a Rho that keeps the
    /// order of all.
    At(RowPlace),
}

impl Marking {
    /// Has `daemon` save it for its session `id`.
    pub(crate) async fn save(self, daemon: &Daemon, id: &SessionId) -> Result<(), DaemonError> {
        match self {
            Self::As(mark) => daemon.mark_session(id, mark).await,
            Self::PinnedAt(place) => daemon.pin_session_at(id, place).await,
            Self::At(place) => daemon.place_session(id, place).await,
        }
    }
}

/// Pinning a session, or unpinning it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pin {
    Pin,
    Unpin,
}

impl SidebarView {
    /// Pins session `id`, on top, or unpins it.
    pub(super) fn set_pinned(&mut self, id: &SessionKey, pin: Pin, cx: &mut Context<'_, Self>) {
        match pin {
            Pin::Pin if self.cant_move(id, cx).is_none() => {
                let top = self.list.top_place(id, now());
                self.pin(id, Marking::PinnedAt(top), cx);
            }
            Pin::Pin => self.pin(id, Marking::As(NewSessionMark::Pinned), cx),
            Pin::Unpin => self.mark(vec![(id.clone(), Marking::As(NewSessionMark::Kept))], cx),
        }
    }

    /// Pins session `id` as `pin` says. Pinning a snoozed family also brings
    /// back the sessions snoozed with it, as Restore does
    /// ([`SessionList::pinned_with`]).
    fn pin(&mut self, id: &SessionKey, pin: Marking, cx: &mut Context<'_, Self>) {
        let kept = self.list.pinned_with(id).into_iter();
        let kept = kept.map(|id| (id, Marking::As(NewSessionMark::Kept)));
        let marks = std::iter::once((id.clone(), pin)).chain(kept).collect();
        self.mark(marks, cx);
    }

    /// Has a mouse drag `element`, which draws `row`, if the user can move
    /// it.
    pub(super) fn liftable<E: StatefulInteractiveElement>(
        &self,
        element: E,
        row: &Row,
        cx: &Context<'_, Self>,
    ) -> E {
        if !self.list.can_lift(row) || self.renames.iter().any(|open| open.id == row.id) {
            return element;
        }
        let view = cx.weak_entity();
        element.on_drag(DraggedRow, move |row, _, window, cx| {
            // GPUI consumes the move that starts a drag. A flick may have no second move.
            let at = window.mouse_position();
            let view = view.clone();
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |this, cx| this.drag_to(at, window, cx));
            });
            cx.new(|_| *row)
        })
    }

    /// Has `list` follow a row a mouse drags from it.
    pub(super) fn movable<E: InteractiveElement>(list: E, cx: &Context<'_, Self>) -> E {
        let drop = |this: &mut Self, at, window: &mut Window, cx: &mut Context<'_, Self>| {
            this.drag_to(at, window, cx);
            if this.held().is_some() {
                this.let_go(window, cx);
            } else {
                // It never lifted.
                this.release_press(at, cx);
            }
        };
        list.on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<DraggedRow>, window, cx| {
                this.drag_to(event.event.position, window, cx);
            }),
        )
        .on_drop(cx.listener(move |this, _: &DraggedRow, window, cx| {
            drop(this, window.mouse_position(), window, cx);
        }))
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                if this.held().is_some() {
                    drop(this, event.position, window, cx);
                }
            }),
        )
    }

    /// Has a long press on a row that then moves lift it. For the paint of a
    /// canvas in the list.
    pub(super) fn listen_for_lifts(
        cx: &Context<'_, Self>,
    ) -> impl FnOnce(Bounds<Pixels>, (), &mut Window, &mut App) + 'static {
        let view = cx.weak_entity();
        move |_, (), window, _| {
            window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = view.update(cx, |this, cx| this.long_press(event, window, cx));
                }
            });
        }
    }

    fn long_press(
        &mut self,
        event: &LongPressEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(held) = self.held() {
            if held.by != Hold::Finger {
                return;
            }
            match event.phase {
                TouchPhase::Moved => self.carry(event.position, window, cx),
                TouchPhase::Ended => {
                    self.carry(event.position, window, cx);
                    self.let_go(window, cx);
                }
                // Another press starts only if the end of the one that lifted
                // the row was lost.
                TouchPhase::Started | TouchPhase::Cancelled => self.put_back(cx),
            }
            return;
        }
        let strays = (event.position - event.start_position).magnitude() > f64::from(FINGER_STILL);
        if event.phase != TouchPhase::Moved
            || !strays
            || !self.bounds.contains(&event.start_position)
        {
            return;
        }
        // The press opened the row's menu.
        let Some(RowId::Session(id)) = self.menu_row(cx).cloned() else {
            return;
        };
        let row = self.list.row(&id);
        if !row.is_some_and(|row| self.list.can_lift(row)) {
            return;
        }
        let menu = self.menu.clone();
        menu.update(cx, |menu, cx| menu.close(window, cx));
        if self.lift(&id, event.start_position, Hold::Finger, cx, window) {
            self.carry(event.position, window, cx);
        }
    }

    /// The mouse that pressed a row drags it to `at`.
    fn drag_to(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.held().is_none() {
            let Some(pressed) = self.pressed.take_if(|pressed| !pressed.is_still(at)) else {
                return;
            };
            let RowId::Session(id) = &pressed.row else {
                return;
            };
            if !self.lift(id, pressed.at, Hold::Mouse, cx, window) {
                return;
            }
            cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
        }
        self.carry(at, window, cx);
    }

    /// Lifts the row of session `id`, taken at `at`, if the user can move it.
    fn lift(
        &mut self,
        id: &SessionKey,
        at: Point<Pixels>,
        by: Hold,
        cx: &mut Context<'_, Self>,
        window: &Window,
    ) -> bool {
        // A menu closed since the last rebuild keeps the row nowhere.
        let in_use = self.in_use(cx);
        self.list.set_in_use(in_use);
        if !self.list.lift(id, TurnInstant::now()) {
            return false;
        }
        let Some((_, from)) = self.list.lifted() else {
            return false;
        };
        let heights = self.heights(window, cx);
        let ix = self.lifted_ix().unwrap_or_default();
        let above: Pixels = heights[..ix].iter().copied().sum();
        let top = self.bounds.top() + self.scroll.offset().y + above;
        let view = cx.weak_entity();
        let escape = cx.intercept_keystrokes(move |pressed, window, cx| {
            if pressed.keystroke.key == "escape" {
                cx.stop_propagation();
                cx.stop_active_drag(window);
                let _ = view.update(cx, Self::put_back);
            }
        });
        let top = self
            .slides
            .remove(id)
            .map_or(top, |slide| top + slide.offset(cx));
        let top = match self.moving.take() {
            Some(Moving::Settling(key, slide)) if key == *id => top + slide.offset(cx),
            Some(Moving::Settling(key, slide)) => {
                self.slides.insert(key, slide);
                top
            }
            _ => top,
        };
        self.moving = Some(Moving::Held(Held {
            pointer: at,
            taken: at,
            // The list may have moved since the press.
            grip: (at.y - top).clamp(Pixels::ZERO, heights[ix]),
            by,
            from,
            blocked: self.cant_move(id, cx),
            scrolled: None,
            _escape: escape,
        }));
        self.hover = None;
        cx.notify();
        true
    }

    /// Why the row of session `id` can't be put in an order, if it can't: its
    /// Rho keeps it.
    pub(super) fn cant_move(&self, id: &SessionKey, cx: &App) -> Option<SharedString> {
        let machine = &id.machine;
        let is_lead = (self.list.row(id)).is_some_and(|row| row.kind == Kind::Lead);
        let needs = if is_lead {
            KeepsOrder::Always
        } else {
            KeepsOrder::Pinned
        };
        let machines = self.machines.read(cx);
        let label = machines.label(machine);
        match machines.status(machine) {
            Some(MachineStatus::Ready { keeps_order, .. }) if *keeps_order >= needs => None,
            Some(MachineStatus::Ready { .. }) => {
                Some(format!("Update Rho on {label} to move this").into())
            }
            _ => Some(format!("Not connected to {label}").into()),
        }
    }

    /// What holds the row the user moves, until they let it go.
    pub(super) fn held(&self) -> Option<&Held> {
        match &self.moving {
            Some(Moving::Held(held)) => Some(held),
            _ => None,
        }
    }

    /// The lifted row's item, but for one that would leave its section.
    fn lifted_ix(&self) -> Option<usize> {
        let (id, _) = self.list.lifted()?;
        self.row_index(id)
    }

    fn row_index(&self, id: &SessionKey) -> Option<usize> {
        (self.list.items().iter()).position(|item| match *item {
            Item::Session(ix) | Item::Lead(ix) => self.list.row_at(ix).id == *id,
            _ => false,
        })
    }

    /// Follows the pointer to `at` with the lifted row.
    fn carry(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<'_, Self>) {
        if let Some(Moving::Held(held)) = &mut self.moving {
            held.pointer = at;
            self.make_room(window, cx);
            cx.notify();
        }
    }

    /// Has the others make room where the lifted row would land: past each
    /// row that it covers by half. A row changes between pinned and not a
    /// quarter of its height past the last pinned one, so that it neither
    /// flips as it is taken nor needs to go far.
    fn make_room(&mut self, window: &Window, cx: &App) {
        let Some(held) = self.held().filter(|held| held.blocked.is_none()) else {
            return;
        };
        let Some((start, own)) = self.list.lifted_among() else {
            return;
        };
        let lifted = self.lifted_ix();
        let heights = self.heights(window, cx).into_iter().enumerate();
        let others: Vec<Pixels> = heights
            .filter(|(ix, _)| Some(*ix) != lifted)
            .map(|(_, height)| height)
            .collect();
        let pointer = held.pointer.y - self.bounds.top() - self.scroll.offset().y;
        let top = pointer - held.grip;
        let mut end: Pixels = others[..start].iter().copied().sum();
        let mut above = 0;
        for height in &others[start..start + own] {
            above += usize::from(end + *height / 2. < top);
            end += *height;
        }
        let quarter = self.lifted_height(window, cx) / 4.;
        let line = match held.from {
            Spot::Own(_) => end + quarter,
            Spot::Automatic => end - quarter,
        };
        let moved = self.list.carry(if top > line {
            Spot::Automatic
        } else {
            Spot::Own(above)
        });
        if !moved || cx.reduce_motion() {
            return;
        }
        if let Some((old, new)) = lifted.zip(self.lifted_ix()) {
            self.slide_aside(old, new, window, cx);
        }
    }

    /// Every neighbour crossed moves the height of the lifted row. If the
    /// pointer doubles back, start where that neighbour is still sliding.
    fn slide_aside(&mut self, old: usize, new: usize, window: &Window, cx: &App) {
        let height = self.lifted_height(window, cx);
        let (crossed, by) = if old < new {
            (old..new, height)
        } else {
            (new + 1..old + 1, -height)
        };
        let start = cx.background_executor().now();
        for &item in &self.list.items()[crossed] {
            let (Item::Session(ix) | Item::Lead(ix)) = item else {
                continue;
            };
            let row = self.list.row_at(ix);
            let from = by
                + self
                    .slides
                    .get(&row.id)
                    .map_or(Pixels::ZERO, |slide| slide.offset(cx));
            self.slides.insert(row.id.clone(), Slide { from, start });
        }
    }

    fn lifted_height(&self, window: &Window, cx: &App) -> Pixels {
        let row = self.list.lifted().and_then(|(id, _)| self.list.row(id));
        row.map_or(Pixels::ZERO, |row| {
            self.inbox_layout(row, cx)
                .height()
                .to_pixels(window.rem_size())
        })
    }

    /// As the list is drawn: scrolls it under a row held at its top or
    /// bottom, and puts the row back if the drag ended unheard of.
    pub(super) fn keep_moving(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.slides
            .retain(|_, slide| slide.offset(cx) != Pixels::ZERO);
        self.moving
            .take_if(|it| matches!(it, Moving::Settling(_, slide) if slide.remaining(cx) <= 0.));
        let marks = self.mark_pins_end(window, cx);
        if !self.slides.is_empty() || matches!(self.moving, Some(Moving::Settling(..))) || marks {
            window.request_animation_frame();
        }
        let Some(Moving::Held(held)) = &mut self.moving else {
            return;
        };
        if held.by == Hold::Mouse && !cx.has_active_drag() {
            cx.defer_in(window, |this, _, cx| this.put_back(cx));
            return;
        }
        let rem = window.rem_size();
        let edge = EDGE.to_pixels(rem);
        let past_top = self.bounds.top() + edge - held.pointer.y;
        let past_bottom = held.pointer.y - (self.bounds.bottom() - edge);
        // A row taken near an end and carried away from it scrolls nothing.
        let push = match held.pointer.y - held.taken.y {
            up if up < Pixels::ZERO => past_top.max(Pixels::ZERO) / edge,
            _ => -(past_bottom.max(Pixels::ZERO) / edge),
        };
        let now = cx.background_executor().now();
        let since = held.scrolled.replace(now).unwrap_or(now);
        let step = now.saturating_duration_since(since).min(LONGEST_STEP);
        let rows: Pixels = self.heights(window, cx).into_iter().sum();
        let last = (self.bounds.size.height - rows).min(Pixels::ZERO);
        let mut offset = self.scroll.offset();
        let room = if push > 0. {
            offset.y < Pixels::ZERO
        } else {
            push < 0. && offset.y > last
        };
        if !room {
            if let Some(Moving::Held(held)) = &mut self.moving {
                held.scrolled = None;
            }
            return;
        }
        let by = rem * SCROLL_REMS * push.clamp(-1., 1.) * step.as_secs_f32();
        offset.y = (offset.y + by).clamp(last, Pixels::ZERO);
        self.scroll.set_offset(offset);
        self.make_room(window, cx);
        window.request_animation_frame();
    }

    /// Where the pinned sessions end, if the lifted row can be pinned.
    fn pins_end_top(&self, window: &Window, cx: &App) -> Option<Pixels> {
        self.held().filter(|held| held.blocked.is_none())?;
        let (id, to) = self.list.lifted()?;
        self.list.row(id).filter(|row| row.can_pin())?;
        let (start, own) = self.list.lifted_among()?;
        let end = start + own + usize::from(to != Spot::Automatic);
        Some(self.heights(window, cx)[..end].iter().copied().sum())
    }

    /// Keeps the line under the pinned sessions where they end while one is
    /// dragged. Returns whether it is in motion.
    fn mark_pins_end(&mut self, window: &Window, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let top = self.pins_end_top(window, cx);
        self.pins_end = match (self.pins_end.take(), top) {
            (Some(mut line), Some(top)) if matches!(line.fade, Fade::In(_)) => {
                if line.top != top {
                    let from = line.top - top + line.slide.offset(cx);
                    line.slide = Slide { from, start: now };
                    line.top = top;
                }
                Some(line)
            }
            (_, Some(top)) => Some(PinsEnd {
                top,
                slide: Slide {
                    from: Pixels::ZERO,
                    start: now,
                },
                fade: Fade::In(now),
            }),
            (Some(mut line), None) => {
                if matches!(line.fade, Fade::In(_)) {
                    line.fade = Fade::Out(now);
                }
                Some(line).filter(|line| line.opacity(cx) > 0.)
            }
            (None, None) => None,
        };
        self.pins_end.as_ref().is_some_and(|line| match line.fade {
            Fade::In(start) => line.slide.remaining(cx).max(remaining(start, cx)) > 0.,
            // Until it is gone.
            Fade::Out(_) => true,
        })
    }

    pub(super) fn render_pins_end(&self, cx: &App) -> Option<AnyElement> {
        let line = self.pins_end.as_ref()?;
        let top = line.top + self.scroll.offset().y + line.slide.offset(cx);
        let rule = div()
            .id("pins-end")
            .test_support()
            .absolute()
            .left_0()
            .w_full()
            .top(top)
            .px_2()
            .opacity(line.opacity(cx))
            .child(Separator::horizontal_dashed().color(cx.theme().ring));
        Some(
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .child(rule)
                .into_any_element(),
        )
    }

    /// Puts the lifted row down where the list shows it.
    fn let_go(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(Moving::Held(held)) = self.moving.take_if(|it| matches!(it, Moving::Held(_)))
        else {
            return;
        };
        let Some(id) = self.list.lifted().map(|(id, _)| id.clone()) else {
            return;
        };
        if let Some(ix) = self.lifted_ix().filter(|_| !cx.reduce_motion()) {
            let above: Pixels = self.heights(window, cx)[..ix].iter().copied().sum();
            let from = self.lifted_top(&held, window, cx) - self.scroll.offset().y - above;
            let start = cx.background_executor().now();
            self.moving = Some(Moving::Settling(id.clone(), Slide { from, start }));
        }
        if let Some(landing) = self.list.let_go(now()) {
            self.land(&id, landing, window, cx);
        }
        self.rebuild(cx);
    }

    /// The sidebar's layout changed: no row is under the pointer once the
    /// rows are gone, nor held by it, as nothing hears it let go.
    pub(super) fn leave_rows(&mut self, cx: &mut Context<'_, Self>) {
        self.pins_end = None;
        self.slides.clear();
        self.hover = None;
        self.draft_hover = None;
        if self
            .moving
            .take()
            .is_some_and(|it| matches!(it, Moving::Held(_)))
        {
            self.put_back(cx);
        }
        cx.notify();
    }

    fn put_back(&mut self, cx: &mut Context<'_, Self>) {
        self.moving = None;
        self.slides.clear();
        self.list.put_back();
        self.rebuild(cx);
    }

    /// Has the row of session `id` be where `landing` says, and its Rho keep
    /// it there.
    fn land(
        &mut self,
        id: &SessionKey,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match landing {
            Landing::Pin(place) => self.pin(id, Marking::PinnedAt(place), cx),
            Landing::Unpin => self.set_pinned(id, Pin::Unpin, cx),
            Landing::Lead(place) => {
                let mut marks = vec![(id.clone(), Marking::At(place))];
                // A pin from an earlier Rho UI keeps Rho from saying the
                // lead is done.
                let mark = self.list.row(id).and_then(|row| row.mark);
                if matches!(mark, Some(SessionMark::Pinned { .. })) {
                    marks.push((id.clone(), Marking::As(NewSessionMark::Kept)));
                }
                self.mark(marks, cx);
            }
            Landing::Bot(place) => {
                let Some(row) = self.list.row(id) else {
                    return;
                };
                let key = BotKey {
                    machine: id.machine.clone(),
                    id: row.bot_id.clone(),
                };
                let bots = self.bots.clone();
                bots.update(cx, |bots, cx| bots.place(&key, place, window, cx));
                // Its observer comes after this frame.
                self.sync_bots(&bots, cx);
            }
        }
    }

    /// Moves the highlighted row by one.
    pub(super) fn move_row(
        &mut self,
        by: MoveRow,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(RowId::Session(id)) = self.cursor.at().cloned() else {
            return;
        };
        if self.held().is_some()
            || !self
                .list
                .row(&id)
                .is_some_and(|row| self.list.can_lift(row))
        {
            return;
        }
        if let Some(why) = self.cant_move(&id, cx) {
            let title = match self.list.row(&id).and_then(|row| row.bot) {
                Some(_) => bot::CANT_MOVE,
                None => crate::app::CANT_MOVE,
            };
            failure::tell(title, why, window, cx);
            return;
        }
        let step = match by {
            MoveRow::Up => Step::Up,
            MoveRow::Down => Step::Down,
        };
        let landing = self.list.step(&id, step, TurnInstant::now(), now());
        if let Some(landing) = landing {
            self.land(&id, landing, window, cx);
            self.rebuild(cx);
            self.reveal(&RowId::Session(id));
        }
    }

    /// Whether `row` has a pin: the lifted one has it where it would be
    /// pinned.
    pub(super) fn is_pinned(&self, row: &Row) -> bool {
        match self.list.lifted() {
            Some((id, to)) if *id == row.id => row.can_pin() && to != Spot::Automatic,
            _ => row.pinned.is_some(),
        }
    }

    /// The place `row` would land, if it is the lifted one, which hangs from
    /// the pointer instead.
    pub(super) fn landing(&self, row: &Row, cx: &Context<'_, Self>) -> Option<AnyElement> {
        if matches!(&self.moving, Some(Moving::Settling(id, _)) if *id == row.id) {
            return Some(
                div()
                    .h(self.inbox_layout(row, cx).height())
                    .into_any_element(),
            );
        }
        let (id, _) = self.list.lifted()?;
        if *id != row.id {
            return None;
        }
        let theme = cx.theme();
        let place = div()
            .id("landing")
            .test_support()
            .size_full()
            .rounded(theme.radius_lg)
            .border_1()
            .border_dashed()
            .border_color(theme.ring)
            .bg(theme.sidebar_accent.opacity(0.5));
        let slot = div()
            .h(self.inbox_layout(row, cx).height())
            .px_2()
            .py(rems(GUTTER_REMS));
        Some(slot.child(place).into_any_element())
    }

    fn lifted_top(&self, held: &Held, window: &Window, cx: &App) -> Pixels {
        let height = self.lifted_height(window, cx);
        let last = (self.bounds.size.height - height).max(Pixels::ZERO);
        (held.pointer.y - self.bounds.top() - held.grip).clamp(Pixels::ZERO, last)
    }

    /// The lifted row, over the list where the pointer has it, with what the
    /// list can't show of where it goes.
    pub(super) fn render_lifted(
        &self,
        sizes: &[gpui_kit::Size<Pixels>],
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let (id, top) = if let Some(Moving::Settling(id, slide)) = &self.moving {
            let index = self.row_index(id)?;
            let above: Pixels = sizes[..index].iter().map(|size| size.height).sum();
            (id, above + self.scroll.offset().y + slide.offset(cx))
        } else {
            let (id, _) = self.list.lifted()?;
            (id, self.lifted_top(self.held()?, window, cx))
        };
        let row = self.list.row(id)?;
        let theme = cx.theme();
        let elsewhere = self.list.lands_elsewhere().map(|section| match section {
            Elsewhere::Working => "Moves to Working".into(),
            Elsewhere::Settled => "Moves to Settled".into(),
        });
        let note = self
            .held()
            .and_then(|held| held.blocked.clone())
            .or(elsewhere);
        let card = div()
            .absolute()
            .top(rems(GUTTER_REMS))
            .bottom(rems(GUTTER_REMS))
            .left_2()
            .right_2()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md();
        let lifted = v_flex()
            .id(if self.held().is_some() {
                "lifted"
            } else {
                "settling"
            })
            .test_support()
            .absolute()
            .left_0()
            .w_full()
            .top(top)
            .child(card)
            .child(self.render_row(row, Clock::now(), window, cx))
            .when_some(note, |lifted, note| {
                let line = div().id("lifted-note").test_support();
                let line = line
                    .aria_label(note.clone())
                    .relative()
                    .px_4()
                    .pb(space::SIBLING);
                lifted.child(
                    line.text_xs()
                        .text_color(theme.muted_foreground)
                        .child(note),
                )
            });
        Some(
            div()
                .absolute()
                .inset_0()
                // A held one stays within the list, and its note may not.
                .when(self.held().is_none(), Styled::overflow_hidden)
                .child(lifted)
                .into_any_element(),
        )
    }
}
