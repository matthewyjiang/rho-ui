//! PROTOTYPE. The turn rail: a notch for each of the session's turns at the
//! transcript's left edge, after T3 Code's timeline minimap (MIT).
//!
//! It shows while the transcript scrolls and fades once it rests. The notch
//! of the turn being read is long and bright, and its neighbors swell a
//! little: a hill, which travels along the rail as the next prompt comes up
//! the window ([`reading`]). A pointer on the rail raises a second hill and
//! a card saying what the turn asked and answered; a click goes there.
//!
//! The rail is one element, drawn over the scroller after it is laid out,
//! so it reads where this frame put the rows. It keeps its own state
//! ([`Motion`]), and asks for a frame only while something of it moves.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::Duration,
};

use web_time::Instant;

use gpui_kit::base::motion::{spring, transition, Spring, Transition};
use gpui_kit::component::{ActiveTheme as _, ThemeStyled as _};
use gpui_kit::{
    canvas, div, point, quad, size, AnyElement, App, AvailableSpace, BorderStyle, Bounds,
    CursorStyle, DispatchPhase, EntityId, Hitbox, HitboxBehavior, Hsla, IntoElement, ListOffset,
    MouseButton, MouseDownEvent, MouseMoveEvent, PaintQuad, ParentElement as _, Pixels, Rems,
    ScrollEvent, SharedString, Styled as _, Task, Window,
};
use rho_ui_core::{Entry, Row, SessionTree, Timeline};

use super::{scroll::Scroll, Transcript};
use crate::design::CONTENT_WIDTH;
use crate::parts::Items;
use crate::plain;

/// Fewer turns than this need no rail.
const LEAST_TURNS: usize = 3;
/// How long the rail stays once the transcript rests.
const LINGER: Duration = Duration::from_secs(1);
/// How long it fades out. It comes in over the theme's fast duration.
const FADE_OUT: Duration = Duration::from_millis(400);
/// What smooths the hill between two frames' reading positions.
const HILL_SPRING: Spring = Spring::new(Duration::from_millis(220)).with_epsilon(0.01);
/// What smooths the pointer's hill, and the rail as turns join it.
const HOVER_SPRING: Spring = Spring::new(Duration::from_millis(160)).with_epsilon(0.01);
/// How long the transcript glides to a clicked turn.
const GLIDE: Duration = Duration::from_millis(380);

/// The gutter beside the content that has room for the whole rail; in less,
/// only ticks that take no clicks.
const GUTTER: Rems = Rems(2.5);
/// The share of the transcript's height the rail takes at most.
const TALLEST: f32 = 0.6;
/// Between two notches.
const SPACING: Rems = Rems(0.5);
/// Notches closer than this many pixels would run into one bar: turns share
/// one instead.
const CLOSEST: f32 = 5.;
/// How many notches from its top the hill reaches.
const HILL: f32 = 2.6;
/// How far below the view's top a clicked turn's prompt lands.
const LANDING: Rems = Rems(1.);

/// The rail's shape, in the gutter or in the content's inset.
#[derive(Clone, Copy)]
struct Shape {
    left: Rems,
    rest: Rems,
    peak: Rems,
}

const FULL: Shape = Shape {
    left: Rems(0.75),
    rest: Rems(0.5),
    peak: Rems(1.5),
};
const TICKS: Shape = Shape {
    left: Rems(0.1875),
    rest: Rems(0.25),
    peak: Rems(0.6875),
};

/// Pages older history in until the prompt of this message is loaded, and
/// goes there.
pub(crate) type SeekTurn = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// What the session view knows that the rail needs.
pub(crate) struct RailSource<'a> {
    /// The session's tree, if the daemon gave one.
    pub(crate) tree: Option<&'a Rc<SessionTree>>,
    pub(crate) entries: &'a [Entry],
    /// Whether older history is left to load.
    pub(crate) older: bool,
    /// Whether pages come in on the way to a turn.
    pub(crate) seeking: bool,
    pub(crate) seek: SeekTurn,
}

/// A turn of the session, loaded or not.
struct Turn {
    /// Its prompt's message.
    id: String,
    /// What the tree says of its prompt: the first 200 characters.
    listed: String,
    /// Its entry and row, once loaded.
    loaded: Option<(usize, usize)>,
}

