//! Moving a row to a place of the user's own: a pinned session or lead among
//! the pinned ones, one of the automatic order up among them, or a bot among
//! the bots. What moves where is [`rho_ui_core::session_list`]'s to say; this
//! follows the pointer.
//!
//! A mouse drags a row once it has moved more than a click may
//! ([`super::press`]), and a finger once a long press moves, which until then
//! has the row's menu open. The row then hangs from the pointer, and where it
//! would land, the others make room. Letting go puts it there, wherever the
//! pointer is; Escape puts it back. Near the ends, the list scrolls.

use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, AnyElement, App, AppContext as _, Bounds, Context, CursorStyle, DispatchPhase,
    DragMoveEvent, Empty, InteractiveElement, IntoElement, LongPressEvent, MouseButton,
    MouseUpEvent, ParentElement, Pixels, Point, Rems, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, TouchPhase, Window,
};
use web_time::Instant;

use rho_ui_core::TurnInstant;

use super::{keys::RowId, now, Clock, Marking, Pin, SidebarView, GUTTER_REMS};
use crate::{
    bot::{self, BotKey},
    design::space,
    failure,
    machines::{MachineId, MachineStatus, SessionKey},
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

/// The row the user moves, which [`crate::session_list::SessionList::lifted`]
/// knows.
pub(super) struct Moving {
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

impl SidebarView {
    /// Has a mouse drag `element`, which draws `row`, if the user can move
    /// it.
    pub(super) fn liftable<E: StatefulInteractiveElement>(&self, element: E, row: &Row) -> E {
        if !self.list.can_lift(row) || self.renames.iter().any(|open| open.id == row.id) {
            return element;
        }
        element.on_drag(DraggedRow, |row, _, _, cx| cx.new(|_| *row))
    }

    /// Has `list` follow a row a mouse drags from it.
    pub(super) fn movable<E: InteractiveElement>(list: E, cx: &Context<'_, Self>) -> E {
        let drop = |this: &mut Self, at, window: &mut Window, cx: &mut Context<'_, Self>| {
            this.drag_to(at, window, cx);
            if this.moving.is_some() {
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
                if this.moving.is_some() {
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
        if let Some(moving) = &self.moving {
            if moving.by != Hold::Finger {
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
        if self.moving.is_none() {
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
        self.moving = Some(Moving {
            pointer: at,
            taken: at,
            // The list may have moved since the press.
            grip: (at.y - top).clamp(Pixels::ZERO, heights[ix]),
            by,
            from,
            blocked: self.cant_move(&id.machine, cx),
            scrolled: None,
            _escape: escape,
        });
        self.hover = None;
        cx.notify();
        true
    }

    /// Why a row of `machine` can't be put in an order, if it can't: its Rho
    /// keeps it.
    pub(super) fn cant_move(&self, machine: &MachineId, cx: &App) -> Option<SharedString> {
        let machines = self.machines.read(cx);
        let label = machines.label(machine);
        match machines.status(machine) {
            Some(MachineStatus::Ready {
                keeps_order: true, ..
            }) => None,
            Some(MachineStatus::Ready { .. }) => {
                Some(format!("Update Rho on {label} to move this").into())
            }
            _ => Some(format!("Not connected to {label}").into()),
        }
    }

    /// The lifted row's item, but for one that would leave its section.
    fn lifted_ix(&self) -> Option<usize> {
        let (id, _) = self.list.lifted()?;
        (self.list.items().iter()).position(|item| match *item {
            Item::Session(ix) | Item::Lead(ix) => self.list.row_at(ix).id == *id,
            _ => false,
        })
    }

    /// Follows the pointer to `at` with the lifted row.
    fn carry(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<'_, Self>) {
        if let Some(moving) = &mut self.moving {
            moving.pointer = at;
            self.make_room(window, cx);
            cx.notify();
        }
    }

    /// Has the others make room where the lifted row would land: past each
    /// row that it covers by half. A row changes between pinned and not a
    /// quarter of its height past the last pinned one, so that it neither
    /// flips as it is taken nor needs to go far.
    fn make_room(&mut self, window: &Window, cx: &App) {
        let Some(moving) = self.moving.as_ref().filter(|it| it.blocked.is_none()) else {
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
        let pointer = moving.pointer.y - self.bounds.top() - self.scroll.offset().y;
        let top = pointer - moving.grip;
        let mut end: Pixels = others[..start].iter().copied().sum();
        let mut above = 0;
        for height in &others[start..start + own] {
            above += usize::from(end + *height / 2. < top);
            end += *height;
        }
        let quarter = self.lifted_height(window, cx) / 4.;
        let line = match moving.from {
            Spot::Own(_) => end + quarter,
            Spot::Automatic => end - quarter,
        };
        self.list.carry(if top > line {
            Spot::Automatic
        } else {
            Spot::Own(above)
        });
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
        let Some(moving) = &mut self.moving else {
            return;
        };
        if moving.by == Hold::Mouse && !cx.has_active_drag() {
            cx.defer_in(window, |this, _, cx| this.put_back(cx));
            return;
        }
        let rem = window.rem_size();
        let edge = EDGE.to_pixels(rem);
        let past_top = self.bounds.top() + edge - moving.pointer.y;
        let past_bottom = moving.pointer.y - (self.bounds.bottom() - edge);
        // A row taken near an end and carried away from it scrolls nothing.
        let push = match moving.pointer.y - moving.taken.y {
            up if up < Pixels::ZERO => past_top.max(Pixels::ZERO) / edge,
            _ => -(past_bottom.max(Pixels::ZERO) / edge),
        };
        let now = cx.background_executor().now();
        let since = moving.scrolled.replace(now).unwrap_or(now);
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
            if let Some(moving) = &mut self.moving {
                moving.scrolled = None;
            }
            return;
        }
        let by = rem * SCROLL_REMS * push.clamp(-1., 1.) * step.as_secs_f32();
        offset.y = (offset.y + by).clamp(last, Pixels::ZERO);
        self.scroll.set_offset(offset);
        self.make_room(window, cx);
        window.request_animation_frame();
    }

    /// Puts the lifted row down where the list shows it.
    fn let_go(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.moving = None;
        let Some(id) = self.list.lifted().map(|(id, _)| id.clone()) else {
            return;
        };
        if let Some(landing) = self.list.let_go(now()) {
            self.land(&id, landing, window, cx);
        }
        self.rebuild(cx);
    }

    /// The sidebar's layout changed: no row is under the pointer once the
    /// rows are gone, nor held by it, as nothing hears it let go.
    pub(super) fn leave_rows(&mut self, cx: &mut Context<'_, Self>) {
        self.hover = None;
        self.draft_hover = None;
        if self.moving.is_some() {
            self.put_back(cx);
        }
        cx.notify();
    }

    fn put_back(&mut self, cx: &mut Context<'_, Self>) {
        self.moving = None;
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
        if self.moving.is_some()
            || !self
                .list
                .row(&id)
                .is_some_and(|row| self.list.can_lift(row))
        {
            return;
        }
        if let Some(why) = self.cant_move(&id.machine, cx) {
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
            Some((id, to)) if *id == row.id => row.bot.is_none() && to != Spot::Automatic,
            _ => row.pinned.is_some(),
        }
    }

    /// The place `row` would land, if it is the lifted one, which hangs from
    /// the pointer instead.
    pub(super) fn landing(&self, row: &Row, cx: &Context<'_, Self>) -> Option<AnyElement> {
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

    /// The lifted row, over the list where the pointer has it, with what the
    /// list can't show of where it goes.
    pub(super) fn render_lifted(
        &self,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let moving = self.moving.as_ref()?;
        let (id, _) = self.list.lifted()?;
        let row = self.list.row(id)?;
        let theme = cx.theme();
        let elsewhere = self.list.lands_elsewhere().map(|section| match section {
            Elsewhere::Working => "Moves to Working".into(),
            Elsewhere::Settled => "Moves to Settled".into(),
        });
        let note = moving.blocked.clone().or(elsewhere);
        let height = self.lifted_height(window, cx);
        let last = (self.bounds.size.height - height).max(Pixels::ZERO);
        let top = moving.pointer.y - self.bounds.top() - moving.grip;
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
            .id("lifted")
            .test_support()
            .absolute()
            .left_0()
            .w_full()
            .top(top.clamp(Pixels::ZERO, last))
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
        Some(lifted.into_any_element())
    }
}
