//! How a turn at work looks: a mark and a word, in one of two places. At the
//! end of the turn they are the live line, over the composer; scrolled up from
//! there, the round button that jumps to the latest message grows into a pill
//! that says so.
//!
//! [`Live`] draws both over the session's view, in one beside it
//! (`session_view/live.rs`). GPUI draws all of a view anew when something in
//! it changes, so within it each second, and each turn of the mark, would
//! draw the transcript.

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::motion::{transition, Transition};
use gpui_kit::base::{StyledExt as _, TestSupportExt as _};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, font, percentage, point, rems, size, svg, Animation, AnimationExt as _,
    AnyElement, App, AppContext as _, AvailableSpace, Bounds, ClickEvent, ContentMask, Context,
    ElementId, Entity, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Rems, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task, TextRun,
    Transformation, WeakEntity, Window,
};
use rho_ui_core::{
    presentation, BotFace, Delay, Entry, Lead, RetryReason, Step, ToolKind, ToolStatus, TurnInstant,
};
use web_time::Instant;

use crate::bot_face::{self, Picture};
use crate::design::{self, space, tabular, Touch as _};
use crate::session_view::{By, Needs, SessionView};
use crate::transcript::{Foot, Way};
use crate::window_fit::Room;

const RING: &str = "rho/live-ring.svg";

pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    (path == RING).then_some(include_bytes!("../../../assets/live-ring.svg"))
}

/// The line, in the room the transcript has for it at its end ([`Foot`]).
const LINE: Rems = Rems(1.25);
/// From the transcript's last row to the line.
const ABOVE_LINE: Rems = Rems(0.25);
/// The mark's column: a step's icon column, so its word stands under theirs.
const MARK: Rems = Rems(1.25);
/// How long a word stays at least: quick steps would flicker.
const DWELL: Duration = Duration::from_millis(700);
/// How long nothing else goes on before the line says "Thinking" again: a
/// call ends a moment before the next starts.
const LULL: Duration = Duration::from_millis(500);

/// What the running turn does, as its entries say. The daemon doesn't
/// say when the model is asked or a reply is whole, so a turn that waits for
/// the model after a call reads "Thinking", and after a reply still
/// "Writing".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    Thinking,
    Writing,
    /// So many calls run, all of one kind if it is named.
    Calls {
        lead: Option<Lead>,
        count: usize,
    },
}

impl Doing {
    /// What a turn of `entries` does.
    pub(crate) fn of(entries: &[Entry]) -> Self {
        let mut leads = entries
            .iter()
            .rev()
            .filter_map(Entry::as_step)
            .filter_map(|step| match step {
                Step::Tool(tool) => Some(tool),
                Step::Thought(_) => None,
            })
            .filter(|tool| matches!(tool.status(), ToolStatus::Pending | ToolStatus::Running))
            .map(Lead::of);
        if let Some(first) = leads.next() {
            let (count, same) = leads.fold((1, true), |(count, same), lead| {
                (count + 1, same && lead == first)
            });
            return Self::Calls {
                lead: same.then_some(first),
                count,
            };
        }
        match entries.last() {
            Some(Entry::Agent(message)) if !message.text().trim().is_empty() => Self::Writing,
            _ => Self::Thinking,
        }
    }

    fn text(self) -> SharedString {
        let (lead, count) = match self {
            Self::Thinking => return "Thinking".into(),
            Self::Writing => return "Writing".into(),
            Self::Calls { lead, count } => (lead, count),
        };
        let Some(lead) = lead else {
            return format!("Running {count} tools").into();
        };
        let (one, verb, many) = match lead {
            Lead::Tool(ToolKind::Edit) => return "Editing files".into(),
            Lead::Tool(ToolKind::Search) => return "Searching code".into(),
            Lead::Tool(ToolKind::Think) => return "Thinking".into(),
            Lead::Tool(ToolKind::Read) => ("Reading a file", "Reading", "files"),
            Lead::Tool(ToolKind::Execute) => ("Running a command", "Running", "commands"),
            Lead::Tool(ToolKind::Fetch) => ("Fetching a page", "Fetching", "pages"),
            // rho names the session of a call only once it finished.
            Lead::Tool(ToolKind::Other) | Lead::Sessions => ("Using a tool", "Using", "tools"),
        };
        match count {
            1 => one.into(),
            _ => format!("{verb} {count} {many}").into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BotActivity {
    pub(crate) face: BotFace,
    pub(crate) typing: bool,
}

/// What the live line says of a running turn. One whose question stands over
/// the composer has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Now {
    Bot(BotActivity),
    Working(Doing),
    /// Something holds the turn up.
    Held(Delay),
    /// It waits for an answer someone gives elsewhere.
    Asking,
}

/// What [`Live`] draws, as the session's view says.
pub(crate) struct State {
    pub(crate) now: Option<Now>,
    pub(crate) since: Option<TurnInstant>,
    /// The turn ended well as the person read above its end.
    pub(crate) ended_above: bool,
    pub(crate) scrolled_up: bool,
    pub(crate) foot: Foot,
}

/// What the pill says, in the sidebar's words. Never a time: it would tick
/// over what is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Says {
    Working,
    Done,
}

impl Says {
    fn word(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::Done => "Done",
        }
    }
}