/// The session's turns, oldest first, as last read.
#[derive(Default)]
struct Turns {
    /// What they were read from: read again once it changes.
    from: (usize, usize, Option<String>),
    all: Vec<Turn>,
    /// Where on the rail turn 0 is: older turns that join take places below
    /// it, so the others keep theirs.
    base: f32,
    /// Whether turns are missing before the first.
    cut: bool,
}

impl Turns {
    /// The prompts on `tree`'s current path, with the loaded user messages it
    /// doesn't list in their places among them: those since it was read, and
    /// a turn's second steer and later. Steers count as turns, since neither
    /// the tree nor a replay tells one from a prompt.
    fn read(tree: Option<&SessionTree>, timeline: &Timeline, entries: &[Entry]) -> Vec<Turn> {
        let mut all: Vec<Turn> = tree
            .into_iter()
            .flat_map(SessionTree::rows)
            .filter(|row| row.on_current_path() && row.is_turn())
            .filter_map(|row| row.prompt())
            .map(|prompt| Turn {
                id: prompt.message.as_str().to_owned(),
                listed: prompt.text.clone(),
                loaded: None,
            })
            .collect();
        let listed: HashMap<String, usize> = all
            .iter()
            .enumerate()
            .map(|(ix, turn)| (turn.id.clone(), ix))
            .collect();
        let loaded: Vec<(&str, (usize, usize))> = (0..timeline.turns().len())
            .filter_map(|turn| {
                let Some(Entry::User(message)) = timeline.opener(turn, entries) else {
                    return None;
                };
                let row = timeline.turns()[turn];
                let Row::Message(entry) = timeline.rows()[row] else {
                    return None;
                };
                Some((message.id(), (entry, row)))
            })
            .collect();
        // Where the next unlisted one goes: before the first listed one that
        // is loaded, then after the one before it.
        let mut next = loaded
            .iter()
            .find_map(|(id, _)| listed.get(*id).copied())
            .unwrap_or(all.len());
        let mut added = 0;
        for (id, at) in loaded {
            if let Some(ix) = listed.get(id) {
                next = ix + added;
            } else {
                all.insert(
                    next,
                    Turn {
                        id: id.to_owned(),
                        listed: String::new(),
                        loaded: None,
                    },
                );
                added += 1;
            }
            all[next].loaded = Some(at);
            next += 1;
        }
        all
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.all.iter().position(|turn| turn.id == id)
    }
}

/// What the card says of the turn under the pointer.
struct Said {
    turn: usize,
    prompt: SharedString,
    reply: Option<SharedString>,
}

/// A scroll to a clicked turn, under way.
struct Glide {
    id: String,
    /// How far below its landing the prompt was as it began.
    from: Pixels,
    /// How far it has left.
    left: Pixels,
    began: Instant,
}

/// What the rail remembers between frames.
#[derive(Default)]
struct Motion {
    turns: Rc<Turns>,
    top: Option<ListOffset>,
    /// Until when it shows, unless the pointer keeps it.
    until: Option<Instant>,
    /// Wakes the view then.
    wake: Option<Task<()>>,
    /// Drawn in the last frame, so what moves moves on from there.
    drawn: bool,
    /// The turn under the pointer.
    hovered: Option<usize>,
    said: Option<Said>,
    /// The turn a click went to, which stays the current one until the
    /// user scrolls: near the end, the view can't scroll far enough for it.
    pinned: Option<String>,
    glide: Option<Glide>,
    seeking: bool,
}

/// The rail of a transcript.
#[derive(Default)]
pub(crate) struct TurnRail {
    motion: Rc<RefCell<Motion>>,
}

/// What the rail's element works with, cloned into its closures.
#[derive(Clone)]
struct Rail {
    motion: Rc<RefCell<Motion>>,
    turns: Rc<Turns>,
    scroll: Scroll,
    items: Rc<RefCell<Items>>,
    seek: SeekTurn,
    seeking: bool,
}

/// What a frame of the rail paints.
#[derive(Default)]
struct Drawn {
    notches: Vec<PaintQuad>,
    card: Option<AnyElement>,
    /// Where it takes the pointer, and where its turns are.
    strip: Option<(Hitbox, Places)>,
}

