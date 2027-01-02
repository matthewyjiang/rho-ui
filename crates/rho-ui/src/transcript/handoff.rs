//! The notice a context handoff leaves in the transcript: the compaction
//! divider's twin, a dashed rule naming the move, since the model after
//! it reads what came before only as a summary. Its Summary disclosure
//! quotes that summary. While the summary is written the mark spins; a
//! handoff that failed says why, in the warning color, with Retry on the
//! latest one. Each side's name follows the mark of what serves its model,
//! as on the composer's model button. A move that changed the permission
//! mode, as to a runtime that can't run the session's, says so under the
//! rule.
//!
//! A handoff to another runtime that completed is a seam instead: a band
//! between two dashed rules naming each side's runtime over its model, and
//! saying that the agent after it starts from a summary, since the session
//! goes on in another agent that sees nothing else of it.

use std::{fmt, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    separator::Separator,
    spinner::Spinner,
    text::TextViewState,
    v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Div, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    provider_mark, Compaction, Entry, Handoff, HandoffMove, HandoffSide, HandoffState, Mark,
    ModelChoice, ModelOptions, ModelRef, ProviderEntry, Runtime,
};

use super::{
    centered_line, code_actions, message_style, rule_line, small_text, Action, ActionHandler, Ix,
};
use crate::design::{space, TOOL};
use crate::previews::Previews;
use crate::work::Disclosure;
use crate::{link_menu, logos, path_links::PathLinks, usage, window_fit::Room};

/// The least of a side a narrow pane keeps: its mark (12 px), the gap
/// after it (4 px), and 20 px for the start of its name, a letter or two
/// and the ellipsis at `text_xs` in the UI tests' Ubuntu. A name shorter
/// than that, such as "o3", keeps the few pixels left over.
const LEAST_SIDE: Rems = Rems(2.25);

/// Hands the session off again, to the model a failed handoff was for:
/// the session view switches it there, as its model picker does.
pub(crate) type HandoffRetry = Rc<dyn Fn(ModelRef, &mut Window, &mut App)>;

/// The session's latest handoff, and its entry's index.
pub(crate) fn latest(entries: &[Entry]) -> Option<(usize, &Handoff)> {
    entries
        .iter()
        .enumerate()
        .rev()
        .find_map(|(ix, entry)| match entry {
            Entry::Handoff(handoff) => Some((ix, handoff)),
            _ => None,
        })
}

/// The handoff whose notice offers Retry, by its entry's index, and the
/// model Retry hands off to: the latest, once it failed, while the session
/// isn't on `to` already, as after a handoff that started it over.
pub(super) fn retry(entries: &[Entry], current: Option<&ModelRef>) -> Option<(usize, ModelRef)> {
    let (ix, handoff) = latest(entries)?;
    let to = handoff.moves.to.model.as_ref()?;
    (matches!(handoff.state, HandoffState::Failed(_)) && current != Some(to))
        .then(|| (ix, to.clone()))
}

/// A side of a handoff by its name, after the mark of what serves it:
/// `None` draws the neutral glyph ([`logos::provider_icon`]).
#[derive(Clone, Debug)]
struct Side {
    mark: Option<Mark>,
    name: String,
}

/// The mark of the side at `ix` in a [`Label`], as
/// `handoff-mark-{ix}-{name}`, "none" for the neutral glyph.
fn side_mark(ix: usize, mark: Option<Mark>) -> impl IntoElement {
    let name = mark.map_or("none", Mark::name);
    div()
        .id(SharedString::from(format!("handoff-mark-{ix}-{name}")))
        .test_support()
        .flex_shrink_0()
        .child(mark_icon(mark))
}

/// `mark`, or the neutral glyph, at the notice's text size and in its
/// color.
fn mark_icon(mark: Option<Mark>) -> Icon {
    logos::provider_icon(mark).xsmall().flex_shrink_0()
}

/// A run of a [`Label`].
#[derive(Clone, Debug)]
enum Part {
    Text(String),
    Side(Side),
}

/// What a handoff says, its sides marked where it is drawn. Its parts are
/// a space apart, and as plain text ([`fmt::Display`]) it is the words
/// alone, for an accessible label.
#[derive(Clone, Debug)]
pub(crate) struct Label(Vec<Part>);

