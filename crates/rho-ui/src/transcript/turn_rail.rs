//! The turn rail: a notch for each of the session's turns at the
//! transcript's left edge. The idea is T3 Code's timeline minimap.
//!
//! It shows while the transcript scrolls and fades once it rests. The notch
//! of the turn being read ([`reading`]) is long and bright, and its neighbors
//! swell a little: a hill, which travels along the rail as the next prompt
//! comes up the window. A pointer on the rail raises a second hill and a card
//! saying what the turn asked and answered; a click goes there ([`jump`]).
//! Its turns are those of the session's tree, loaded or not ([`turns`]).
//!
//! In a window with no gutter beside the content the rail is only ticks at
//! the edge, which take no clicks; nor does it take a finger's taps. On a
//! phone's page, whose text starts right beside the ticks, it shows only with
//! the keyboard on it.
//!
//! It is painted over the scroller after that is laid out, so it reads where
//! this frame put the rows, and asks for a frame only while something of it
//! moves. Its one element with a size is its Tab stop, a slider.

mod jump;
mod reading;
mod turns;

use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::{Rc, Weak},
    time::Duration,
};

use web_time::Instant;

use gpui_kit::base::motion::{spring, transition, Spring, Transition};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, ElementExt as _, ThemeStyled as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, point, quad, relative, size, AccessibleAction, Action, AnyElement, App,
    AvailableSpace, BorderStyle, Bounds, CursorStyle, DispatchPhase, EntityId, FocusHandle, Hitbox,
    HitboxBehavior, Hsla, InteractiveElement as _, IntoElement, KeyBinding, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, Orientation, PaintQuad, ParentElement as _,
    Pixels, Rems, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
};
use rho_ui_core::{Entry, Row, SessionTree};

pub(crate) use jump::{draws_surface, surface_entry, Beside, Goal, Landed, Way};
use jump::{Jump, Stage};
use reading::{reading, Screen};
use turns::{Known, Turns};

use super::{scroll::Scroll, Transcript};
use crate::design::CONTENT_WIDTH;
use crate::parts::{Edit, Items};
use crate::settings::Settings;
use crate::{plain, window_fit, words};

/// Fewer turns than this need no rail.
const LEAST_TURNS: usize = 3;
/// How long the rail stays once the transcript rests.
const LINGER: Duration = Duration::from_secs(1);
/// How long it fades out. It comes in over the theme's fast duration.
const FADE_OUT: Duration = Duration::from_millis(400);
/// How long the notch of a turn that is sought takes to dim and brighten.
const PULSE: Duration = Duration::from_millis(1200);
/// How long the pane keeps its width once a panel beside it is in place: a
/// slide has frames that look alike.
const SETTLED: Duration = Duration::from_millis(100);
/// What smooths the hill between two frames' reading positions.
const HILL_SPRING: Spring = Spring::new(Duration::from_millis(220)).with_epsilon(0.01);
/// What smooths the pointer's hill, and the rail as turns join it.
const HOVER_SPRING: Spring = Spring::new(Duration::from_millis(160)).with_epsilon(0.01);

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
/// How wide the card is, in a window that has the room.
const CARD: Rems = Rems(20.);
/// Between the card and what is around it.
const CARD_MARGIN: Rems = Rems(0.5);

/// How many bytes of a prompt or a reply are read for the card.
const READ: usize = 4096;

/// The key context of the rail with the keyboard.
const CONTEXT: &str = "TurnRail";

/// A key on the rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = rho_ui, no_json)]
enum RailKey {
    Up,
    Down,
    First,
    Last,
    Go,
    Leave,
}

pub(crate) fn init(cx: &mut App) {
    let bind = |key, does| KeyBinding::new(key, does, Some(CONTEXT));
    cx.bind_keys([
        bind("up", RailKey::Up),
        bind("down", RailKey::Down),
        bind("home", RailKey::First),
        bind("end", RailKey::Last),
        bind("enter", RailKey::Go),
        bind("escape", RailKey::Leave),
    ]);
}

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