/// Where the turns are along the rail.
#[derive(Clone, Copy)]
struct Places {
    /// The rail's middle in the window, and which place is there.
    middle: Pixels,
    at_middle: f32,
    spacing: Pixels,
}

impl Places {
    fn y(&self, place: f32) -> Pixels {
        self.middle + self.spacing * (place - self.at_middle)
    }

    fn place(&self, y: Pixels) -> f32 {
        (y - self.middle) / self.spacing + self.at_middle
    }
}

impl Transcript {
    /// The rail of the session's turns, to draw over the scroller, after it;
    /// none for a session of few turns.
    pub(crate) fn render_turn_rail(&self, source: RailSource<'_>) -> Option<impl IntoElement> {
        let RailSource {
            tree,
            entries,
            older,
            seeking,
            seek,
        } = source;
        let from = (
            tree.map_or(0, |tree| Rc::as_ptr(tree) as usize),
            entries.len(),
            entries.iter().find_map(|entry| match entry {
                Entry::User(message) => Some(message.id().to_owned()),
                _ => None,
            }),
        );
        let turns = {
            let mut motion = self.turn_rail.motion.borrow_mut();
            if motion.turns.from != from {
                let all = Turns::read(tree.map(Rc::as_ref), &self.timeline, entries);
                let was = &motion.turns;
                let before = was
                    .all
                    .first()
                    .and_then(|first| all.iter().position(|turn| turn.id == first.id));
                motion.turns = Rc::new(Turns {
                    base: before.map_or(0., |before| was.base - index(before)),
                    cut: tree.is_none() && older,
                    from,
                    all,
                });
                motion.said = None;
                motion.hovered = None;
            }
            let turns = Rc::clone(&motion.turns);
            if let Some(turn) = motion.hovered.filter(|&turn| turn < turns.all.len()) {
                if motion.said.as_ref().is_none_or(|said| said.turn != turn) {
                    motion.said = Some(self.said(&turns, turn, entries));
                }
            }
            turns
        };
        if turns.all.len() < LEAST_TURNS {
            return None;
        }
        let rail = Rail {
            motion: Rc::clone(&self.turn_rail.motion),
            turns,
            scroll: self.scroll.clone(),
            items: Rc::clone(&self.items),
            seek,
            seeking,
        };
        let painted = rail.clone();
        Some(
            canvas(
                move |bounds, window, cx| rail.prepaint(bounds, window, cx),
                move |_, drawn, window, cx| painted.paint(drawn, window, cx),
            )
            .absolute()
            .inset_0(),
        )
    }

    /// What turn `turn` asked and, if it is loaded, answered.
    fn said(&self, turns: &Turns, turn: usize, entries: &[Entry]) -> Said {
        let words = |text: &str| plain::lead(text, plain::Lead::Words);
        let Turn { listed, loaded, .. } = &turns.all[turn];
        let asked = loaded.and_then(|(entry, _)| match &entries[entry] {
            Entry::User(message) => words(message.text()),
            _ => None,
        });
        let reply = loaded.and_then(|(_, row)| {
            let turn = self.timeline.turn_of(row)?;
            let answer = self.timeline.turn_rows(turn).rev().find_map(|row| {
                match self.timeline.rows()[row] {
                    Row::Message(entry) => match &entries[entry] {
                        Entry::Agent(message) => Some(message.text()),
                        _ => None,
                    },
                    Row::Work(_) => None,
                }
            })?;
            plain::lead(answer, plain::Lead::Paragraph).or_else(|| words(answer))
        });
        Said {
            turn,
            prompt: asked
                .or_else(|| words(listed))
                .unwrap_or_else(|| "Attachment".into()),
            reply,
        }
    }
}

impl Rail {
    /// Where the loaded turns' prompts are among the scroller's items, with
    /// each turn's index.
    fn prompts(&self) -> Vec<(usize, usize)> {
        let items = self.items.borrow();
        self.turns
            .all
            .iter()
            .enumerate()
            .filter_map(|(ix, turn)| {
                let (_, row) = turn.loaded?;
                Some((ix, items.of(row..row + 1).start))
            })
            .collect()
    }

    fn item(&self, turn: usize) -> Option<usize> {
        let (_, row) = self.turns.all.get(turn)?.loaded?;
        Some(self.items.borrow().of(row..row + 1).start)
    }