impl Label {
    fn new(text: &str) -> Self {
        Self(Vec::new()).text(text)
    }

    /// Then `text`.
    fn text(mut self, text: impl Into<String>) -> Self {
        self.0.push(Part::Text(text.into()));
        self
    }

    /// Then `side`.
    fn side(mut self, side: Side) -> Self {
        self.0.push(Part::Side(side));
        self
    }

    /// It on one line. Where that is too long the sides' names are cut
    /// short first, never their marks, and then the rest.
    pub(crate) fn line(&self) -> AnyElement {
        // Flexbox shares out what doesn't fit by these, so the text gives
        // way only once the names are down to [`LEAST_SIDE`].
        const NAMES_FIRST: f32 = 1000.;
        let text = |text: &str| div().min_w_0().truncate().child(text.to_owned());
        h_flex()
            .min_w_0()
            .gap(space::PART)
            .children(self.0.iter().enumerate().map(|(ix, part)| {
                match part {
                    Part::Text(words) => text(words),
                    Part::Side(side) => h_flex()
                        .flex_shrink(NAMES_FIRST)
                        .min_w(LEAST_SIDE)
                        .gap(space::PART)
                        .child(side_mark(ix, side.mark))
                        .child(text(&side.name)),
                }
            }))
            .into_any_element()
    }

    /// All of it, on as many lines as it takes. GPUI's text holds no
    /// icons, so each word is an element of its own, a side's first word
    /// with its mark.
    pub(crate) fn wrapped(&self) -> AnyElement {
        let mut words: Vec<Div> = Vec::new();
        for (ix, part) in self.0.iter().enumerate() {
            let (mut mark, text) = match part {
                Part::Text(text) => (None, text),
                Part::Side(side) => (Some(side_mark(ix, side.mark)), &side.name),
            };
            words.extend(text.split_whitespace().map(|word| {
                h_flex()
                    .max_w_full()
                    .gap(space::PART)
                    .children(mark.take())
                    .child(div().min_w_0().child(word.to_owned()))
            }));
        }
        h_flex()
            .min_w_0()
            .flex_wrap()
            .gap_x(space::PART)
            .children(words)
            .into_any_element()
    }
}

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (ix, part) in self.0.iter().enumerate() {
            if ix > 0 {
                f.write_str(" ")?;
            }
            f.write_str(match part {
                Part::Text(text) => text,
                Part::Side(side) => &side.name,
            })?;
        }
        Ok(())
    }
}

/// The names and marks of a session's models, as the daemon lists each runtime's,
/// as the model picker names them, else as the session's options list
/// them (`None` until the session has options): a handoff to another
/// runtime moves between models the session's options list only on one
/// side.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ModelLabels<'a> {
    options: Option<&'a ModelOptions>,
    listed: &'a [ModelChoice],
    /// The providers the session's machine lists, which mark the models as
    /// the composer's model button does.
    providers: &'a [ProviderEntry],
    /// The runtimes it names as previews.
    previews: Previews,
}

impl<'a> ModelLabels<'a> {
    pub(crate) fn new(
        options: Option<&'a ModelOptions>,
        listed: &'a [ModelChoice],
        providers: &'a [ProviderEntry],
        previews: Previews,
    ) -> Self {
        Self {
            options,
            listed,
            providers,
            previews,
        }
    }

    /// The model the session runs on, once it has options.
    fn current(self) -> Option<Side> {
        let model = self.options?.current();
        Some(Side {
            mark: provider_mark(model.provider(), self.providers),
            name: self.model(model),
        })
    }

    /// The mark of `side`'s model, by its provider, or of its runtime
    /// where it names no model.
    fn mark(self, side: &HandoffSide) -> Option<Mark> {
        match &side.model {
            Some(model) => provider_mark(model.provider(), self.providers),
            None => side.runtime.and_then(Runtime::mark),
        }
    }

    /// `model`'s name, as the runtimes list it, else as the session's
    /// options do (an agent's session names its model by its ID), else
    /// its ID.
    pub(crate) fn model(self, model: &ModelRef) -> String {
        let offered = self.options.map_or(&[][..], ModelOptions::available);
        let listed = (self.listed.iter())
            .chain(offered)
            .find(|choice| choice.model() == model);
        listed.map_or_else(
            || model.model().to_owned(),
            |choice| choice.label().to_owned(),
        )
    }

