//! A message on its way from the message box to its place in the conversation.
//!
//! Its row is there at once, unseen, and grows to its height. The list follows
//! its end, so the rows above move up with it, each laid out where it is seen:
//! NSH doesn't draw one that only looks as if it were still on screen. A copy
//! above the list, which would cut it off at its edge, moves from the words in
//! the box to where the row will be.
//!
//! A bot's reply comes out of its typing dots in the same way. Its row starts
//! right where they were and as tall, so it needs no copy.

use super::{bubble_frame, personal};
use crate::{
    bot_chat::indicator_of,
    bubble::chat_frame,
    design::{BODY, SIBLING, ink},
    session::Open,
};
use nsh_core::{ClipInset, animation::Easing, prelude::*};
use rho_mobile_core::BotChatActivity;

/// How long it takes, as on the desktop.
const TRAVEL_MS: f32 = 360.0;
/// How long lines broken as in the box take to become those of the bubble, and
/// what is below the message to go and to come back.
const FADE_MS: f32 = 120.0;
/// The width of the typing dots, and their height.
const DOTS: Points = px(26.);
/// How long a reply takes to show its words, once its bubble is open.
const SAY_MS: f32 = 180.0;
/// The part of its way after which the copy is out of the message box.
const AWAY: f32 = 0.5;

/// How the message box shows its words.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Boxed {
    /// From the bottom left corner of the box to that of the words.
    pub inset: Point<Points>,
    /// The height of its lines, at the person's text size.
    pub line: Points,
    /// Whether they are in one line.
    pub single: bool,
    /// The height of the box, and what it is without words.
    pub height: Points,
    pub empty: Points,
}

/// The words as they left the box.
#[derive(Clone)]
struct Departure {
    text: String,
    editor: ElementRef,
    from: Boxed,
    /// None until measured.
    at: Signal<Option<Start>>,
}

impl Departure {
    fn copy(&self, look: Look, start: Start, place: Bounds<Points>) -> Copy {
        Copy {
            text: self.text.clone(),
            look,
            line: self.from.line,
            width: start.width,
            place,
        }
    }
}

/// Where words start from.
#[derive(Clone, Copy, PartialEq)]
struct Start {
    /// Their bottom left corner in the page.
    words: Point<Points>,
    /// The room their lines have.
    width: Points,
    /// The corner of the layer in the page.
    layer: Point<Points>,
}

/// How the bubble it goes to is drawn.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Look {
    /// It waits for its turn.
    pub waits: bool,
    /// It is in a bot's chat.
    pub bot: bool,
}

impl Look {
    fn frame(self) -> View {
        if self.bot {
            chat_frame(true)
        } else {
            bubble_frame()
        }
    }

    /// From the corner of the bubble to its words.
    fn inset(self) -> Point<Points> {
        point(px(14.), if self.bot { px(9.) } else { SIBLING })
    }
}

/// The copy that moves, in the layer over the conversation.
#[derive(Clone, PartialEq)]
struct Copy {
    text: String,
    look: Look,
    line: Points,
    width: Points,
    place: Bounds<Points>,
}

/// Where a message goes.
#[derive(Clone, Copy)]
pub(super) struct Target {
    bubble: ElementRef,
    /// The whole row, at its full height.
    pub row: ElementRef,
    /// The number of its trip.
    pub trip: u32,
    /// Which row of the trip it is: the list may draw the row anew.
    turn: u32,
    /// Of a bot's reply.
    fades: Option<Fades>,
}

/// How much is seen of the dots a reply comes from, and of its words. Each
/// reply has its own, as the earlier ones stay as they are.
#[derive(Clone, Copy)]
struct Fades {
    dots: AnimatedValue,
    words: AnimatedValue,
}

/// A message on its way.
#[derive(Clone)]
struct Flight {
    left: Departure,
    look: Look,
    target: Target,
    /// The heights of what is below it and of the box until it moves.
    kept: Points,
    box_height: Points,
    /// None until its places are measured and it moves.
    aim: Option<Aim>,
    /// Whether its row is gone, until the list draws it elsewhere.
    lost: bool,
}

/// What is on its way.
#[derive(Clone)]
enum Way {
    Nothing,
    /// Words that left the box and have no row yet.
    Left(Departure),
    /// A message of the person, to its row.
    Message(Flight),
    /// A bot's reply, out of its dots.
    Reply(Growth, Fades),
}

/// The heights of a new row and of what is below it.
#[derive(Clone, Copy, Default, PartialEq)]
struct Room {
    trip: u32,
    row: Points,
    below: Points,
}

/// From where a new row grows, and to where; what is below it does as well.
struct Grows {
    from: Points,
    row: Points,
    below: Points,
}

/// Where the bubble will be once its row has all its height.
#[derive(Clone, Copy)]
struct Aim {
    /// Its top, were the list scrolled to its start.
    top: Points,
    /// The height of all down to the end of its row.
    above: Points,
}