    /// Whether the rail shows this frame: while the transcript scrolls by
    /// anything but its own following of the newest reply, for [`LINGER`]
    /// after, and under the pointer.
    fn shows(&self, now: Instant, view: EntityId, cx: &App) -> bool {
        let mut motion = self.motion.borrow_mut();
        let (top, following) = self.scroll.top(cx);
        let was = motion.top.replace(top);
        let scrolled = !following && was.is_some_and(|was| was != top);
        let own = self.seeking || motion.glide.is_some();
        if scrolled && !own {
            motion.pinned = None;
        }
        if scrolled || own {
            motion.until = Some(now + LINGER);
        }
        let until = motion.until.filter(|&until| until > now);
        if until.is_some() && motion.wake.is_none() {
            let state = Rc::downgrade(&self.motion);
            motion.wake = Some(cx.spawn(async move |cx| loop {
                let now = cx.background_executor().now();
                let Some(state) = state.upgrade() else {
                    break;
                };
                let left = (state.borrow().until)
                    .and_then(|until| until.checked_duration_since(now))
                    .filter(|left| !left.is_zero());
                let Some(left) = left else {
                    state.borrow_mut().wake = None;
                    cx.update(|cx| cx.notify(view));
                    break;
                };
                drop(state);
                cx.background_executor().timer(left).await;
            }));
        }
        until.is_some() || motion.hovered.is_some()
    }

    fn prepaint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Drawn {
        let now = cx.background_executor().now();
        let shows = self.shows(now, window.current_view(), cx);
        self.land_sought(now, window, cx);
        let rem = window.rem_size();
        let count = self.turns.all.len();
        let gutter = (bounds.size.width - CONTENT_WIDTH.to_pixels(rem)) / 2.;
        let full = gutter >= GUTTER.to_pixels(rem);
        let shape = if full { FULL } else { TICKS };

        let fade = if shows {
            cx.theme().motion_tokens().duration_fast
        } else {
            FADE_OUT
        };
        let target = if shows { 1. } else { 0. };
        let shown: f32 = transition("turn-rail-shown", target, Transition::new(fade), window, cx);
        // What appears is where it belongs already.
        let travel = std::mem::replace(&mut self.motion.borrow_mut().drawn, shown > 0.);

        let base = self.turns.base;
        let settle = HOVER_SPRING.with_travel(travel);
        let first = spring("turn-rail-first", base, settle, window, cx);
        let last = spring(
            "turn-rail-last",
            base + index(count - 1),
            settle,
            window,
            cx,
        );
        let tallest = bounds.size.height * TALLEST;
        let spacing = SPACING.to_pixels(rem).min(tallest / (last - first).max(1.));
        let places = Places {
            middle: bounds.center().y.round(),
            at_middle: f32::midpoint(first, last),
            spacing,
        };

        let mut drawn = Drawn::default();
        if full {
            let half = SPACING.to_pixels(rem);
            let (top, bottom) = (places.y(first) - half, places.y(last) + half);
            let strip = Bounds::new(
                point(bounds.left(), top),
                size(GUTTER.to_pixels(rem), bottom - top),
            );
            let hitbox = window.insert_hitbox(strip, HitboxBehavior::BlockMouseExceptScroll);
            drawn.strip = Some((hitbox, places));
        }
        if shown <= 0. {
            return drawn;
        }

        let pinned = {
            let motion = self.motion.borrow();
            (motion.pinned.as_deref()).and_then(|id| self.turns.index_of(id))
        };
        let read = pinned
            .map(index)
            .or_else(|| self.reading(rem))
            .unwrap_or(index(count - 1));
        let hill = HILL_SPRING.with_travel(travel);
        let read = spring("turn-rail-read", base + read, hill, window, cx);

        let hovered = self.motion.borrow().hovered;
        let target = if hovered.is_some() { 1. } else { 0. };
        let policy = Transition::new(cx.theme().motion_tokens().duration_fast);
        let pointed: f32 = transition("turn-rail-pointed", target, policy, window, cx);
        let said = self.motion.borrow().said.as_ref().map(|said| said.turn);
        let under = base + index(hovered.or(said).unwrap_or_default());
        // From nothing, the hill rises where the pointer is.
        let follow = HOVER_SPRING.with_travel(pointed > 0.);
        let under = spring("turn-rail-under", under, follow, window, cx);

        drawn.notches = self.notches(
            places,
            (first, last),
            (read, under, pointed),
            shown,
            (bounds.left(), shape),
            window,
            cx,
        );
        if pointed > 0. {
            drawn.card = self.card(places.y(under), pointed, bounds, window, cx);
        }
        drawn
    }