    /// `side` by its model, or by its runtime where it names no model. A
    /// move between runtimes, from or to `other`, names the runtime too.
    fn side(self, side: &HandoffSide, other: &HandoffSide) -> Side {
        let runtime = runtime_name(side, self.previews);
        let name = match &side.model {
            Some(model) if side.runtime != other.runtime => {
                format!("{runtime} · {}", self.model(model))
            }
            Some(model) => self.model(model),
            None => runtime.to_string(),
        };
        Side {
            mark: self.mark(side),
            name,
        }
    }

    /// The side `moves` moved the session from.
    fn from(self, moves: &HandoffMove) -> Side {
        self.side(&moves.from, &moves.to)
    }

    /// The side `moves` moved the session to.
    fn to(self, moves: &HandoffMove) -> Side {
        self.side(&moves.to, &moves.from)
    }

    pub(crate) fn switched(self, moves: &HandoffMove) -> Label {
        Label::new("Switched to").side(self.to(moves))
    }

    /// `did`, then what `moves` moved the session between: "Handed off ·
    /// A → B", or one name for a handoff that started over on the same
    /// model.
    pub(crate) fn moved(self, did: &str, moves: &HandoffMove) -> Label {
        let label = Label::new(did).text("·");
        if moves.from == moves.to {
            label.side(self.to(moves))
        } else {
            label.side(self.from(moves)).text("→").side(self.to(moves))
        }
    }
}

/// The name of `side`'s runtime, marked as `previews` says, or what stands
/// for one a newer rho added.
fn runtime_name(side: &HandoffSide, previews: Previews) -> SharedString {
    side.runtime
        .map_or("Another runtime".into(), |runtime| previews.label(runtime))
}

/// What the transcript draws handoff `ix` with.
pub(super) struct Notice<'a> {
    pub(super) ix: Ix,
    pub(super) handoff: &'a Handoff,
    pub(super) labels: ModelLabels<'a>,
    /// Its summary, parsed, once it has one.
    pub(super) summary: Option<&'a Entity<TextViewState>>,
    /// The summary's color, if not the notice's ([`super::Find::text_color`]).
    pub(super) summary_color: Option<Hsla>,
    /// Whether its summary shows.
    pub(super) shows: Disclosure,
    /// Whether it is the session's latest handoff, so the session is still
    /// on the model it runs on now, should this one have failed.
    pub(super) latest: bool,
    /// The model its Retry hands off to, if it offers one ([`retry`]).
    pub(super) again: Option<&'a ModelRef>,
    /// The paths and links the session mentions, as its replies link them.
    pub(super) links: &'a Entity<PathLinks>,
    pub(super) room: Room,
    pub(super) act: &'a ActionHandler,
    pub(super) retry: &'a HandoffRetry,
}