impl Aim {
    /// Its top in a list `shown` tall, with `below` under its row.
    fn at(self, shown: Points, below: Points) -> Points {
        self.top - (self.above + below - shown).max(px(0.))
    }
}

/// Marks `bubble` as the one to go to, if its message is on its way.
pub(crate) fn aimed(bubble: View) -> View {
    match use_context::<Target>() {
        Some(target) => bubble.element_ref(&target.bubble),
        None => bubble,
    }
}

/// How far the bubble of a bot's reply is.
#[derive(Clone, Copy, PartialEq)]
enum Growth {
    /// As large as the dots.
    Dots,
    Open,
}

/// The bubble of a bot's reply. If the bot was seen typing it, it opens from
/// the size of the dots, and its words come in the lines they keep.
pub(crate) fn grown(open: Open, bubble: View, words: View) -> View {
    let target = use_context::<Target>();
    let Some((target, fades)) = target.and_then(|target| Some((target, target.fades?))) else {
        return bubble.child(words);
    };
    let sending = open.leaving;
    let whole = ClipInset::new().corner_radii(Corners {
        bottom_left: px(6.),
        ..Corners::all(px(20.))
    });
    // The right and bottom edges, this far from the left and top ones.
    let mut dots = whole;
    (dots.fractions.right, dots.fractions.bottom) = (Percentage(1.), Percentage(1.));
    (dots.offsets.right, dots.offsets.bottom) = (-DOTS, -DOTS);
    let is = move |growth| move || sending.growth(target) == Some(growth);
    bubble
        .transition_clip_path()
        .duration(FADE_MS)
        .ease_in_out()
        .style_when(is(Growth::Dots), |s| s.clip_path(dots))
        .style_when(is(Growth::Open), |s| s.clip_path(whole))
        .child(words.bind_opacity(&fades.words))
}

/// The dots a bot's reply comes from, where they were below the last message.
pub(super) fn dots(open: Open, target: Target) -> Option<impl IntoElement> {
    let sending = open.leaving;
    let fades = target.fades?;
    Some(when(
        move || sending.growth(target).is_some(),
        move || {
            view()
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .right(px(0.))
                .pl(|| safe_area().left + px(16.))
                .pr(|| safe_area().right + px(16.))
                .items_center()
                .pointer_events(PointerEvents::None)
                .accessibility_elements_hidden(true)
                .bind_opacity(&fades.dots)
                .child(
                    view()
                        .w_full()
                        .max_w(super::CONTENT_WIDTH)
                        .child(indicator_of(open, BotChatActivity::Typing)),
                )
        },
    ))
}

#[derive(Clone, Copy)]
pub(crate) struct Sending {
    /// The conversation: a flight goes on when its row is drawn anew.
    owner: Owner,
    way: Signal<Way>,
    copy: Signal<Option<Copy>>,
    layer: ElementRef,
    /// The one on its way. An older one that ends changes nothing.
    trip: Signal<u32>,
    /// The heights of the list and of all that is in it.
    pub(super) list: Signal<(Points, Points)>,
    /// The trip whose row isn't seen, as the copy stands for it.
    unseen: Signal<Option<u32>>,
    /// The heights that the new row and what is below it have until it lands.
    room: Signal<Option<Room>>,
    /// How much of its way the new row has grown, and the copy has come. They
    /// take each step together, so that it doesn't cover the row above.
    grown: AnimatedValue,
    part: Signal<f32>,
    /// What shows below the last message, such as that an agent works.
    below: ElementRef,
    height: Signal<Points>,
    /// It isn't seen again until the message has landed above it.
    rest: AnimatedValue,
    /// The height the box keeps until the rows move, so that they don't first
    /// sink as it gets smaller.
    boxed_height: Signal<Option<Points>>,
    /// Whether the message box shows nothing until the copy is out of it.
    clear: Signal<bool>,
    /// From the place of the copy to where it starts.
    start: Signal<Point<Points>>,
    fill: AnimatedValue,
    /// The words in the lines of the box, and in those of the bubble.
    boxed: AnimatedValue,
    words: AnimatedValue,
}

fn to(value: &AnimatedValue, to: f32, ms: f32) -> Animation {
    Animation::timing(value, to, Timing::new(ms, Easing::EaseInOut))
}

impl Sending {
    pub(crate) fn new() -> Self {
        Self {
            owner: Owner::current(),
            way: signal_with(Way::Nothing, SignalEquals::Never),
            copy: signal(None),
            layer: element_ref(),
            trip: signal(0),
            list: signal((px(0.), px(0.))),
            unseen: signal(None),
            room: signal(None),
            grown: animated_value(0.),
            part: signal(0.),
            below: element_ref(),
            height: signal(px(0.)),
            rest: animated_value(1.),
            boxed_height: signal(None),
            clear: signal(false),
            start: signal(Point::default()),
            fill: animated_value(0.),
            boxed: animated_value(1.),
            words: animated_value(0.),
        }
    }

    fn spawn(self, work: impl Future<Output = ()> + 'static) {
        self.owner.run(|| untracked(|| spawn(work)));
    }