/// The word the live line shows.
struct Word {
    doing: Doing,
    since: Instant,
    /// What the turn does now, if not that, and since when.
    next: Option<(Doing, Instant)>,
}

/// The live line and the pill, over the transcript.
pub(crate) struct Live {
    mascot: Option<Mascot>,
    view: WeakEntity<SessionView>,
    word: Option<Word>,
    /// Whether the line was on screen as last drawn: the pill then would say
    /// it twice.
    in_sight: Rc<Cell<bool>>,
    /// What the pill last said, which it says as it shrinks.
    said: Option<Says>,
    /// What waited for the user when that was last said, which stays as the
    /// button goes.
    needed: Option<Needs>,
    /// Draws it again once the line says something else by itself.
    wake: Option<Task<()>>,
}

impl Live {
    /// The live line and the pill of the session view being made in `cx`.
    pub(crate) fn of(cx: &mut Context<'_, SessionView>) -> Entity<Self> {
        let view = cx.weak_entity();
        cx.new(|cx| {
            cx.on_release(|this: &mut Self, cx| this.clear_mascot(cx))
                .detach();
            Self::new(view)
        })
    }

    fn new(view: WeakEntity<SessionView>) -> Self {
        Self {
            view,
            mascot: None,
            word: None,
            in_sight: Rc::default(),
            said: None,
            needed: None,
            wake: None,
        }
    }

    /// Whether the line was on screen as last drawn.
    pub(crate) fn is_in_sight(&self) -> bool {
        self.in_sight.get()
    }

    /// What to say of `doing`, and how long until it may say something else:
    /// a word stays for [`DWELL`], and "Thinking" follows another only after
    /// [`LULL`].
    fn steadied(&mut self, doing: Doing, now: Instant) -> (Doing, Option<Duration>) {
        let word = self.word.get_or_insert(Word {
            doing,
            since: now,
            next: None,
        });
        if word.doing == doing {
            word.next = None;
            return (doing, None);
        }
        let came = match word.next {
            Some((next, came)) if next == doing => came,
            _ => now,
        };
        let lull = if doing == Doing::Thinking {
            LULL
        } else {
            Duration::ZERO
        };
        let at = (word.since + DWELL).max(came + lull);
        if now < at {
            word.next = Some((doing, came));
            return (word.doing, Some(at - now));
        }
        *word = Word {
            doing,
            since: now,
            next: None,
        };
        (doing, None)
    }

    /// The line, where the transcript's last row left it room.
    fn line(
        &self,
        element: AnyElement,
        needs: Option<Needs>,
        state: &State,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let foot = state.foot.clone();
        let pinned = self.mascot.is_some();
        let in_sight = Rc::clone(&self.in_sight);
        let this = cx.weak_entity();
        let place = move |window: &Window, cx: &mut App| {
            let rem = window.rem_size();
            let button = needs.map_or(Pixels::ZERO, |needs| {
                let shape = NeedsShape::of(needs, &foot, window, cx);
                shape.width(needs, window, cx) + APART.to_pixels(rem)
            });
            let at = foot.at(window).map(|at| Bounds {
                origin: at.origin + point(Pixels::ZERO, ABOVE_LINE.to_pixels(rem)),
                size: size(
                    at.size.width - button,
                    if pinned { bot_face::BESIDE } else { LINE }.to_pixels(rem),
                ),
            });
            let sees = at.is_some_and(|at| at.bottom() <= foot.mask(window).bottom());
            if in_sight.replace(sees) != sees {
                // A notify while the window is drawn schedules no frame.
                cx.defer(move |cx| {
                    let _ = this.update(cx, |_, cx| cx.notify());
                });
            }
            at
        };
        over(element, state.foot.clone(), place)
    }