    #[expect(clippy::too_many_arguments, reason = "a prototype")]
    fn notches(
        &self,
        places: Places,
        (first, last): (f32, f32),
        (read, under, pointed): (f32, f32, f32),
        shown: f32,
        (left, shape): (Pixels, Shape),
        window: &Window,
        cx: &App,
    ) -> Vec<PaintQuad> {
        let rem = window.rem_size();
        let ink = cx.theme().foreground;
        let left = left + shape.left.to_pixels(rem);
        let (rest, peak) = (shape.rest.to_pixels(rem), shape.peak.to_pixels(rem));
        // As the rail comes and goes, its notches grow out of the edge.
        let grown = 0.5 + 0.5 * shown;
        let notch = |y: Pixels, height: f32, alpha: f32| {
            let long = (rest + (peak - rest) * height) * grown;
            stroke(left, y, long, 2. + height, ink.opacity(alpha * shown))
        };
        // How many turns share a notch, at places that don't depend on how
        // many turns there are, so notches stay put as turns join.
        let share = (CLOSEST / f32::from(places.spacing)).ceil().max(1.);
        let apart = places.spacing * share;
        let mut notches = Vec::new();
        let mut group = (first / share).floor();
        while group * share <= last {
            let from = (group * share).max(first);
            let to = (group * share + share - 1.).min(last);
            group += 1.;
            if to < from {
                continue;
            }
            let y = places.y(f32::midpoint(from, to));
            let height = |top: f32| hill((places.y(top) - y) / apart);
            let current = height(read);
            let hover = height(under) * pointed;
            notches.push(notch(
                y,
                current.max(hover),
                (0.24 + 0.71 * current).max(0.24 + 0.4 * hover),
            ));
        }
        if self.turns.cut {
            for (n, alpha) in [(1., 0.16), (2., 0.1), (3., 0.05)] {
                notches.push(notch(places.y(first) - apart * n, 0., alpha));
            }
        }
        notches
    }

    /// The card beside the turn under the pointer.
    fn card(
        &self,
        y: Pixels,
        shown: f32,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let rem = window.rem_size();
        let mut card = {
            let motion = self.motion.borrow();
            let said = motion.said.as_ref()?;
            div()
                .w(Rems(20.))
                .popover_style(cx)
                .px_3()
                .py_2()
                .text_sm()
                .opacity(shown)
                .child(div().line_clamp(2).child(said.prompt.clone()))
                .children(said.reply.clone().map(|reply| {
                    div()
                        .mt_1()
                        .line_clamp(3)
                        .text_color(cx.theme().muted_foreground)
                        .child(reply)
                }))
                .into_any_element()
        };
        let room = size(AvailableSpace::MinContent, AvailableSpace::MinContent);
        let height = card.layout_as_root(room, window, cx).height;
        let margin = Rems(0.5).to_pixels(rem);
        let top = (y - height / 2.)
            .min(bounds.bottom() - margin - height)
            .max(bounds.top() + margin);
        let left = bounds.left() + GUTTER.to_pixels(rem);
        card.prepaint_at(point(left, top.round()), window, cx);
        Some(card)
    }

