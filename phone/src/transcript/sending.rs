//! A message on its way from the message box to its place in the conversation.
//!
//! The row takes its place at once, unseen. A copy above the list, which would
//! cut it off at its edge, moves there from the words in the box, and the rows
//! already there move up from where they were. Only pictures move: nothing is
//! laid out again, and NSH plays it without work here.
//!
//! A bot's reply comes out of its typing dots in the same way. The rows start
//! lower by what the list grew, so its bubble starts right where the dots were
//! and needs no copy: it opens there while it moves up with the others.

use super::{bubble_frame, personal};
use crate::{
    bot_chat::indicator_of,
    bubble::chat_frame,
    design::{BODY, SIBLING, ink},
    session::Open,
};
use nsh_core::{ClipInset, TransformKind, animation::Easing, prelude::*};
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
/// By then the copy is out of the message box.
const AWAY_MS: u64 = 180;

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
    /// What `kept` and `boxed_height` are until it moves.
    kept: Points,
    box_height: Points,
    /// Whether it moves, after its places are measured.
    moves: bool,
    /// Whether its row is gone, until the list draws it elsewhere.
    lost: bool,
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
    left: Signal<Option<Departure>>,
    copy: Signal<Option<Copy>>,
    flight: Signal<Option<Flight>>,
    layer: ElementRef,
    /// The one on its way. An older one that ends changes nothing.
    trip: Signal<u32>,
    /// The heights of the list and of all that is in it.
    pub(super) list: Signal<(Points, Points)>,
    /// The trip whose row isn't seen, as the copy stands for it.
    unseen: Signal<Option<u32>>,
    /// The trip whose row takes no room until it can move up with the
    /// others: they would be seen there before they start.
    held: Signal<Option<u32>>,
    /// What shows below the last message, such as that an agent works.
    below: ElementRef,
    height: Signal<Points>,
    /// The height that keeps until the rows move, so that they move once.
    kept: Signal<Option<Points>>,
    /// It isn't seen again until the message has landed above it.
    rest: AnimatedValue,
    /// The height the box keeps until the rows move, so that they don't first
    /// sink as it gets smaller.
    boxed_height: Signal<Option<Points>>,
    /// Whether the message box shows nothing, as the copy is still over it.
    clear: Signal<bool>,
    across: AnimatedValue,
    down: AnimatedValue,
    fill: AnimatedValue,
    /// The words in the lines of the box, and in those of the bubble.
    boxed: AnimatedValue,
    words: AnimatedValue,
    /// How far the rows still are below their places.
    pub(super) rows: AnimatedValue,
    /// The trip that is a bot's reply, and how far its bubble is.
    growth: Signal<Option<(u32, Growth)>>,
    /// Its fades.
    fades: Signal<Option<Fades>>,
}

fn to(value: &AnimatedValue, to: f32, ms: f32) -> Animation {
    Animation::timing(value, to, Timing::new(ms, Easing::EaseInOut))
}

impl Sending {
    pub(crate) fn new() -> Self {
        Self {
            owner: Owner::current(),
            left: signal_with(None, SignalEquals::Never),
            copy: signal(None),
            flight: signal_with(None, SignalEquals::Never),
            layer: element_ref(),
            trip: signal(0),
            list: signal((px(0.), px(0.))),
            unseen: signal(None),
            held: signal(None),
            below: element_ref(),
            height: signal(px(0.)),
            kept: signal(None),
            rest: animated_value(1.),
            boxed_height: signal(None),
            clear: signal(false),
            across: animated_value(0.),
            down: animated_value(0.),
            fill: animated_value(0.),
            boxed: animated_value(1.),
            words: animated_value(0.),
            rows: animated_value(0.),
            growth: signal(None),
            fades: signal_with(None, SignalEquals::Never),
        }
    }

    fn spawn(self, work: impl Future<Output = ()> + 'static) {
        self.owner.run(|| untracked(|| spawn(work)));
    }