    /// The button that jumps to the latest message, as wide as what it says.
    /// Kit's own ([`gpui_kit::component::message_scroller::MessageScroller`])
    /// can take a word, but not grow to it, nor have its arrow after it.
    fn button(
        &mut self,
        says: Option<Says>,
        state: &State,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let motion = cx.theme().motion_tokens().clone();
        let shows = transition(
            "jump-shows",
            if state.scrolled_up { 1. } else { 0. },
            Transition::new(motion.duration_normal),
            window,
            cx,
        );
        let round = HEIGHT.to_pixels(window.rem_size());
        let wide = transition(
            "jump-width",
            says.map_or(round, |says| width(says, window, cx)),
            Transition::new(motion.duration_slow).easing(motion.easing_move),
            window,
            cx,
        );
        if says.is_some() {
            self.said = says;
        } else if wide <= round {
            self.said = None;
        }
        if shows <= 0. {
            return None;
        }
        let theme = cx.theme();
        let foreground = theme.foreground;
        let word = self.said.map(|said| {
            let grown = (wide - round) / (width(said, window, cx) - round);
            h_flex()
                .absolute()
                .left(PAD)
                .h_full()
                .gap(GAP)
                .text_size(TEXT)
                .opacity(grown.clamp(0., 1.).powi(2))
                .child(match said {
                    Says::Working => ring(foreground),
                    Says::Done => still(Lucide::CircleCheck, theme.success),
                })
                .child(said.word())
        });
        let arrow =
            at_end(Icon::new(IconName::ArrowDown).with_size(ICON.to_pixels(window.rem_size())));
        let view = self.view.clone();
        let button = Button::new("jump-to-latest")
            .secondary()
            .rounded(theme.radius_full())
            .border_1()
            .border_color(theme.border)
            .text_color(foreground)
            .refine_style(&design::floating_button(cx))
            .p_0()
            .h(HEIGHT)
            .w(wide)
            .overflow_hidden()
            .accessibility_label(match says {
                Some(says) => format!("Jump to latest, {}", says.word()),
                None => "Jump to latest".to_owned(),
            })
            .when(says.is_none(), |button| button.tooltip("Jump to latest"))
            .on_click(move |_, _, cx| {
                let _ = view.update(cx, SessionView::jump_to_latest);
            })
            .child(div().relative().size_full().children(word).child(arrow));
        let place = h_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom(rems(0.5 + shows * 0.5))
            .justify_center()
            .opacity(shows)
            .child(button);
        let foot = state.foot.clone();
        let view = move |_: &Window, _: &mut App| Some(foot.view());
        Some(over(place.into_any_element(), state.foot.clone(), view))
    }
}

/// How the button to what needs the user looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NeedsShape {
    /// "3 need you".
    Words,
    /// The number alone, or for one nothing, beside the icon.
    Small,
}

impl NeedsShape {
    /// Words, where they leave the pill in the middle its room at its widest,
    /// whatever it says now: neither moves as the other changes.
    fn of(needs: Needs, foot: &Foot, window: &Window, cx: &App) -> Self {
        if Room::of(window) == Room::Page {
            return Self::Small;
        }
        let column = foot.column(window);
        let pill = width(Says::Working, window, cx) / 2. + APART.to_pixels(window.rem_size());
        if column.size.width / 2. - pill >= Self::Words.width(needs, window, cx) {
            Self::Words
        } else {
            Self::Small
        }
    }

    fn text(self, needs: Needs) -> Option<SharedString> {
        match (self, needs.count()) {
            (Self::Words, 1) => Some("Needs you".into()),
            (Self::Words, count) => Some(format!("{count} need you").into()),
            (Self::Small, 1) => None,
            (Self::Small, count) => Some(count.to_string().into()),
        }
    }