    fn paint(&self, drawn: Drawn, window: &mut Window, cx: &mut App) {
        for notch in drawn.notches {
            window.paint_quad(notch);
        }
        if let Some(mut card) = drawn.card {
            card.paint(window, cx);
        }
        // The user takes over from a glide.
        let motion = Rc::clone(&self.motion);
        window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
            if phase == DispatchPhase::Capture {
                let mut motion = motion.borrow_mut();
                motion.glide = None;
                motion.pinned = None;
            }
        });
        let view = window.current_view();
        let Some((hitbox, places)) = drawn.strip else {
            self.motion.borrow_mut().hovered = None;
            return;
        };
        window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
        let turn_at = {
            let turns = Rc::clone(&self.turns);
            move |y: Pixels| {
                let last = turns.all.len() - 1;
                nearest(places.place(y) - turns.base, last)
            }
        };
        let motion = Rc::clone(&self.motion);
        window.on_mouse_event({
            let (hitbox, turn_at) = (hitbox.clone(), turn_at.clone());
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                // A selection dragged over it from the transcript goes on.
                let on = hitbox.is_hovered(window) && event.pressed_button.is_none();
                let hovered = on.then(|| turn_at(event.position.y));
                let mut motion = motion.borrow_mut();
                if motion.hovered != hovered {
                    motion.hovered = hovered;
                    if hovered.is_none() {
                        motion.until = Some(cx.background_executor().now() + LINGER);
                    }
                    cx.notify(view);
                }
            }
        });
        let rail = self.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && hitbox.is_hovered(window)
            {
                cx.stop_propagation();
                window.prevent_default();
                rail.go(turn_at(event.position.y), window, cx);
                cx.notify(view);
            }
        });
    }

    /// Goes to turn `turn`: over there if it is on screen, or else with a
    /// jump to half a view short of it. One that isn't loaded is sought.
    fn go(&self, turn: usize, window: &mut Window, cx: &mut App) {
        let id = self.turns.all[turn].id.clone();
        self.motion.borrow_mut().pinned = Some(id.clone());
        if self.turns.all[turn].loaded.is_some() {
            self.glide_to(turn, cx.background_executor().now(), window, cx);
        } else {
            (self.seek)(&id, window, cx);
        }
    }

    /// Once the pages brought in the turn a click went to, lands on it as
    /// on any other.
    fn land_sought(&self, now: Instant, window: &Window, cx: &App) {
        let was = std::mem::replace(&mut self.motion.borrow_mut().seeking, self.seeking);
        if !was || self.seeking || cx.reduce_motion() {
            return;
        }
        let pinned = self.motion.borrow().pinned.clone();
        let turn = pinned.and_then(|id| self.turns.index_of(&id));
        if let Some(turn) = turn {
            let rail = self.clone();
            window.on_next_frame(move |window, cx| rail.glide_to(turn, now, window, cx));
        }
    }

    fn glide_to(&self, turn: usize, now: Instant, window: &Window, cx: &mut App) {
        let Some(item) = self.item(turn) else {
            return;
        };
        let landing = LANDING.to_pixels(window.rem_size());
        if cx.reduce_motion() {
            self.scroll.place(item, landing, cx);
            return;
        }
        let (view, drawn) = self.scroll.drawn();
        let first = drawn.keys().next().copied();
        let seen = drawn.get(&item).copied();
        let from = if let Some(at) = seen {
            at.top() - view.top() - landing
        } else {
            let half = view.size.height / 2.;
            let below = first.is_some_and(|first| item > first);
            let from = if below { half } else { -half };
            self.scroll.place(item, landing + from, cx);
            from
        };
        self.motion.borrow_mut().glide = Some(Glide {
            id: self.turns.all[turn].id.clone(),
            from,
            left: from,
            began: now,
        });
        let rail = self.clone();
        if seen.is_some() {
            rail.book_glide(window);
        } else {
            // The jump is drawn first: a step goes by where the rows are.
            window.on_next_frame(move |window, _| rail.book_glide(window));
        }
    }

    fn book_glide(self, window: &Window) {
        window.on_next_frame(move |window, cx| {
            if self.glide(window, cx) {
                self.book_glide(window);
            }
        });
    }

    /// Scrolls a glide's next step; whether there are more.
    fn glide(&self, window: &Window, cx: &mut App) -> bool {
        let now = cx.background_executor().now();
        let easing = cx.theme().motion_tokens().easing_move.clone();
        let landing = LANDING.to_pixels(window.rem_size());
        let step = {
            let mut motion = self.motion.borrow_mut();
            let turns = Rc::clone(&motion.turns);
            let Some(glide) = &mut motion.glide else {
                return false;
            };
            let through = now.duration_since(glide.began).as_secs_f32() / GLIDE.as_secs_f32();
            let left = glide.from * (1. - easing.sample(through.min(1.)));
            // Rows measured on the way move it: go by where it is drawn.
            let row = turns
                .index_of(&glide.id)
                .and_then(|turn| turns.all[turn].loaded);
            let item = row.map(|(_, row)| self.items.borrow().of(row..row + 1).start);
            let (view, drawn) = self.scroll.drawn();
            let at = item.and_then(|item| drawn.get(&item).copied());
            let is = at.map_or(glide.left, |at| at.top() - view.top() - landing);
            glide.left = left;
            if through >= 1. {
                motion.glide = None;
                motion.until = Some(now + LINGER);
            }
            (is - left, through < 1.)
        };
        self.scroll.by(step.0, cx);
        step.1
    }

    /// Which turn is being read, and how far on to the next, as last drawn.
    fn reading(&self, rem: Pixels) -> Option<f32> {
        let (view, drawn) = self.scroll.drawn();
        let whole = self.items.borrow().lead() == 0;
        let last = self.items.borrow().len().checked_sub(1)?;
        reading(&self.prompts(), &drawn, view, whole, last, rem)
    }
}