/// Goes to the turn of a prompt, by its message.
pub(crate) type GoTo = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;
/// Gives the keyboard back to the session.
pub(crate) type Leave = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the session view gives the rail.
pub(crate) struct RailSource<'a> {
    /// The session's tree, if the daemon gave one.
    pub(crate) tree: Option<&'a Rc<SessionTree>>,
    pub(crate) entries: &'a [Entry],
    /// Whether older history is left to load.
    pub(crate) older: bool,
    /// The session view, which draws the rail.
    pub(crate) view: EntityId,
    pub(crate) go: GoTo,
    pub(crate) leave: Leave,
}

/// The transcript's turns, and what its rail remembers.
pub(super) struct TurnRail {
    known: Known,
    jump: Rc<RefCell<Option<Jump>>>,
    motion: Rc<RefCell<Motion>>,
    focus: FocusHandle,
}

impl TurnRail {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            known: Known::default(),
            jump: Rc::default(),
            motion: Rc::default(),
            focus: cx.focus_handle(),
        }
    }

    /// Prompts came or went, or their rows moved.
    pub(super) fn turns_changed(&self) {
        self.known.changed();
    }

    /// The scroller's items changed as `edit` says.
    pub(super) fn spliced(&self, edit: &Edit) {
        let mut motion = self.motion.borrow_mut();
        motion.tops = std::mem::take(&mut motion.tops)
            .into_iter()
            .filter_map(|(item, top)| Some((edit.moved(item)?, top)))
            .collect();
    }
}

/// What the rail remembers between frames.
#[derive(Default)]
struct Motion {
    /// Where the last frame drew the items on screen, down from the view's
    /// top: the transcript scrolled once they all moved.
    tops: BTreeMap<usize, Pixels>,
    /// Until when it shows, unless something keeps it.
    until: Option<Instant>,
    /// Wakes the view then.
    wake: Option<Task<()>>,
    /// Drawn in the last frame, so what moves moves on from there.
    drawn: bool,
    room: Option<Room>,
    /// The turn being read.
    current: usize,
    /// The turn under the pointer.
    hovered: Option<SharedString>,
    /// The turn the keyboard is at, while the rail has it.
    chosen: Option<SharedString>,
    said: Option<Said>,
    /// What a screen reader says of the turn it is at.
    spoken: Option<(SharedString, SharedString)>,
}

impl Motion {
    /// The turn the keyboard is at, or else the one read.
    fn at(&self, turns: &Turns) -> usize {
        let chosen = self.chosen.as_ref().and_then(|id| turns.index_of(id));
        chosen.unwrap_or(self.current).min(turns.all.len() - 1)
    }
}

/// How the pane was laid out, and whether it has room for the whole rail.
#[derive(Clone, Copy)]
struct Room {
    width: Pixels,
    /// When it became that wide.
    since: Instant,
    full: bool,
}

/// What the card says of a turn.
struct Said {
    id: SharedString,
    /// How much of its answer was read, which grows as it streams in.
    answered: usize,
    prompt: SharedString,
    reply: Option<SharedString>,
}

/// What the rail's element works with, cloned into its closures.
#[derive(Clone)]
struct Rail {
    motion: Rc<RefCell<Motion>>,
    jump: Rc<RefCell<Option<Jump>>>,
    focus: FocusHandle,
    turns: Rc<Turns>,
    /// Whether turns are missing before the first.
    cut: bool,
    scroll: Scroll,
    items: Rc<RefCell<Items>>,
    view: EntityId,
    go: GoTo,
    leave: Leave,
}

/// What a frame of the rail paints.
#[derive(Default)]
struct Drawn {
    notches: Vec<PaintQuad>,
    card: Option<AnyElement>,
    /// Where it takes the pointer, and where its turns are.
    strip: Option<(Hitbox, Places)>,
    /// Leaves what is selected as a press there jumps. Not a finger's, which
    /// the rail leaves to the transcript.
    keeps: Option<AnyElement>,
}