impl Notice<'_> {
    pub(super) fn render(self, cx: &App) -> AnyElement {
        let id = SharedString::from(format!("handoff-{}", self.ix));
        let theme = cx.theme();
        let (labels, moves) = (self.labels, &self.handoff.moves);
        let icon = |icon: Lucide| Icon::new(icon).xsmall().flex_shrink_0().into_any_element();
        // On a phone's page a label that doesn't fit one line takes more.
        let words = |label: &Label| match self.room {
            Room::Sides => label.line(),
            Room::Page => label.wrapped(),
        };
        // The rule, its label, and what shows under it.
        let (line, label, under) = match &self.handoff.state {
            HandoffState::Running => {
                let label = labels.moved("Handing off", moves);
                let mark = Spinner::new().xsmall().into_any_element();
                let line = rule_line(mark, words(&label), None, theme.muted_foreground);
                (line, label, Vec::new())
            }
            HandoffState::Done(counts) if moves.from.runtime != moves.to.runtime => {
                return self.seam(&id, counts, cx);
            }
            HandoffState::Done(counts) => {
                let label = self.done_label(counts);
                let toggle = self.summary.map(|_| self.summary_toggle(&id));
                let line = rule_line(
                    icon(Lucide::ArrowRightLeft),
                    words(&label),
                    toggle,
                    theme.muted_foreground,
                );
                let summary = self
                    .summary
                    .filter(|_| self.shows.is_open())
                    .map(|text| summary_text(&id, text, self.summary_color, self.links, cx));
                let under = self.mode_line(&id).into_iter().chain(summary).collect();
                (line, label, under)
            }
            HandoffState::Failed(error) => {
                // Rho also hands off before a turn, to the model the session
                // runs on, so after the latest handoff the session is on its
                // own model; an older one left it on `from`, then.
                let kept = (labels.current())
                    .filter(|_| self.latest)
                    .unwrap_or_else(|| labels.from(moves));
                // The colon is part of the name, so they never wrap apart.
                let mut to = labels.to(moves);
                to.name.push(':');
                let label = Label::new("Couldn't hand off to")
                    .side(to)
                    .text(format!("{error} · still on"))
                    .side(kept);
                let again = (self.again.cloned()).map(|model| retry_button(&id, model, self.retry));
                // A failure's reason wraps, so all of it reads.
                let mark = icon(Lucide::TriangleAlert);
                let line = rule_line(mark, label.wrapped(), again, theme.warning);
                (line, label, Vec::new())
            }
        };
        v_flex()
            .id(id)
            .test_support()
            .aria_label(label.to_string())
            .w_full()
            .gap(space::SIBLING)
            .child(line)
            .children(under)
            .into_any_element()
    }

    /// A completed handoff to another runtime, `id`, of `counts`: the seam
    /// between the two sides, the agent after it starting from the summary,
    /// which the disclosure under it quotes.
    fn seam(&self, id: &SharedString, counts: &Compaction, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (labels, moves) = (self.labels, &self.handoff.moves);
        let label = self.done_label(counts);
        let side = |side: &HandoffSide| {
            let icon = mark_icon(labels.mark(side));
            let (runtime_icon, model) = match &side.model {
                Some(model) => (None, Some((icon, labels.model(model)))),
                None => (Some(icon), None),
            };
            v_flex()
                .items_center()
                .min_w_0()
                .gap(space::PART)
                .child(
                    h_flex()
                        .gap(space::PART)
                        .text_sm()
                        .font_semibold()
                        .text_color(theme.foreground)
                        .children(runtime_icon)
                        .child(div().min_w_0().child(runtime_name(side, labels.previews))),
                )
                .children(model.map(|(icon, model)| {
                    h_flex()
                        .max_w_full()
                        .gap(space::PART)
                        .text_xs()
                        .child(icon)
                        .child(div().min_w_0().truncate().child(model))
                }))
        };
        let sides = h_flex()
            .w_full()
            .justify_center()
            .gap(space::GROUP)
            .child(side(&moves.from))
            .child(Icon::new(Lucide::ArrowRight).small().flex_shrink_0())
            .child(side(&moves.to));
        let starts = h_flex()
            .w_full()
            .justify_center()
            .gap(space::SIBLING)
            .child(centered_line(self.room).child(format!(
                "{} starts from a summary of the conversation above",
                moves.to.runtime.map_or("Another runtime", Runtime::name)
            )))
            .children(self.summary.map(|_| self.summary_toggle(id)));
        let summary = self
            .summary
            .filter(|_| self.shows.is_open())
            .map(|text| summary_text(id, text, self.summary_color, self.links, cx));
        let rule = || {
            h_flex()
                .w_full()
                .child(Separator::horizontal_dashed().flex_1())
        };
        v_flex()
            .id(id.clone())
            .test_support()
            .aria_label(label.to_string())
            .w_full()
            .gap(space::SIBLING)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(rule())
            .child(sides)
            .child(starts)
            .children(self.mode_line(id))
            .children(summary)
            .child(rule())
            .into_any_element()
    }

    /// What a completed handoff, of `counts`, says it did.
    fn done_label(&self, counts: &Compaction) -> Label {
        self.labels
            .moved("Handed off", &self.handoff.moves)
            .text(format!(
                "· {} → {} tokens",
                usage::tokens(counts.before.tokens),
                usage::tokens(counts.after.tokens),
            ))
    }

    /// The permission mode the move changed, and why, if it changed it.
    fn mode_line(&self, id: &str) -> Option<AnyElement> {
        let moves = &self.handoff.moves;
        let change = moves.mode_change?;
        let (from, to) = (change.from.label(), change.to.label());
        // Only a runtime the session moved to can be what can't run it.
        let moved_to = moves
            .to
            .runtime
            .filter(|_| moves.from.runtime != moves.to.runtime);
        let why = match moved_to {
            Some(runtime) => format!("{from} → {to}: {} can't run {from}", runtime.name()),
            None => format!("{from} → {to}"),
        };
        Some(
            h_flex()
                .id(SharedString::from(format!("{id}-mode")))
                .test_support()
                .aria_label(why.clone())
                .w_full()
                .justify_center()
                .gap_1()
                .text_xs()
                .child(Icon::new(Lucide::Shield).xsmall().flex_shrink_0())
                .child(centered_line(self.room).child(why))
                .into_any_element(),
        )
    }

    /// The Summary disclosure, of the notice `id`.
    fn summary_toggle(&self, id: &str) -> AnyElement {
        let (act, entry) = (Rc::clone(self.act), self.ix.now);
        Button::new(SharedString::from(format!("{id}-summary")))
            .ghost()
            .with_size(crate::design::INLINE)
            .icon(if self.shows.is_open() {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            })
            .label("Summary")
            .on_click(move |_, window, cx| act(Action::Card { entry }, window, cx))
            .into_any_element()
    }
}