    /// `content` goes below the last message, and moves with the messages.
    pub(super) fn below(self, content: View) -> View {
        view()
            .style_when(
                move || self.kept.get().is_some(),
                move |s| s.h(self.kept.get().unwrap_or_default()).overflow_hidden(),
            )
            .bind_opacity(&self.rest)
            .bind_transform(TransformKind::TranslateY, &self.rows)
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
        self.kept.set(Some(self.height.get_untracked()));
        let at = signal(None);
        let left = Departure {
            text,
            editor,
            from,
            at,
        };
        self.left.set(Some(left.clone()));
        self.spawn(async move { at.set(self.measured(&left).await) });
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

    /// Nothing leaves the box, or what did is in its place.
    pub(crate) fn stay(self) {
        self.left.set(None);
        self.land();
    }

    /// The box has `text` now. The one that left may be told once more.
    pub(crate) fn write(self, text: &str) {
        let next = |left: &Departure| left.text != text && !text.is_empty();
        let waits = self
            .left
            .with_untracked(|left| left.as_ref().is_some_and(next));
        let lost = self.flight.with_untracked(|flight| {
            (flight.as_ref()).is_some_and(|flight| flight.lost && next(&flight.left))
        });
        if waits || lost {
            self.stay();
        }
    }

    /// Rho has answered. The row comes with the answer, or without the box.
    pub(crate) fn answered(self) {
        let trip = self.trip.get_untracked();
        self.spawn(async move {
            // The list draws the row after this.
            let _ = next_frame().await;
            let _ = next_frame().await;
            if self.trip.get_untracked() == trip && self.left.with_untracked(Option::is_some) {
                self.boxed_height.set(None);
                self.kept.set(None);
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
        let left = self.left.get_untracked()?;
        if left.text.trim() != text.trim() {
            return None;
        }
        let (kept, box_height) = (self.kept.get_untracked(), self.boxed_height.get_untracked());
        // Rho may have answered long before.
        let kept = kept.unwrap_or_else(|| self.height.get_untracked());
        let box_height = box_height.unwrap_or(left.from.empty);
        self.stay();
        let trip = self.trip.get_untracked();
        let target = self.target(trip, 0);
        self.kept.set(Some(kept));
        self.boxed_height.set(Some(box_height));
        self.unseen.set(Some(trip));
        self.held.set(Some(trip));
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
        self.flight.set(Some(Flight {
            left,
            look,
            target,
            kept,
            box_height,
            moves: false,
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
            let up = self.up(row, below, kept, box_height - left.from.empty);
            place.origin.y -= up;
            let corner = place.origin + layer;
            let words = corner.y + place.size.height - look.inset().y;
            self.across
                .set((start.words.x - corner.x - look.inset().x).0);
            self.down.set((start.words.y - words).0);
            self.rows.set(up.0);
            self.held.set(None);
            self.kept.set(None);
            self.boxed_height.set(None);
            let tall = place.size.height - look.inset().y * 2.;
            if left.from.single && tall < px(33.) * font_scale() {
                self.boxed.set(0.);
                self.words.set(1.);
            }
            self.copy.set(Some(left.copy(look, start, place)));
            self.change(|flight| flight.moves = true);
            self.spawn(async move {
                timer(std::time::Duration::from_millis(AWAY_MS)).await;
                if self.trip.get_untracked() == trip {
                    self.clear.set(false);
                }
            });
            let moves = [
                to(&self.across, 0., TRAVEL_MS),
                to(&self.down, 0., TRAVEL_MS),
                to(&self.rows, 0., TRAVEL_MS),
                to(&self.fill, 1., FADE_MS),
                to(&self.boxed, 0., FADE_MS * 0.5),
                to(&self.words, 1., FADE_MS),
                to(&self.rest, 0., FADE_MS),
            ];
            self.fly(trip, moves).await;
        });
    }

    /// Plays `moves`, and then shows what is below the message.
    async fn fly(self, trip: u32, moves: impl IntoIterator<Item = Animation>) {
        let landed = Animation::parallel(moves).start().await;
        if landed && self.trip.get_untracked() == trip {
            self.land();
            self.rest.set(0.);
            let _ = to(&self.rest, 1., FADE_MS).start().await;
        }
    }

    /// How far the rows move up when `row` and `below` take their room, and the
    /// list gets `taller`.
    fn up(
        self,
        row: Measurement,
        below: Option<Measurement>,
        kept: Points,
        taller: Points,
    ) -> Points {
        let (shown, content) = self.list.get_untracked();
        let below = below.map_or(px(0.), |below| below.frame.size.height);
        let grown = row.frame.size.height + below - kept;
        let end = |shown: Points, content: Points| (content - shown).max(px(0.));
        end(shown + taller, content + grown) - end(shown, content)
    }

    /// The reply that the bot was seen typing is being drawn: it comes from the
    /// dots, unless a message of the person is on its way.
    pub(super) fn receive(self) -> Option<Target> {
        let busy = self.left.with_untracked(Option::is_some)
            || self.flight.with_untracked(Option::is_some);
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
        self.fades.set(Some(fades));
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
        self.kept.set(Some(kept));
        self.unseen.set(Some(trip));
        self.held.set(Some(trip));
        self.growth.set(Some((trip, Growth::Dots)));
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
            // One that fills the screen would push all else through it.
            if row.frame.size.height < self.list.get_untracked().0 {
                self.rows.set(self.up(row, below, kept, px(0.)).0);
            }
            self.unseen.set(None);
            self.held.set(None);
            self.kept.set(None);
            // The bubble shows as large as the dots before it opens.
            let _ = next_frame().await;
            if self.trip.get_untracked() != trip {
                return;
            }
            self.growth.set(Some((trip, Growth::Open)));
            let say = Timing {
                delay_ms: FADE_MS,
                ..Timing::new(SAY_MS, Easing::EaseInOut)
            };
            let moves = [
                to(&self.rows, 0., TRAVEL_MS),
                to(&fades.dots, 0., FADE_MS),
                Animation::timing(&fades.words, 1., say),
            ];
            self.fly(trip, moves).await;
        });
        Some(target)
    }

    fn growth(self, target: Target) -> Option<Growth> {
        let (trip, growth) = self.growth.get()?;
        (trip == target.trip).then_some(growth)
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
        let flight = self.flight.get_untracked()?;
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
        if flight.moves {
            self.aim();
        } else {
            self.take_off(target.trip);
        }
        Some(target)
    }

    fn change(self, change: impl FnOnce(&mut Flight)) {
        self.flight.update(|flight| {
            if let Some(flight) = flight {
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
        (self.flight.get_untracked()).filter(|flight| flight.target.trip == trip)
    }

    /// Aims again: the message box got smaller, or something came below.
    fn aim(self) {
        let Some(Flight {
            target,
            moves: true,
            ..
        }) = self.flight.get_untracked()
        else {
            return;
        };
        self.spawn(async move {
            if let Some((_, place)) = self.place(target).await
                && (self.flying(target.trip)).is_some_and(|now| now.target.turn == target.turn)
            {
                self.copy.update(|copy| {
                    if let Some(copy) = copy {
                        copy.place.origin = place.origin;
                    }
                });
            }
        });
    }

    pub(super) fn sees(self, trip: u32) -> bool {
        self.unseen.get() != Some(trip)
    }

    pub(super) fn holds(self, trip: u32) -> bool {
        self.held.get() == Some(trip)
    }

    /// Whether the message box shows nothing, as the copy is still over it.
    pub(crate) fn away(self) -> bool {
        self.clear.get()
    }

    /// Whether the copy stands for `text` in the message box, which empties
    /// only once Rho has answered.
    pub(crate) fn covers(self, text: &str) -> bool {
        self.copy
            .with(|copy| copy.as_ref().is_some_and(|copy| copy.text == text))
    }

    /// Puts everything in its place at once.
    fn land(self) {
        self.trip.update(|trip| *trip = trip.wrapping_add(1));
        self.kept.set(None);
        self.boxed_height.set(None);
        self.clear.set(false);
        self.flight.set(None);
        self.copy.set(None);
        self.unseen.set(None);
        self.held.set(None);
        self.growth.set(None);
        if let Some(fades) = self.fades.get_untracked() {
            fades.words.set(1.);
            self.fades.set(None);
        }
        for value in [self.across, self.down, self.rows, self.fill, self.words] {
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
        untracked(|| sending.stay());
    });
    effect(move || {
        sending.list.get();
        sending.aim();
    });
    let copy = computed(move || {
        sending.copy.with(|copy| {
            let copy = copy.as_ref()?;
            Some((copy.text.clone(), copy.look, copy.line, copy.width))
        })
    });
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
                    .bind_transform(TransformKind::TranslateX, &sending.across)
                    .bind_transform(TransformKind::TranslateY, &sending.down)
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
    use rho_mobile_core::{Client, ClientError, FakeMachine};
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
        assert_eq!(app.screen().count("text:North")?, 1);

        app.set_environment("still", |e| e.reduce_motion = true)?;
        send(&mut app, "West")?;
        app.wait_for("text:West")?;
        assert!(!app.screen().matches(COPY)?, "Reduce Motion");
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
        app.wait_for(&format!("text:{text}"))?;
        app.wait_for("label:Working")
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