    /// The height of the row of `trip` while it grows.
    pub(super) fn row(self, trip: u32) -> Option<Points> {
        let room = self.room.get()?;
        (room.trip == trip).then_some(room.row)
    }

    /// `content` goes below the last message.
    pub(super) fn below(self, content: View) -> View {
        view()
            .style_when(
                move || self.room.with(Option::is_some),
                move |s| {
                    s.h(move || self.room.get().unwrap_or_default().below)
                        .overflow_hidden()
                },
            )
            .bind_opacity(&self.rest)
            .child(
                content
                    .element_ref(&self.below)
                    .flex_shrink_0()
                    .on_layout(move |bounds: &Bounds<Points>| self.height.set(bounds.size.height)),
            )
    }

    /// `text` is about to leave `editor`, which shows it as `from` says.
    pub(crate) fn leave(self, text: String, editor: ElementRef, from: Boxed) {
        self.land();
        if reduce_motion() {
            return;
        }
        self.boxed_height.set(Some(from.height));
        self.keep(self.height.get_untracked());
        let at = signal(None);
        let left = Departure {
            text,
            editor,
            from,
            at,
        };
        self.way.set(Way::Left(left.clone()));
        self.spawn(async move { at.set(self.measured(&left).await) });
    }

    /// What is below the last message stays `below` tall, and a new row takes no
    /// room yet, so that the rows move once.
    fn keep(self, below: Points) {
        self.room.set(Some(Room {
            trip: self.trip.get_untracked(),
            row: px(0.),
            below,
        }));
    }

    async fn measured(self, left: &Departure) -> Option<Start> {
        let (editor, layer) = (left.editor.measure(), self.layer.measure());
        let (editor, layer) = (editor.await?, layer.await?);
        let corner = editor.page + point(px(0.), editor.frame.size.height);
        let inset = left.from.inset;
        Some(Start {
            words: corner + point(inset.x, -inset.y),
            width: editor.frame.size.width - inset.x * 2.,
            layer: layer.page,
        })
    }

    /// The box has `text` now. The one that left may be told once more.
    pub(crate) fn write(self, text: &str) {
        let next = |left: &Departure| left.text != text && !text.is_empty();
        let over = self.way.with_untracked(|way| match way {
            Way::Left(left)
            | Way::Message(Flight {
                left, lost: true, ..
            }) => next(left),
            _ => false,
        });
        if over {
            self.land();
        }
    }

    /// Rho has answered. The row comes with the answer, or without the box.
    pub(crate) fn answered(self) {
        let trip = self.trip.get_untracked();
        self.spawn(async move {
            // The list draws the row after this.
            let _ = next_frame().await;
            let _ = next_frame().await;
            if self.trip.get_untracked() == trip
                && self.way.with_untracked(|way| matches!(way, Way::Left(_)))
            {
                self.boxed_height.set(None);
                self.room.set(None);
            }
        });
    }

    /// The height the message box still has.
    pub(crate) fn box_height(self) -> Option<Points> {
        self.boxed_height.get()
    }

    /// Whether the new row of `text` is the one that left the box. Its bubble
    /// then carries the returned mark, and the row isn't seen until it lands.
    pub(super) fn arrive(self, text: &str, look: Look) -> Option<Target> {
        if let Some(target) = self.follow(text, look) {
            return Some(target);
        }
        let Way::Left(left) = self.way.get_untracked() else {
            return None;
        };
        if left.text.trim() != text.trim() {
            return None;
        }
        let (room, box_height) = (self.room.get_untracked(), self.boxed_height.get_untracked());
        // Rho may have answered long before.
        let kept = room.map_or_else(|| self.height.get_untracked(), |room| room.below);
        let box_height = box_height.unwrap_or(left.from.empty);
        self.land();
        let trip = self.trip.get_untracked();
        let target = self.target(trip, 0);
        self.keep(kept);
        self.boxed_height.set(Some(box_height));
        self.unseen.set(Some(trip));
        self.clear.set(true);
        if kept == px(0.) {
            self.rest.set(0.);
        }
        // Over the words in the box, which may empty before the copy moves.
        if let Some(start) = left.at.get_untracked() {
            let place = Bounds {
                origin: start.words - start.layer - look.inset(),
                size: size(px(0.), look.inset().y * 2.),
            };
            self.copy.set(Some(left.copy(look, start, place)));
        }
        self.way.set(Way::Message(Flight {
            left,
            look,
            target,
            kept,
            box_height,
            aim: None,
            lost: false,
        }));
        self.take_off(trip);
        Some(target)
    }