/// Where the turns are along the rail.
#[derive(Clone, Copy)]
struct Places {
    /// The rail's middle in the window, and which place is there.
    middle: Pixels,
    at_middle: f32,
    spacing: Pixels,
    first: f32,
    last: f32,
}

impl Places {
    fn y(&self, place: f32) -> Pixels {
        self.middle + self.spacing * (place - self.at_middle)
    }

    fn place(&self, y: Pixels) -> f32 {
        (y - self.middle) / self.spacing + self.at_middle
    }
}

/// What the notches stand out by this frame.
struct Hills {
    /// How far the rail has come in, from `0.` to `1.`.
    shown: f32,
    /// The place being read.
    read: f32,
    /// The place pointed at, and how far that hill has risen.
    under: f32,
    pointed: f32,
    /// The place sought, and how bright its notch is.
    sought: Option<(f32, f32)>,
}

impl Transcript {
    /// The rail of the session's turns, to draw over the scroller, after it;
    /// none for a session of few turns, or with the setting off.
    pub(crate) fn render_turn_rail(
        &self,
        source: RailSource<'_>,
        window: &Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if !cx.global::<Settings>().turn_ticks {
            self.rail.motion.take();
            return None;
        }
        let RailSource {
            tree,
            entries,
            older,
            view,
            go,
            leave,
        } = source;
        let turns = self.rail.known.turns(tree, &self.timeline, entries);
        if turns.all.len() < LEAST_TURNS {
            return None;
        }
        let focused = self.rail.focus.is_focused(window);
        let said_of = {
            let mut motion = self.rail.motion.borrow_mut();
            if focused {
                let current = motion.current.min(turns.all.len() - 1);
                let known = |id: &SharedString| turns.index_of(id).is_some();
                if !motion.chosen.as_ref().is_some_and(known) {
                    motion.chosen = Some(turns.all[current].id.clone());
                }
            } else if motion.chosen.take().is_some() {
                motion.until = Some(cx.background_executor().now() + LINGER);
            }
            let pointed = motion.hovered.as_ref().or(motion.chosen.as_ref());
            pointed.and_then(|id| turns.index_of(id))
        };
        if let Some(turn) = said_of {
            self.say(&turns, turn, entries);
        }
        let at = self.rail.motion.borrow().at(&turns);
        let value = self.speak(&turns, at, entries);
        let rail = Rail {
            motion: Rc::clone(&self.rail.motion),
            jump: Rc::clone(&self.rail.jump),
            focus: self.rail.focus.clone(),
            turns,
            cut: tree.is_none() && older,
            scroll: self.scroll.clone(),
            items: Rc::clone(&self.items),
            view,
            go,
            leave,
        };
        let painted = rail.clone();
        let stop = rail.tab_stop(at, value, window, cx);
        let paint = canvas(
            move |_, window, cx| rail.prepaint(window, cx),
            move |_, drawn, window, cx| painted.paint(drawn, window, cx),
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .child(stop)
                // After the Tab stop, so it hears a press first.
                .child(paint.absolute().inset_0())
                .into_any_element(),
        )
    }

    /// Notes what the card says of turn `turn`: what it asked and, if it is
    /// loaded, answered.
    fn say(&self, turns: &Turns, turn: usize, entries: &[Entry]) {
        let id = &turns.all[turn].id;
        let answer = turns.all[turn].loaded.and_then(|loaded| {
            let turn = self.timeline.turn_of(loaded.row)?;
            self.timeline.turn_rows(turn).rev().find_map(|row| {
                let Row::Message(entry) = self.timeline.rows()[row] else {
                    return None;
                };
                match &entries[entry] {
                    Entry::Agent(message) => Some(start_of(message.text())),
                    _ => None,
                }
            })
        });
        let answered = answer.map_or(0, str::len);
        let mut motion = self.rail.motion.borrow_mut();
        let known = |said: &Said| said.id == *id && said.answered == answered;
        if motion.said.as_ref().is_some_and(known) {
            return;
        }
        let reply = answer.and_then(|answer| {
            plain::lead(answer, plain::Lead::Paragraph)
                .or_else(|| plain::lead(answer, plain::Lead::Words))
        });
        motion.said = Some(Said {
            id: id.clone(),
            answered,
            prompt: asked(turns, turn, entries),
            reply,
        });
    }