    fn width(self, needs: Needs, window: &Window, cx: &App) -> Pixels {
        let text = self.text(needs);
        let gap = if text.is_some() {
            Pixels::ZERO
        } else {
            GAP.to_pixels(window.rem_size())
        };
        words_width(text.unwrap_or_default(), window, cx) - gap
    }
}

impl Needs {
    fn count(self) -> usize {
        self.above + self.below
    }

    /// "Jump to what needs you, 3 above".
    fn label(self) -> String {
        let sides = [(self.above, "above"), (self.below, "below")];
        let sides: Vec<_> = (sides.iter())
            .filter(|(count, _)| *count > 0)
            .map(|(count, side)| format!("{count} {side}"))
            .collect();
        format!("Jump to what needs you, {}", sides.join(", "))
    }
}

impl Live {
    /// A dialog owns the page until it closes. In particular, the section
    /// it reveals is outside the transcript's coordinate system.
    fn needs(view: &Entity<SessionView>, window: &mut Window, cx: &mut App) -> Option<Needs> {
        if window.has_active_dialog(cx) {
            return None;
        }
        view.read(cx).needs_you(window, cx)
    }

    /// Draws this again if what waits out of view isn't `drawn` once the
    /// transcript is drawn.
    fn watch_needs(&self, drawn: Option<Needs>, cx: &Context<'_, Self>) -> impl IntoElement {
        let (this, view) = (cx.weak_entity(), self.view.clone());
        canvas(
            move |_, window, cx| {
                let needs = (view.upgrade()).and_then(|view| Self::needs(&view, window, cx));
                if needs != drawn {
                    // A notify while the window is drawn schedules no frame.
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_0()
    }

    /// The button that goes to what waits for the user, while none of that is
    /// on screen: at the end of the content's column, beside the pill, each in
    /// a place of its own.
    fn needs_button(
        &mut self,
        needs: Option<Needs>,
        foot: &Foot,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let motion = cx.theme().motion_tokens().clone();
        let shows = transition(
            "needs-shows",
            if needs.is_some() { 1. } else { 0. },
            Transition::new(motion.duration_normal),
            window,
            cx,
        );
        if needs.is_some() {
            self.needed = needs;
        }
        let needs = self.needed.filter(|_| shows > 0.)?;
        let shape = NeedsShape::of(needs, foot, window, cx);
        let theme = cx.theme();
        let arrow = match needs.next {
            Way::Up => IconName::ArrowUp,
            Way::Down => IconName::ArrowDown,
        };
        let label = needs.label();
        let view = self.view.clone();
        let button = Button::new("jump-to-needs-you")
            .secondary()
            .rounded(theme.radius_full())
            .border_1()
            .border_color(theme.border)
            .text_color(theme.foreground)
            .refine_style(&design::floating_button(cx))
            .p_0()
            .h(HEIGHT)
            .w(shape.width(needs, window, cx))
            .touch_area(window)
            .overflow_hidden()
            .when(shape == NeedsShape::Small, |button| {
                button.tooltip(label.clone())
            })
            .accessibility_label(label)
            .on_click(move |event, window, cx| {
                let by = if matches!(event, ClickEvent::Keyboard(_)) {
                    By::Button
                } else {
                    By::Pointer
                };
                let _ = view.update(cx, |view, cx| view.go_to_waiting(by, window, cx));
            })
            .child(
                h_flex()
                    .relative()
                    .size_full()
                    // Without the border, which the width counts in.
                    .pl(rems(PAD.0 - 1. / 16.))
                    .gap(GAP)
                    .text_size(TEXT)
                    .child(still(Lucide::CircleAlert, theme.warning))
                    .children(shape.text(needs))
                    .child(at_end(div().id("needs-arrow").test_support().child(
                        Icon::new(arrow).with_size(ICON.to_pixels(window.rem_size())),
                    ))),
            );
        // Grow into the gap below the button, not over the last line.
        let extra = design::touch_size(HEIGHT, window) - HEIGHT.to_pixels(window.rem_size());
        let place = h_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom(
                (rems(0.5 + shows * 0.5).to_pixels(window.rem_size()) - extra).max(Pixels::ZERO),
            )
            .justify_end()
            .opacity(shows)
            .child(button);
        let at = foot.clone();
        let column = move |window: &Window, _: &mut App| Some(at.column(window));
        Some(over(place.into_any_element(), foot.clone(), column))
    }
}

/// How far the pill and the button beside it stay apart, and the live line
/// from that.
const APART: Rems = Rems(0.5);

/// As tall as Kit's own button there.
const HEIGHT: Rems = Rems(2.);
const PAD: Rems = Rems(0.625);
const GAP: Rems = Rems(0.375);
const TEXT: Rems = Rems(0.8125);
const ICON: Rems = Rems(1.);

/// How wide the pill is around what it says.
fn width(says: Says, window: &Window, cx: &App) -> Pixels {
    words_width(says.word().into(), window, cx)
}

/// How wide a button there is around `word`, with an icon before it and an
/// arrow after it.
fn words_width(word: SharedString, window: &Window, cx: &App) -> Pixels {
    let rem = window.rem_size();
    let run = TextRun {
        len: word.len(),
        font: font(cx.theme().font_family.clone()),
        color: cx.theme().foreground,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = window
        .text_system()
        .shape_line(word, TEXT.to_pixels(rem), &[run], None)
        .width;
    // The arrow and what is around it take the round button's end.
    let around = Rems(PAD.0 + ICON.0 + GAP.0 * 2. + f32::midpoint(HEIGHT.0, ICON.0));
    (text + around.to_pixels(rem)).ceil()
}

/// `arrow` in the middle of the button's round end: a square as tall as the
/// button inside its border, which is all of a round button. A phone's taller
/// button keeps the end its width counts in.
fn at_end(arrow: impl IntoElement) -> impl IntoElement {
    h_flex()
        .absolute()
        .right_0()
        .h_full()
        .max_h(HEIGHT)
        .aspect_square()
        .justify_center()
        .child(arrow)
}

/// `element` where `place` says once the transcript is drawn, if anywhere,
/// cut off where the transcript's view ends.
fn over(
    element: AnyElement,
    foot: Foot,
    place: impl FnOnce(&Window, &mut App) -> Option<Bounds<Pixels>> + 'static,
) -> AnyElement {
    canvas(
        move |_, window, cx| {
            let at = place(window, cx)?;
            let mask = ContentMask {
                bounds: foot.mask(window),
            };
            let mut element = div()
                .relative()
                .size_full()
                .child(element)
                .into_any_element();
            element.layout_as_root(at.size.map(AvailableSpace::Definite), window, cx);
            window.with_content_mask(Some(mask), |window| {
                element.prepaint_at(at.origin, window, cx);
            });
            Some((element, mask))
        },
        |_, drawn, window, cx| {
            if let Some((mut element, mask)) = drawn {
                window.with_content_mask(Some(mask), |window| element.paint(window, cx));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// The mark of a turn at work, which turns; still under reduced motion.
fn ring(color: Hsla) -> AnyElement {
    // Not `Svg::with_timed_transformation`, which would draw no view: GPUI Fast
    // 0.1.24 leaves it still in a window that clips anything to round corners.
    let turn = Animation::new(Duration::from_millis(1400))
        .repeat_synced()
        // Enough for something this small.
        .with_max_fps(30.);
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(ICON)
        .child(
            svg()
                .path(RING)
                .size(rems(0.875))
                .text_color(color)
                .with_animation("ring", turn, |ring, turned| {
                    ring.with_transformation(Transformation::rotate(percentage(turned)))
                }),
        )
        .into_any_element()
}

/// An icon in the mark's place that stands still: only work moves.
fn still(icon: Lucide, color: Hsla) -> AnyElement {
    div()
        .flex()
        .flex_shrink_0()
        .justify_center()
        .w(ICON)
        .child(Icon::new(icon).small().text_color(color))
        .into_any_element()
}

/// What holds a turn up, in words: "Waiting for a slot", "Compacting the
/// context", "Rate limited, retrying in 12s", without the time
/// once the wait is over.
fn delay_text(delay: Delay) -> String {
    let (reason, until) = match delay {
        Delay::Queued => return "Waiting for a slot".to_owned(),
        Delay::Compacting => return "Compacting the context".to_owned(),
        Delay::Retrying { reason, until } => (reason, until),
    };
    let why = match reason {
        RetryReason::RateLimit => Some("Rate limited"),
        RetryReason::ProviderError => Some("Provider error"),
        RetryReason::InvalidResponse => Some("Bad response"),
        RetryReason::ContextOverflow => Some("Context full"),
        RetryReason::RequestFailed => Some("Request failed"),
        RetryReason::Other => None,
    };
    // Rounded up, so the count reaches 1s, not 0s, before the retry.
    let left = until
        .map(TurnInstant::remaining)
        .filter(|left| !left.is_zero())
        .map(|left| Duration::from_secs(left.as_secs() + u64::from(left.subsec_nanos() > 0)));
    let after = left.map_or_else(String::new, |left| {
        format!(" in {}", presentation::running(left))
    });
    match why {
        Some(why) => format!("{why}, retrying{after}"),
        None => format!("Retrying{after}"),
    }
}

struct Mascot {
    animator: bot_mascot_core::Animator,
    began: Instant,
    last: Picture,
    rise: f32,
    idle: Option<Instant>,
}

impl Mascot {
    fn face(&self) -> AnyElement {
        div()
            .relative()
            .top(rems(-0.1875 * self.rise))
            .child(self.last.element())
            .into_any_element()
    }
}

impl Live {
    fn clear_mascot(&mut self, cx: &mut App) {
        if let Some(mascot) = self.mascot.take() {
            mascot.last.release(cx);
        }
    }

    fn mascot_line(
        &mut self,
        bot: Option<BotActivity>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let now = cx.background_executor().now();
        let still = cx.reduce_motion();
        if let Some(bot) = bot {
            let (began, mut animator, previous) = self.mascot.take().map_or_else(
                || (now, bot_mascot_core::Animator::new(), None),
                |m| (m.began, m.animator, Some(m.last)),
            );
            let elapsed = now.saturating_duration_since(began);
            let last = Picture::sample(previous, &mut animator, elapsed, bot, window, cx);
            let phase = if still {
                0.
            } else {
                (elapsed.as_secs_f32() / 1.2).fract()
            };
            let pulse = |offset: f32| (1. - ((phase - offset) * std::f32::consts::TAU).cos()) / 2.;
            let mascot = self.mascot.insert(Mascot {
                animator,
                began,
                last,
                rise: pulse(0.),
                idle: None,
            });
            let face = mascot.face();
            let color = cx.theme().muted_foreground;
            return Some(
                h_flex()
                    .id("live-line")
                    .test_support()
                    .aria_label(if bot.typing { "Typing" } else { "Working" })
                    .h(bot_face::BESIDE)
                    .gap(space::SIBLING)
                    .child(face)
                    .when(bot.typing, |line| {
                        line.child(
                            h_flex()
                                .id("bot-typing")
                                .test_support()
                                .gap(space::PART)
                                .children([0., 0.15, 0.3].map(|offset| {
                                    let lit = if still {
                                        1.
                                    } else {
                                        0.35 + 0.65 * pulse(offset)
                                    };
                                    div()
                                        .size(rems(0.375))
                                        .rounded_full()
                                        .bg(color)
                                        .opacity(lit)
                                })),
                        )
                    })
                    .into_any_element(),
            );
        }
        let mascot = self.mascot.as_mut()?;
        let elapsed = now.saturating_duration_since(*mascot.idle.get_or_insert(now));
        let fade = cx.theme().motion_tokens().duration_slow;
        if still || elapsed >= fade {
            self.clear_mascot(cx);
            return None;
        }
        let opacity = 1. - elapsed.as_secs_f32() / fade.as_secs_f32();
        Some(
            div()
                .opacity(opacity)
                .child(mascot.face())
                .into_any_element(),
        )
    }
}

fn live_line(now: Now, state: &State, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let waits = || still(Lucide::Hourglass, theme.muted_foreground);
    let (icon, text) = match now {
        Now::Bot(_) => unreachable!("bot activity is drawn separately"),
        Now::Working(doing) => (ring(theme.foreground), doing.text()),
        Now::Held(delay) => (waits(), delay_text(delay).into()),
        Now::Asking => (waits(), "Waiting for an answer".into()),
    };
    // The same without a countdown, which would be read out, and fade in, as
    // it ticks.
    let name: SharedString = match now {
        Now::Held(Delay::Retrying { reason, .. }) => delay_text(Delay::Retrying {
            reason,
            until: None,
        })
        .into(),
        _ => text.clone(),
    };
    // A countdown is time enough.
    let counts = matches!(now, Now::Held(Delay::Retrying { until: Some(_), .. }));
    let time = state
        .since
        .filter(|_| !counts)
        .map(|since| presentation::running(since.elapsed()));
    h_flex()
        .id("live-line")
        .test_support()
        .aria_label(name.clone())
        .h(LINE)
        .w_full()
        .gap(space::PART)
        .text_sm()
        .text_color(theme.foreground)
        .child(
            div()
                .flex()
                .w(MARK)
                .flex_shrink_0()
                .justify_center()
                .child(icon),
        )
        // A new word fades in.
        .child(div().min_w_0().truncate().child(text).with_animation(
            ElementId::Name(name),
            Animation::new(theme.motion_tokens().duration_normal),
            |word, shown| word.opacity(0.35 + 0.65 * shown),
        ))
        .children(time.map(|time| {
            div()
                .flex_shrink_0()
                .pl(space::PART)
                .text_xs()
                .font_features(tabular())
                .text_color(theme.muted_foreground)
                .child(time)
        }))
        .into_any_element()
}

impl Render for Live {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let overlay = div().absolute().top_0().left_0().size_full();
        self.wake = None;
        let Some(view) = self.view.upgrade() else {
            return overlay;
        };
        let state = view.read(cx).live_state(cx);
        let needs = Self::needs(&view, window, cx);
        let (now, word) = match state.now {
            Some(Now::Working(doing)) => {
                let (doing, wait) = self.steadied(doing, cx.background_executor().now());
                (Some(Now::Working(doing)), wait)
            }
            now => {
                self.word = None;
                (now, None)
            }
        };
        // The next whole second of the turn, while someone sees it.
        let second = state.since.filter(|_| self.in_sight.get()).map(|since| {
            Duration::from_secs(1)
                .saturating_sub(Duration::from_nanos(since.elapsed().subsec_nanos().into()))
        });
        let element = match now {
            Some(Now::Bot(bot)) => self.mascot_line(Some(bot), window, cx),
            None => self.mascot_line(None, window, cx),
            Some(other) => {
                self.clear_mascot(cx);
                Some(live_line(other, &state, cx))
            }
        };
        if element.is_none() {
            self.in_sight.set(false);
        }
        let tick = (self.mascot.is_some() && !cx.reduce_motion()).then_some(bot_face::TICK);
        if let Some(wait) = word.into_iter().chain(second).chain(tick).min() {
            self.wake = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        }
        let line = element
            .map(|element| self.line(element, needs.filter(|_| self.mascot.is_none()), &state, cx));
        let says = match now {
            _ if !state.scrolled_up || self.in_sight.get() => None,
            Some(Now::Asking) => None,
            Some(_) => Some(Says::Working),
            None => state.ended_above.then_some(Says::Done),
        };
        let button = self.button(says, &state, window, cx);
        let button_to_needs = self.needs_button(needs, &state.foot, window, cx);
        overlay
            .children(line)
            .child(self.watch_needs(needs, cx))
            .children(button)
            .children(button_to_needs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quick steps don't flicker: a word stays a while, and "Thinking" comes
    /// only once nothing else has for a moment.
    #[test]
    fn a_word_stays_a_while() {
        const RUNS: Doing = Doing::Calls {
            lead: Some(Lead::Tool(ToolKind::Execute)),
            count: 1,
        };
        let start = Instant::now();
        let mut live = Live::new(WeakEntity::new_invalid());
        // What the turn does at each time, and what is said then.
        for (ms, does, says) in [
            (0, RUNS, RUNS),
            (100, Doing::Writing, RUNS),
            (300, RUNS, RUNS),
            (400, Doing::Writing, RUNS),
            (700, Doing::Writing, Doing::Writing),
            (2000, Doing::Thinking, Doing::Writing),
            (2300, RUNS, RUNS),
            (4000, Doing::Thinking, RUNS),
            (4499, Doing::Thinking, RUNS),
            (4500, Doing::Thinking, Doing::Thinking),
        ] {
            let (said, _) = live.steadied(does, start + Duration::from_millis(ms));
            assert_eq!(said, says, "at {ms} ms");
        }
    }
}