    /// Moves the copy to the row, once that is laid out.
    fn take_off(self, trip: u32) {
        self.spawn(async move {
            let Some(Flight {
                left,
                look,
                target,
                kept,
                box_height,
                ..
            }) = self.flying(trip)
            else {
                return;
            };
            // The row may come before the box is measured.
            let start = match left.at.get_untracked() {
                Some(start) => Some(start),
                None => self.measured(&left).await,
            };
            // Asked for together, they come together.
            let (place, row) = (self.place(target), target.row.measure());
            let below = self.below.measure();
            let (place, row, below) = (place.await, row.await, below.await);
            // Gone or drawn anew meanwhile: `follow` starts again from there.
            if !(self.flying(trip)).is_some_and(|now| now.target.turn == target.turn && !now.lost) {
                return;
            }
            let (Some(start), Some((layer, mut place)), Some(row)) = (start, place, row) else {
                self.land();
                return;
            };
            let end = |shown: Points, content: Points| (content - shown).max(px(0.));
            let (shown, content) = self.list.get_untracked();
            let (row, now) = (row.frame.size.height, end(shown, content));
            let below = below.map_or(px(0.), |below| below.frame.size.height);
            let shown = shown + box_height - left.from.empty;
            let aim = Aim {
                top: place.origin.y + now,
                above: content - kept + row,
            };
            place.origin.y = aim.at(shown, below);
            // All but what the rows above move up by is there from the start.
            let up = end(shown, aim.above + below) - now;
            let from = (row + below - kept - up).max(px(0.)).min(row);
            let corner = place.origin + layer;
            let words = corner.y + place.size.height - look.inset().y;
            self.start.set(point(
                start.words.x - corner.x - look.inset().x,
                start.words.y - words,
            ));
            self.boxed_height.set(None);
            let tall = place.size.height - look.inset().y * 2.;
            if left.from.single && tall < px(33.) * font_scale() {
                self.boxed.set(0.);
                self.words.set(1.);
            }
            self.copy.set(Some(left.copy(look, start, place)));
            self.change(|flight| flight.aim = Some(aim));
            let moves = [
                to(&self.fill, 1., FADE_MS),
                to(&self.boxed, 0., FADE_MS * 0.5),
                to(&self.words, 1., FADE_MS),
                to(&self.rest, 0., FADE_MS),
            ];
            let grows = Grows {
                from,
                row,
                below: kept,
            };
            self.fly(trip, grows, moves).await;
        });
    }

    /// Plays `moves` while the row grows, and then shows what is below it.
    async fn fly(self, trip: u32, grows: Grows, moves: impl IntoIterator<Item = Animation>) {
        let grown = to(&self.grown, 1., TRAVEL_MS);
        let landed = Animation::parallel(moves.into_iter().chain([grown])).start();
        let mut part = 0.;
        loop {
            let way = |from: Points, to: Points| from + (to - from) * part;
            self.part.set(part);
            self.room.set(Some(Room {
                trip,
                row: way(grows.from, grows.row),
                below: way(grows.below, self.height.get_untracked()),
            }));
            if part >= 1. {
                break;
            }
            next_frame().await;
            part = self.grown.value().await;
            if self.trip.get_untracked() != trip {
                return;
            }
        }
        if landed.await && self.trip.get_untracked() == trip {
            self.land();
            self.rest.set(0.);
            let _ = to(&self.rest, 1., FADE_MS).start().await;
        }
    }

    /// The reply that the bot was seen typing is being drawn: it comes from the
    /// dots, unless a message of the person is on its way.
    pub(super) fn receive(self) -> Option<Target> {
        let busy = (self.way).with_untracked(|way| matches!(way, Way::Left(_) | Way::Message(_)));
        if busy || reduce_motion() {
            return None;
        }
        let kept = self.height.get_untracked();
        self.land();
        let trip = self.trip.get_untracked();
        let fades = Fades {
            dots: animated_value(1.),
            words: animated_value(0.),
        };
        self.way.set(Way::Reply(Growth::Dots, fades));
        cleanup(move || {
            if self.trip.get_untracked() == trip {
                self.land();
            }
        });
        let target = Target {
            bubble: element_ref(),
            row: element_ref(),
            trip,
            turn: 0,
            fades: Some(fades),
        };
        // The row has the place of the dots until it grows.
        self.room.set(Some(Room {
            trip,
            row: kept,
            below: px(0.),
        }));
        self.unseen.set(Some(trip));
        self.rest.set(0.);
        self.spawn(async move {
            let (row, below) = (target.row.measure(), self.below.measure());
            let (row, below) = (row.await, below.await);
            if self.trip.get_untracked() != trip {
                return;
            }
            let Some(row) = row else {
                self.land();
                return;
            };
            let (shown, content) = self.list.get_untracked();
            let row = row.frame.size.height;
            let all = row + below.map_or(px(0.), |below| below.frame.size.height);
            let end = |content: Points| (content - shown).max(px(0.));
            // All but what the rows above move up by is there from the start.
            let start = all - (end(content - kept + all) - end(content));
            let from = start.min(row);
            let grows = Grows {
                from,
                row,
                below: start - from,
            };
            self.unseen.set(None);
            // The bubble shows as large as the dots before it opens.
            let _ = next_frame().await;
            if self.trip.get_untracked() != trip {
                return;
            }
            self.way.set(Way::Reply(Growth::Open, fades));
            let say = Timing {
                delay_ms: FADE_MS,
                ..Timing::new(SAY_MS, Easing::EaseInOut)
            };
            let moves = [
                to(&fades.dots, 0., FADE_MS),
                Animation::timing(&fades.words, 1., say),
            ];
            self.fly(trip, grows, moves).await;
        });
        Some(target)
    }