/// The summary `text`, quoted under the notice `id`, its links opening as
/// a reply's do through `links`.
fn summary_text(
    id: &str,
    text: &Entity<TextViewState>,
    color: Option<Hsla>,
    links: &Entity<PathLinks>,
    cx: &App,
) -> AnyElement {
    div()
        .id(SharedString::from(format!("{id}-summary-text")))
        .test_support()
        .mx_4()
        .pl_3()
        .border_l_2()
        .border_color(cx.theme().border)
        // The size `small_text` is, which the headings take too.
        .text_sm()
        .when_some(color, gpui_kit::Styled::text_color)
        .child(
            // The summary's headings name its sections, as labels in a
            // quote, so they keep the body's size.
            crate::wide_tables::draw(
                crate::decoded::text_view(text),
                text,
                message_style(small_text(cx), cx).heading_font_size(|_, body| body),
                cx,
            )
            .code_block_actions(code_actions)
            .on_link_click(link_menu::on_url_click(links))
            .selectable(true),
        )
        .into_any_element()
}

/// The Retry of a failed handoff, whose notice is `id`, to `model`.
fn retry_button(id: &str, model: ModelRef, retry: &HandoffRetry) -> AnyElement {
    let retry = Rc::clone(retry);
    Button::new(SharedString::from(format!("{id}-retry")))
        .outline()
        .with_size(TOOL)
        .icon(Lucide::RotateCw)
        .label("Retry")
        .on_click(move |_, window, cx| retry(model.clone(), window, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{ProviderOffer, SetupKind, SetupMethod, SetupPurpose};

    use super::*;

    /// A side takes its model's provider's mark, one the machine's entries
    /// sign in to included, else its runtime's, and none, the neutral
    /// glyph's, rather than another's.
    #[test]
    fn a_side_is_marked_by_what_serves_it() {
        let mut method = SetupMethod::new("mistral:eu", "API key", SetupKind::Form, Vec::new());
        method.provider = Some("mistral-eu".to_owned());
        let offer = ProviderOffer::new(SetupPurpose::Conversation, vec![method]);
        let providers = [ProviderEntry::new("mistral", "Mistral AI", offer)];
        let labels = ModelLabels::new(None, &[], &providers, Previews::default());
        let model = |provider: &str| Some(ModelRef::new(provider, "m"));
        let cases = [
            (Some(Runtime::Rho), model("openai-codex"), Some(Mark::Codex)),
            (Some(Runtime::Rho), model("mistral-eu"), Some(Mark::Mistral)),
            (Some(Runtime::Rho), model("cliproxyapi"), None),
            // The model's provider, not the runtime, names an unknown one.
            (Some(Runtime::Devin), model("cliproxyapi"), None),
            (Some(Runtime::Devin), None, Some(Mark::Devin)),
            (Some(Runtime::Rho), None, None),
            (None, None, None),
        ];
        for (runtime, model, mark) in cases {
            let side = HandoffSide { runtime, model };
            assert_eq!(labels.mark(&side), mark, "{side:?}");
        }
    }
}