/// Which turn is being read, and how far on to the next.
///
/// A turn is read while its prompt is the last at or above a line three
/// tenths down the view. As the next prompt comes up from below to the line,
/// the reading moves on to it, so a long turn holds the hill still, and a
/// prompt passing by carries it. Near the start of the conversation the line
/// goes up to the view's top, and near its end down to the bottom, so that
/// the first turn and the last each get their time.
fn reading(
    prompts: &[(usize, usize)],
    drawn: &BTreeMap<usize, Bounds<Pixels>>,
    view: Bounds<Pixels>,
    whole: bool,
    last: usize,
    rem: Pixels,
) -> Option<f32> {
    let tall = view.size.height;
    let (&first, _) = drawn.first_key_value()?;
    let far = tall * 2.;
    // How far the view is from either end, if it is near.
    let above = match drawn.get(&0) {
        Some(at) if whole => (view.top() - at.top()).max(Pixels::ZERO),
        _ => far,
    };
    let below = drawn
        .get(&last)
        .map_or(far, |at| (at.bottom() - view.bottom()).max(Pixels::ZERO));
    let usual = tall * 0.3;
    let line = if above + below < tall {
        // Hardly taller than the view: from its top to its bottom.
        let all = (above + below).max(rem / 16.);
        tall * (above / all)
    } else {
        above.min(usual) + (tall - below).max(usual) - usual
    };
    let line = view.top() + line;
    let top = |item: usize| drawn.get(&item).map(Bounds::top);
    // The last prompt above the line: out of view, or drawn above it.
    let next = prompts
        .partition_point(|&(_, item)| item < first || top(item).is_some_and(|top| top <= line));
    let Some(now) = next.checked_sub(1) else {
        return prompts.first().map(|&(turn, _)| index(turn));
    };
    let (turn, item) = prompts[now];
    let Some((&(next, below), next_top)) = prompts
        .get(next)
        .and_then(|next| Some((next, top(next.1)?)))
    else {
        return Some(index(turn));
    };
    debug_assert!(below > item);
    let reach = (tall * 0.45).min(view.bottom() - line);
    let reach = top(item).map_or(reach, |top| reach.min(next_top - top));
    let on = 1. - ((next_top - line) / reach.max(rem / 16.)).clamp(0., 1.);
    Some(index(turn) + (index(next) - index(turn)) * on)
}

/// How high the hill is `away` notches from its top, from `0.` to `1.`.
fn hill(away: f32) -> f32 {
    let away = (away.abs() / HILL).min(1.);
    0.5 + 0.5 * (away * std::f32::consts::PI).cos()
}

/// A notch `long` from `left`, `thick` pixels thick around `y`.
#[expect(
    clippy::disallowed_methods,
    reason = "a stroke's thickness is physical geometry"
)]
fn stroke(left: Pixels, y: Pixels, long: Pixels, thick: f32, ink: Hsla) -> PaintQuad {
    let thick = gpui_kit::px(thick);
    quad(
        Bounds::new(point(left, y - thick / 2.), size(long, thick)),
        thick / 2.,
        ink,
        Pixels::ZERO,
        gpui_kit::transparent_black(),
        BorderStyle::default(),
    )
}

#[expect(clippy::cast_precision_loss, reason = "a session has few turns")]
fn index(turn: usize) -> f32 {
    turn as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to the turns there are"
)]
fn nearest(place: f32, last: usize) -> usize {
    (place.round().max(0.) as usize).min(last)
}