    fn growth(self, target: Target) -> Option<Growth> {
        self.way.with(|way| match way {
            Way::Reply(growth, _) if self.trip.get_untracked() == target.trip => Some(*growth),
            _ => None,
        })
    }

    /// The corner of the layer in the page, and the bubble's place in it.
    fn place(
        self,
        target: Target,
    ) -> impl Future<Output = Option<(Point<Points>, Bounds<Points>)>> {
        let (layer, bubble) = (self.layer.measure(), target.bubble.measure());
        async move {
            let (layer, bubble) = (layer.await?, bubble.await?);
            Some((
                layer.page,
                Bounds {
                    origin: bubble.page - layer.page,
                    size: bubble.frame.size,
                },
            ))
        }
    }

    /// The list drew the row of the message on its way anew, as when a line came
    /// above it: on to that one.
    fn follow(self, text: &str, look: Look) -> Option<Target> {
        let Way::Message(flight) = self.way.get_untracked() else {
            return None;
        };
        if !flight.lost || flight.left.text.trim() != text.trim() {
            return None;
        }
        let target = self.target(flight.target.trip, flight.target.turn + 1);
        self.change(|flight| {
            flight.look = look;
            flight.target = target;
            flight.lost = false;
        });
        self.copy.update(|copy| {
            if let Some(copy) = copy {
                copy.look = look;
            }
        });
        if flight.aim.is_none() {
            self.take_off(target.trip);
        }
        Some(target)
    }

    fn change(self, change: impl FnOnce(&mut Flight)) {
        self.way.update(|way| {
            if let Way::Message(flight) = way {
                change(flight);
            }
        });
    }

    /// The target of a row that is being drawn.
    fn target(self, trip: u32, turn: u32) -> Target {
        cleanup(move || {
            if (self.flying(trip)).is_some_and(|now| now.target.turn == turn) {
                self.change(|flight| flight.lost = true);
            }
        });
        Target {
            bubble: element_ref(),
            row: element_ref(),
            trip,
            turn,
            fades: None,
        }
    }

    /// The message of `trip`, while it is on its way.
    fn flying(self, trip: u32) -> Option<Flight> {
        match self.way.get_untracked() {
            Way::Message(flight) if flight.target.trip == trip => Some(flight),
            _ => None,
        }
    }

    /// Aims again: the list got another height, or what is below the message.
    fn aim(self, shown: Points, below: Points) {
        let Some(aim) = self
            .flying(self.trip.get_untracked())
            .and_then(|flight| flight.aim)
        else {
            return;
        };
        self.copy.update(|copy| {
            if let Some(copy) = copy {
                copy.place.origin.y = aim.at(shown, below);
            }
        });
    }

    pub(super) fn sees(self, trip: u32) -> bool {
        self.unseen.get() != Some(trip)
    }

    /// Whether the message box shows nothing, as the copy is still over it.
    pub(crate) fn away(self) -> bool {
        self.clear.get() && self.part.get() < AWAY
    }

    /// Whether the copy stands for `text` in the message box, which empties
    /// only once Rho has answered.
    pub(crate) fn covers(self, text: &str) -> bool {
        self.copy
            .with(|copy| copy.as_ref().is_some_and(|copy| copy.text == text))
    }

    /// Puts everything in its place at once.
    pub(crate) fn land(self) {
        self.trip.update(|trip| *trip = trip.wrapping_add(1));
        self.room.set(None);
        self.boxed_height.set(None);
        self.clear.set(false);
        self.copy.set(None);
        self.start.set(Point::default());
        self.part.set(0.);
        self.unseen.set(None);
        if let Way::Reply(_, fades) = self.way.get_untracked() {
            fades.words.set(1.);
        }
        self.way.set(Way::Nothing);
        for value in [self.grown, self.fill, self.words] {
            value.set(0.);
        }
        for value in [self.boxed, self.rest] {
            value.set(1.);
        }
    }
}