    /// Where a screen reader is on the rail: "Turn 26 of 60: …".
    fn speak(&self, turns: &Turns, turn: usize, entries: &[Entry]) -> SharedString {
        let id = &turns.all[turn].id;
        let mut motion = self.rail.motion.borrow_mut();
        let spoken = motion.spoken.as_ref().filter(|(of, _)| of == id);
        let prompt = match spoken {
            Some((_, prompt)) => prompt.clone(),
            None => asked(turns, turn, entries),
        };
        motion.spoken = Some((id.clone(), prompt.clone()));
        format!("Turn {} of {}: {prompt}", turn + 1, turns.all.len()).into()
    }
}

/// As much of `text` as says how it starts: the card shows a few lines, and a
/// long reply that streams in is not read again for each piece.
fn start_of(text: &str) -> &str {
    &text[..text.floor_char_boundary(READ)]
}

/// The start of what turn `turn` asked, or what came with it.
fn asked(turns: &Turns, turn: usize, entries: &[Entry]) -> SharedString {
    let turn = &turns.all[turn];
    let loaded = turn.loaded.and_then(|loaded| match &entries[loaded.entry] {
        Entry::User(message) => first_words(message.words())
            .or_else(|| words::attached(message.attachments()).map(SharedString::from)),
        _ => None,
    });
    loaded
        .or_else(|| first_words(&turn.listed))
        .unwrap_or_else(|| "Attachment".into())
}

/// The first words of a prompt, or of its code if it is nothing else.
fn first_words(text: &str) -> Option<SharedString> {
    let text = start_of(text);
    plain::lead(text, plain::Lead::Words).or_else(|| {
        let line = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with("```"))?;
        Some(line.to_owned().into())
    })
}

impl Rail {
    /// Its Tab stop, which a screen reader hears as a slider. It takes no
    /// press: with a mouse the rail is [`Self::paint`]'s.
    fn tab_stop(
        &self,
        at: usize,
        value: SharedString,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let rem = window.rem_size();
        let full = self.motion.borrow().room.is_some_and(|room| room.full);
        let focused = self.focus.is_focused(window);
        let count = self.turns.all.len();
        let wide = if full {
            GUTTER
        } else {
            Rems(TICKS.left.0 * 2. + TICKS.peak.0)
        };
        let on_key = {
            let rail = self.clone();
            move |key: &RailKey, window: &mut Window, cx: &mut App| rail.key(*key, window, cx)
        };
        let does = |key: RailKey| {
            let rail = self.clone();
            move |_: Option<&gpui_kit::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                rail.focus.focus(window, cx);
                rail.key(key, window, cx);
            }
        };
        div()
            .id("turn-rail")
            .test_support()
            .key_context(CONTEXT)
            .track_focus(&self.focus.clone().tab_stop(true))
            .role(Role::Slider)
            .aria_label("Turns")
            .aria_orientation(Orientation::Vertical)
            .aria_numeric_value(number(at + 1))
            .aria_min_numeric_value(1.)
            .aria_max_numeric_value(number(count))
            .aria_numeric_value_step(1.)
            .aria_value(value)
            .on_a11y_action(AccessibleAction::Increment, does(RailKey::Down))
            .on_a11y_action(AccessibleAction::Decrement, does(RailKey::Up))
            .on_a11y_action(AccessibleAction::Click, does(RailKey::Go))
            .on_action(on_key)
            // With no width it leaves a press to the transcript.
            .when(full || focused, |stop| stop.w(wide))
            .h(rem * SPACING.0 * index(count))
            .max_h(relative(TALLEST))
            .rounded(cx.theme().radius)
            .when(focused && window.last_input_was_keyboard(), |stop| {
                stop.focus_ring_style(window, cx)
            })
    }

    fn key(&self, key: RailKey, window: &mut Window, cx: &mut App) {
        let last = self.turns.all.len() - 1;
        let at = self.motion.borrow().at(&self.turns);
        let to = match key {
            RailKey::Up => at.saturating_sub(1),
            RailKey::Down => (at + 1).min(last),
            RailKey::First => 0,
            RailKey::Last => last,
            RailKey::Go => return (self.go)(self.turns.all[at].id.clone(), window, cx),
            RailKey::Leave => return (self.leave)(window, cx),
        };
        self.motion.borrow_mut().chosen = Some(self.turns.all[to].id.clone());
        cx.notify(self.view);
    }

    /// Whether the rail shows this frame: while the transcript scrolls by
    /// anything but its own following of the newest reply, for [`LINGER`]
    /// after, and while something of the rail is in use.
    fn shows(&self, now: Instant, cx: &App) -> bool {
        let mut motion = self.motion.borrow_mut();
        let tops: BTreeMap<_, _> = {
            let top = self.scroll.view().top();
            let drawn = self.scroll.drawn();
            drawn.iter().map(|(&i, at)| (i, at.top() - top)).collect()
        };
        let scrolled = !self.scroll.follows(cx) && scrolled(&motion.tops, &tops);
        motion.tops = tops;
        let goes = matches!(
            self.jump.borrow().as_ref().map(|jump| jump.stage),
            Some(Stage::Sought(_) | Stage::Finding | Stage::Landing(_) | Stage::Landed(None))
        );
        if scrolled || goes {
            motion.until = Some(now + LINGER);
        }
        let until = motion.until.filter(|&until| until > now);
        if until.is_some() && motion.wake.is_none() {
            motion.wake = Some(self.wake(cx));
        }
        until.is_some() || motion.hovered.is_some() || motion.chosen.is_some()
    }

    /// Draws the view again once the rail is to go.
    fn wake(&self, cx: &App) -> Task<()> {
        let (state, view): (Weak<_>, _) = (Rc::downgrade(&self.motion), self.view);
        cx.spawn(async move |cx| loop {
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
        })
    }

    /// Whether the pane, `width` wide, has room for the whole rail. As a
    /// panel slides it changes once: to ticks before the content comes under
    /// it, and to the whole rail only once the slide is over.
    fn has_room(&self, width: Pixels, now: Instant, window: &Window) -> bool {
        let gutter = (width - CONTENT_WIDTH.to_pixels(window.rem_size())) / 2.;
        let fits = gutter >= GUTTER.to_pixels(window.rem_size());
        let room = &mut self.motion.borrow_mut().room;
        let since = match *room {
            Some(was) if was.width == width => was.since,
            _ => now,
        };
        let full = match *room {
            Some(was) if fits && !was.full && now.duration_since(since) < SETTLED => {
                window.request_animation_frame();
                false
            }
            _ => fits,
        };
        *room = Some(Room { width, since, full });
        full
    }

    fn prepaint(&self, window: &mut Window, cx: &mut App) -> Drawn {
        let pane = self.scroll.view();
        let now = cx.background_executor().now();
        let full = self.has_room(pane.size.width, now, window);
        // Ticks would lie on the color of a marked message.
        let in_the_way = !full && (self.jump.borrow().as_ref()).is_some_and(Jump::marks_message);
        let visible = self.shows(now, cx)
            && !in_the_way
            && (window_fit::Room::of(window) == window_fit::Room::Sides
                || self.focus.is_focused(window));
        let rem = window.rem_size();
        let count = self.turns.all.len();
        let shape = if full { FULL } else { TICKS };

        let fade = if visible {
            cx.theme().motion_tokens().duration_fast
        } else {
            FADE_OUT
        };
        let target = if visible { 1. } else { 0. };
        let shown: f32 = transition("turn-rail-shown", target, Transition::new(fade), window, cx);
        // What appears is where it belongs already.
        let travel = std::mem::replace(&mut self.motion.borrow_mut().drawn, shown > 0.);

        let base = self.turns.base;
        let settle = HOVER_SPRING.with_travel(travel);
        let first = spring("turn-rail-first", base, settle, window, cx);
        let newest = base + index(count - 1);
        let last = spring("turn-rail-last", newest, settle, window, cx);
        let tallest = pane.size.height * TALLEST;
        let spacing = SPACING.to_pixels(rem).min(tallest / (last - first).max(1.));
        let places = Places {
            middle: pane.center().y.round(),
            at_middle: f32::midpoint(first, last),
            spacing,
            first,
            last,
        };

        let mut drawn = Drawn::default();
        if full {
            let half = SPACING.to_pixels(rem);
            let (top, bottom) = (places.y(first) - half, places.y(last) + half);
            let strip = Bounds::new(
                point(pane.left(), top),
                size(GUTTER.to_pixels(rem), bottom - top),
            );
            // The wheel, a selection's drag and the other buttons are the
            // transcript's under it.
            let hitbox = window.insert_hitbox(strip, HitboxBehavior::Normal);
            drawn.strip = Some((hitbox, places));
            if !window.last_input_was_touch() {
                let keeps = div().size_full().keep_text_selection("turn-rail-keeps");
                let mut keeps = keeps.into_any_element();
                keeps.layout_as_root(strip.size.into(), window, cx);
                keeps.prepaint_at(strip.origin, window, cx);
                drawn.keeps = Some(keeps);
            }
        }

        let read = self.current(rem);
        self.motion.borrow_mut().current = nearest(read, count - 1);
        if shown <= 0. {
            return drawn;
        }
        let hill = HILL_SPRING.with_travel(travel);
        let read = spring("turn-rail-read", base + read, hill, window, cx);

        let (points, said) = {
            let motion = self.motion.borrow();
            let said = motion.said.as_ref();
            (
                motion.hovered.is_some() || motion.chosen.is_some(),
                said.and_then(|said| self.turns.index_of(&said.id)),
            )
        };
        let target = if points && said.is_some() { 1. } else { 0. };
        let policy = Transition::new(cx.theme().motion_tokens().duration_fast);
        let pointed: f32 = transition("turn-rail-pointed", target, policy, window, cx);
        // From nothing, the hill rises where the pointer is.
        let follow = HOVER_SPRING.with_travel(pointed > 0.);
        let under = base + index(said.unwrap_or_default());
        let under = spring("turn-rail-under", under, follow, window, cx);

        let hills = Hills {
            shown,
            read,
            under,
            pointed,
            sought: self.sought(now, window, cx),
        };
        drawn.notches = self.notches(places, &hills, (pane.left(), shape), window, cx);
        if pointed > 0. {
            drawn.card = self.card((places.y(under), pointed), (pane, shape), window, cx);
        }
        drawn
    }

    /// The turn being read, and how far on to the next: the one a jump went
    /// to, or by what is on screen.
    fn current(&self, rem: Pixels) -> f32 {
        let went = self.jump.borrow().as_ref().and_then(|jump| {
            let goes = matches!(jump.stage, Stage::Sought(_));
            (!goes).then(|| self.turns.index_of(jump.turn()?)).flatten()
        });
        if let Some(turn) = went {
            return index(turn);
        }
        let items = self.items.borrow();
        let prompts: Vec<(usize, usize)> = self
            .turns
            .all
            .iter()
            .enumerate()
            .filter_map(|(ix, turn)| {
                let row = turn.loaded?.row;
                Some((ix, items.of(row..row + 1).start))
            })
            .collect();
        let screen = Screen {
            drawn: &self.scroll.drawn(),
            view: self.scroll.view(),
            first: (items.lead() == 0).then_some(0),
            last: items.len().saturating_sub(1),
            rem,
        };
        reading(&prompts, &screen).unwrap_or(index(self.turns.all.len() - 1))
    }

    /// The place of the turn sought, and how bright its notch is, which
    /// changes while pages come in.
    fn sought(&self, now: Instant, window: &Window, cx: &App) -> Option<(f32, f32)> {
        let jump = self.jump.borrow();
        let jump = jump.as_ref()?;
        let Stage::Sought(since) = jump.stage else {
            return None;
        };
        let place = self.turns.base + index(self.turns.index_of(jump.turn()?)?);
        if cx.reduce_motion() {
            return Some((place, 0.8));
        }
        window.request_animation_frame();
        let turns = now.duration_since(since).as_secs_f32() / PULSE.as_secs_f32();
        let wave = 0.5 + 0.5 * (turns * std::f32::consts::TAU).cos();
        Some((place, 0.4 + 0.5 * wave))
    }

    fn notches(
        &self,
        places: Places,
        hills: &Hills,
        (edge, shape): (Pixels, Shape),
        window: &Window,
        cx: &App,
    ) -> Vec<PaintQuad> {
        let rem = window.rem_size();
        let ink = cx.theme().foreground;
        let left = edge + shape.left.to_pixels(rem);
        let (rest, peak) = (shape.rest.to_pixels(rem), shape.peak.to_pixels(rem));
        let shown = hills.shown;
        // As the rail comes and goes, its notches grow out of the edge.
        let grown = 0.5 + 0.5 * shown;
        let notch = |y: Pixels, height: f32, alpha: f32| {
            let long = (rest + (peak - rest) * height) * grown;
            stroke(left, y, long, 2. + height, ink.opacity(alpha * shown))
        };
        // How many turns share a notch, at places that don't depend on how
        // many turns there are, so notches stay put as turns join.
        let together = (CLOSEST / f32::from(places.spacing)).ceil().max(1.);
        let apart = places.spacing * together;
        let mut notches = Vec::new();
        let mut group = (places.first / together).floor();
        while group * together <= places.last {
            let from = (group * together).max(places.first);
            let to = (group * together + together - 1.).min(places.last);
            group += 1.;
            if to < from {
                continue;
            }
            let y = places.y(f32::midpoint(from, to));
            let height = |top: f32| hill((places.y(top) - y) / apart);
            let current = height(hills.read);
            let hover = height(hills.under) * hills.pointed;
            let mut high = current.max(hover);
            let mut alpha = (0.24 + 0.71 * current).max(0.24 + 0.4 * hover);
            if let Some((_, bright)) = hills.sought.filter(|(at, _)| (from..=to).contains(at)) {
                high = 1.;
                alpha = bright;
            }
            notches.push(notch(y, high, alpha));
        }
        if self.cut {
            for (n, alpha) in [(1., 0.16), (2., 0.1), (3., 0.05)] {
                notches.push(notch(places.y(places.first) - apart * n, 0., alpha));
            }
        }
        notches
    }

    /// The card beside the notch at `y`, `shown` so far, inside `pane`.
    fn card(
        &self,
        (y, shown): (Pixels, f32),
        (pane, shape): (Bounds<Pixels>, Shape),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let rem = window.rem_size();
        let margin = CARD_MARGIN.to_pixels(rem);
        let left = pane.left() + (shape.left + shape.peak).to_pixels(rem) + margin / 2.;
        let width = CARD.to_pixels(rem).min(pane.right() - margin - left);
        let mut card = {
            let motion = self.motion.borrow();
            let said = motion.said.as_ref()?;
            div()
                .w(width)
                .popover_style(cx)
                .px_3()
                .py_2()
                .text_sm()
                .opacity(shown)
                .child(
                    div()
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(said.prompt.clone()),
                )
                .children(said.reply.clone().map(|reply| {
                    div()
                        .mt_1()
                        .line_clamp(3)
                        .text_ellipsis()
                        .text_color(cx.theme().muted_foreground)
                        .child(reply)
                }))
                .into_any_element()
        };
        let room = size(AvailableSpace::MinContent, AvailableSpace::MinContent);
        let height = card.layout_as_root(room, window, cx).height;
        let top = (y - height / 2.)
            .min(pane.bottom() - margin - height)
            .max(pane.top() + margin);
        card.prepaint_at(point(left, top.round()), window, cx);
        Some(card)
    }

    fn paint(&self, drawn: Drawn, window: &mut Window, cx: &mut App) {
        for notch in drawn.notches {
            window.paint_quad(notch);
        }
        for mut element in drawn.card.into_iter().chain(drawn.keeps) {
            element.paint(window, cx);
        }
        let Some((hitbox, places)) = drawn.strip else {
            self.motion.borrow_mut().hovered = None;
            return;
        };
        window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
        let turn_at = {
            let turns = Rc::clone(&self.turns);
            move |y: Pixels| {
                let turn = nearest(places.place(y) - turns.base, turns.all.len() - 1);
                turns.all[turn].id.clone()
            }
        };
        window.on_mouse_event({
            let (hitbox, turn_at) = (hitbox.clone(), turn_at.clone());
            let (motion, view) = (Rc::clone(&self.motion), self.view);
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                // A selection dragged over it from the transcript goes on,
                // and a finger scrolls.
                let on = hitbox.is_hovered(window)
                    && event.pressed_button.is_none()
                    && !window.last_input_was_touch();
                let hovered = on.then(|| turn_at(event.position.y));
                let mut motion = motion.borrow_mut();
                if motion.hovered != hovered {
                    if hovered.is_none() {
                        motion.until = Some(cx.background_executor().now() + LINGER);
                    }
                    motion.hovered = hovered;
                    cx.notify(view);
                }
            }
        });
        // The pointer can leave the window with no last move.
        let (motion, view) = (Rc::clone(&self.motion), self.view);
        window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
            let mut motion = motion.borrow_mut();
            if phase == DispatchPhase::Bubble && motion.hovered.take().is_some() {
                motion.until = Some(cx.background_executor().now() + LINGER);
                cx.notify(view);
            }
        });
        let go = Rc::clone(&self.go);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            let on = phase == DispatchPhase::Bubble && hitbox.is_hovered(window);
            if !on || event.button != MouseButton::Left {
                return;
            }
            // The Tab stop under it doesn't take the keyboard.
            window.prevent_default();
            if !window.last_input_was_touch() {
                cx.stop_propagation();
                go(turn_at(event.position.y), window, cx);
            }
        });
    }
}

/// Whether the transcript scrolled from `was` to `is`, the items on screen in
/// two frames: they all moved. A page of older history or a text that fills
/// in leaves some of them where they were.
fn scrolled(was: &BTreeMap<usize, Pixels>, is: &BTreeMap<usize, Pixels>) -> bool {
    let mut both = is
        .iter()
        .filter_map(|(item, top)| Some((*top - *was.get(item)?).abs()));
    !was.is_empty() && !is.is_empty() && both.all(|moved| moved > Pixels::ZERO)
}

/// How far something moves at most that counts as still.
fn still(window: &Window) -> Pixels {
    window.rem_size() / 16.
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

/// `turn` as a place on the rail. A session has far fewer turns than this
/// tells apart.
fn index(turn: usize) -> f32 {
    f32::from(u16::try_from(turn).unwrap_or(u16::MAX))
}

fn number(turn: usize) -> f64 {
    f64::from(index(turn))
}

/// The turn, of those up to `last`, whose place `place` is nearest to.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a place on the rail, not below zero"
)]
fn nearest(place: f32, last: usize) -> usize {
    (place.round().max(0.) as usize).min(last)
}