/// Where the copy moves, over the whole page of a session.
pub(crate) fn layer(open: Open) -> impl IntoElement {
    let sending = open.leaving;
    // What moves the places themselves leaves nothing to aim at.
    let around = computed(move || {
        let window = window();
        (
            keyboard_height(),
            window.width,
            window.height,
            font_scale().to_bits(),
            reduce_motion(),
        )
    });
    effect(move || {
        around.get();
        untracked(|| sending.land());
    });
    effect(move || {
        let (shown, _) = sending.list.get();
        sending.aim(shown, sending.height.get());
    });
    let copy = computed(move || {
        sending.copy.with(|copy| {
            let copy = copy.as_ref()?;
            Some((copy.text.clone(), copy.look, copy.line, copy.width))
        })
    });
    let left = move || 1. - sending.part.get();
    let place = move || {
        sending
            .copy
            .with(|copy| copy.as_ref().map(|copy| copy.place).unwrap_or_default())
    };
    view()
        .element_ref(&sending.layer)
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .accessibility_elements_hidden(true)
        .child(dynamic(move || {
            let (text, look, line, width) = copy.get()?;
            // A line of the box and one of the bubble have their middle in
            // the same place.
            let lift = (px(22.) * font_scale() - line) * 0.5;
            Some(
                view()
                    .test_id("sent-copy")
                    .absolute()
                    .left(move || place().origin.x)
                    .top(move || place().origin.y)
                    .w(move || place().size.width)
                    .h(move || place().size.height)
                    .translate_x(move || sending.start.get().x * left())
                    .translate_y(move || sending.start.get().y * left())
                    .child(
                        look.frame()
                            .absolute()
                            .inset_0()
                            .bind_opacity(&sending.fill),
                    )
                    .child(
                        view()
                            .absolute()
                            .left(look.inset().x)
                            .bottom(look.inset().y + lift)
                            .w(width)
                            .bind_opacity(&sending.boxed)
                            .child(
                                nsh_core::prelude::text(text.clone())
                                    .text_size(BODY)
                                    .line_height(line / font_scale())
                                    .text_color(ink),
                            ),
                    )
                    .child(
                        view()
                            .px(look.inset().x)
                            .py(look.inset().y)
                            .bind_opacity(&sending.words)
                            .child(if look.waits {
                                super::waiting_text(text).into_element()
                            } else {
                                personal(text).into_element()
                            }),
                    ),
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_base::button;
    use nsh_core::{
        MountItem,
        animation::{AnimationOp, AnimationProp},
        time::Clock,
    };
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::{DragOptions, Headless};
    use rho_mobile_core::{Answers, Client, ClientError, FakeMachine};
    use rho_ui_core::{Bot, BotFace, SessionId, ToolStatus, fake_daemon::StreamPart};
    use std::{
        collections::{HashMap, HashSet},
        rc::Rc,
        sync::{Arc, Mutex},
        time::{Duration, SystemTime},
    };

    const COPY: &str = "id:sent-copy";
    const DOTS_SHOWN: &str = "label:Typing";

    fn send(app: &mut Headless, text: &str) -> Result<(), String> {
        app.type_text("id:composer", text)?;
        app.wait_until("Rho took the last one", Duration::from_secs(5), |screen| {
            screen.enabled("id:send").unwrap_or(false)
        })?;
        app.press("id:send")
    }

    fn conversation(machine: &FakeMachine) -> Result<Headless, String> {
        machine.save_session("atlas", "Chart routes");
        let mut config = crate::tests::phone_config(machine, None);
        config.clock = Clock::manual(SystemTime::now());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:composer")?;
        machine.begin("atlas", "Plan");
        machine.end("atlas", &"A line of the plan.\n\n".repeat(60));
        app.wait_for("text:A line of the plan.")?;
        app.wait_for("label:Send")?;
        Ok(app)
    }

    #[test]
    fn a_sent_message_lands_before_what_is_below_it_shows() -> Result<(), String> {
        let machine = FakeMachine::start();
        let mut app = conversation(&machine)?;
        app.pause_clock()?;
        send(&mut app, "North")?;
        app.wait_for(COPY)?;
        app.resume_clock()?;
        app.wait_for_gone(COPY, Duration::from_secs(1))?;
        // The box keeps its words until Rho answers, which the clock doesn't wait for.
        app.wait_until("one bubble", Duration::from_secs(5), |screen| {
            screen.count("text:North") == Ok(1)
        })?;

        // NSH draws a row only where it is laid out.
        let top = |app: &Headless| -> Result<Points, String> {
            let row = app.screen().layout("text:North")?;
            Ok(row.ok_or("the row above is gone")?.bounds.top())
        };
        let before = top(&app)?;
        app.pause_clock()?;
        send(&mut app, "South")?;
        app.wait_for(COPY)?;
        assert_eq!(top(&app)?, before, "the row above jumps");
        app.resume_clock()?;
        app.wait_for_gone(COPY, Duration::from_secs(1))?;
        assert!(top(&app)? < before, "the row above made no room");

        app.set_environment("still", |e| e.reduce_motion = true)?;
        send(&mut app, "West")?;
        app.wait_for("text:West")?;
        assert!(!app.screen().matches(COPY)?, "Reduce Motion");
        Ok(())
    }

    /// After a restart, Rho may already have the draft: Send then only says so.
    #[test]
    fn a_refused_message_leaves_the_box_free() -> Result<(), String> {
        use crate::saved::{BoxId, tests};
        let (machine, dir) = (FakeMachine::start(), tempfile::tempdir().unwrap());
        let drafts = dir.path().join("drafts");
        tests::open(drafts.clone());
        let target = BoxId::Session {
            machine: "Desk".into(),
            session: "atlas".into(),
        };
        let text = "Follow the river north. ".repeat(3);
        let send = crate::session::Submission::new(text, vec![], None);
        target.sending(&send, "", false, None).unwrap();
        tests::open(drafts);
        machine.hold(Answers::Receipts);
        let mut app = conversation(&machine)?;
        app.press("id:send")?;
        app.wait_for("text:Delivery unconfirmed. Edit the draft to send again.")?;
        let composer = app.screen().layout("id:composer")?;
        let tall = composer.ok_or("no message box")?.bounds.size.height;
        app.type_text("id:composer", "")?;
        app.wait_until("the box to shrink", Duration::from_secs(5), |screen| {
            let composer = screen.layout("id:composer");
            composer.is_ok_and(|it| it.is_some_and(|it| it.bounds.size.height < tall))
        })?;
        Ok(())
    }

    /// The clock stands still, so the copy goes only if something ends it.
    #[test]
    fn what_moves_the_page_ends_the_flight_at_once() -> Result<(), String> {
        let machine = FakeMachine::start();
        let mut app = conversation(&machine)?;
        app.pause_clock()?;
        send(&mut app, "North")?;
        app.wait_for(COPY)?;
        app.set_environment("text size", |e| e.font_scale = 1.2)?;
        assert!(!app.screen().matches(COPY)?, "new text size");

        send(&mut app, "South")?;
        app.wait_for(COPY)?;
        app.set_environment("keyboard", |e| e.keyboard_height = px(300.))?;
        assert!(!app.screen().matches(COPY)?, "keyboard");

        send(&mut app, "East")?;
        app.wait_for(COPY)?;
        let now = DragOptions::default().hold(Duration::ZERO);
        app.drag_and_hold("id:transcript", point(px(0.), px(60.)), now)?;
        assert!(!app.screen().matches(COPY)?, "scrolled");
        app.drop_held()
    }

    /// With so little room, the list soon draws them in cells that showed another.
    #[test]
    fn each_message_that_waits_flies() -> Result<(), String> {
        let machine = FakeMachine::start();
        let mut app = conversation(&machine)?;
        app.set_environment("keyboard", |e| e.keyboard_height = px(300.))?;
        for text in [
            "North", "South", "East", "West", "Up", "Down", "Left", "Right",
        ] {
            app.pause_clock()?;
            send(&mut app, text)?;
            app.wait_for(COPY).map_err(|e| format!("{text}: {e}"))?;
            app.resume_clock()?;
            app.wait_for_gone(COPY, Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn the_next_message_ends_the_flight() -> Result<(), String> {
        let machine = FakeMachine::start();
        let mut app = conversation(&machine)?;
        app.pause_clock()?;
        send(&mut app, "North")?;
        app.wait_for(COPY)?;
        send(&mut app, "South")?;
        app.wait_until("only the last one flies", Duration::from_secs(5), |s| {
            s.count(COPY).is_ok_and(|n| n == 1) && s.count("text:North").is_ok_and(|n| n == 1)
        })?;
        Ok(())
    }

    /// A sent message whose row comes and goes, and whose error comes late.
    #[component]
    fn Sent() -> impl IntoElement {
        let open = Open::new(
            signal_with(Arc::new(Client::new()), SignalEquals::Never),
            "desk".into(),
            "atlas".into(),
        );
        let editor = element_ref();
        let row = signal(0);
        let from = Boxed {
            inset: point(px(12.), px(12.)),
            line: px(20.),
            single: true,
            height: px(48.),
            empty: px(48.),
        };
        let press = |name: &'static str, run: Rc<dyn Fn()>| {
            button().test_id(name).child(name).on_press(move || run())
        };
        view()
            .child(dynamic(move || {
                if row.get() % 2 == 0 {
                    return None;
                }
                let look = Look {
                    waits: false,
                    bot: false,
                };
                let target = open.leaving.arrive("North", look)?;
                provide_context(target);
                let bubble = aimed(bubble_frame()).child(text("North"));
                Some(view().element_ref(&target.row).child(bubble))
            }))
            .child(view().element_ref(&editor).h(px(48.)))
            .child(press(
                "send",
                Rc::new(move || {
                    open.leaving.leave("North".into(), editor, from);
                    row.set(1);
                }),
            ))
            .child(press("row", Rc::new(move || row.update(|row| *row += 1))))
            .child(press(
                "fail",
                Rc::new(move || open.failed(ClientError::Closed)),
            ))
            .child(layer(open))
    }

    fn on_its_way() -> Result<Headless, String> {
        let mut config = EngineConfig::new(Root::of::<Sent>());
        config.clock = Clock::manual(SystemTime::now());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:send")?;
        app.pause_clock()?;
        app.press("id:send")?;
        app.wait_for(COPY)?;
        Ok(app)
    }

    /// Rho's list of waiting messages takes over from our own row, and lines
    /// come above it: each time the list draws the row anew.
    #[test]
    fn the_flight_goes_on_when_its_row_is_drawn_anew() -> Result<(), String> {
        let mut app = on_its_way()?;
        app.press("id:row")?;
        assert!(app.screen().matches(COPY)?, "no row for a moment");
        app.press("id:row")?;
        assert!(app.screen().matches(COPY)?);
        app.resume_clock()?;
        app.wait_for_gone(COPY, Duration::from_secs(1))?;
        assert!(app.screen().matches("text:North")?);
        Ok(())
    }

    #[test]
    fn a_failure_ends_the_flight() -> Result<(), String> {
        let mut app = on_its_way()?;
        app.press("id:fail")?;
        assert!(!app.screen().matches(COPY)?);
        Ok(())
    }

    /// A bot that typed and posted `text`, seen from its chat.
    fn posts(app: &mut Headless, machine: &FakeMachine, text: &str) -> Result<(), String> {
        let (shells, chat) = (machine.shells(), SessionId::from("pine"));
        machine.begin("pine", "How is the trail?");
        shells.stream(&chat, StreamPart::Post(ToolStatus::Pending, None));
        app.wait_for(DOTS_SHOWN)?;
        shells.stream(&chat, StreamPart::Post(ToolStatus::Done, Some(text)));
        app.wait_for(&format!("text:{text}"))
    }

    fn bot_chat(machine: &FakeMachine) -> Result<Headless, String> {
        machine.save_session("pine", "Trails");
        let shells = machine.shells();
        shells.edit_bot(|bot| *bot = Some(Bot::new("Pine", BotFace::Cat, None, None)));
        shells.set_bot_chat("pine");
        let mut config = crate::tests::phone_config(machine, None);
        config.clock = Clock::manual(SystemTime::now());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("label:Pine")?;
        app.press("label:Pine")?;
        app.wait_for("id:composer")?;
        Ok(app)
    }

    /// Tells whether `text` waits to fade in.
    fn unseen(app: &mut Headless) -> impl Fn(&Headless, &str) -> Result<bool, String> + use<> {
        let state = Arc::new(Mutex::new((HashMap::new(), HashSet::new())));
        let seen = state.clone();
        app.observe(move |_, batch| {
            let (fades, out) = &mut *seen.lock().unwrap();
            for item in &batch.items {
                match item {
                    MountItem::AnimationBindings { id, bindings } => {
                        let mut bound = bindings.iter();
                        let fade = bound.find(|(what, _)| *what == AnimationProp::Opacity);
                        fades.insert(*id, fade.map(|(_, node)| *node));
                    }
                    MountItem::Animation(
                        AnimationOp::CreateValue { node, value } | AnimationOp::Set { node, value },
                    ) => {
                        if *value == 0. {
                            out.insert(*node);
                        } else {
                            out.remove(node);
                        }
                    }
                    _ => (),
                }
            }
        });
        move |app, text| {
            let (fades, out) = &*state.lock().unwrap();
            let nodes = app.screen().layout_nodes();
            let mut at = app.screen().id(&format!("text:{text}"))?;
            while let Some(node) = nodes.iter().find(|node| node.id == at) {
                if (fades.get(&at).copied().flatten()).is_some_and(|fade| out.contains(&fade)) {
                    return Ok(true);
                }
                at = node.parent;
            }
            Ok(false)
        }
    }

    #[test]
    fn a_typed_reply_comes_from_the_dots_and_leaves_earlier_ones_alone() -> Result<(), String> {
        let machine = FakeMachine::start_with_bot();
        let mut app = bot_chat(&machine)?;
        let unseen = unseen(&mut app);
        let done = |app: &mut Headless| {
            let shells = machine.shells();
            // Shown once the reply has landed above it.
            app.wait_for("label:Working")?;
            shells.stream(&SessionId::from("pine"), StreamPart::Done(""));
            app.wait_for_gone("label:Working", Duration::from_secs(5))
        };
        app.pause_clock()?;
        posts(&mut app, &machine, "Dry")?;
        assert!(app.screen().matches(DOTS_SHOWN)?);
        assert!(unseen(&app, "Dry")?);
        app.resume_clock()?;
        app.wait_for_gone(DOTS_SHOWN, Duration::from_secs(1))?;
        assert!(!unseen(&app, "Dry")?);
        done(&mut app)?;

        app.pause_clock()?;
        posts(&mut app, &machine, "Muddy")?;
        assert!(unseen(&app, "Muddy")?);
        assert!(!unseen(&app, "Dry")?, "the earlier reply fades again");
        app.set_environment("text size", |e| e.font_scale = 1.2)?;
        assert!(!app.screen().matches(DOTS_SHOWN)?, "new text size");
        assert!(!unseen(&app, "Muddy")?, "new text size");
        done(&mut app)?;

        machine.post("pine", "Foggy");
        app.wait_for("text:Foggy")?;
        assert!(!app.screen().matches(DOTS_SHOWN)?, "not seen typing");

        app.set_environment("still", |e| e.reduce_motion = true)?;
        posts(&mut app, &machine, "Closed")?;
        assert!(!app.screen().matches(DOTS_SHOWN)?, "Reduce Motion");
        Ok(())
    }
}
