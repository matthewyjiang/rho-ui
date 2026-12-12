//! The notice a context handoff leaves in the transcript: the compaction
//! divider's twin, a dashed rule naming the move, since the model after
//! it reads what came before only as a summary. Its Summary disclosure
//! quotes that summary. While the summary is written the mark spins; a
//! handoff that failed says why, in the warning color, with Retry on the
//! latest one. A move that changed the permission mode, as to a runtime
//! that can't run the session's, says so under the rule.
//!
//! A handoff to another runtime that completed is a seam instead: a band
//! between two dashed rules naming each side's runtime over its model, and
//! saying that the agent after it starts from a summary, since the session
//! goes on in another agent that sees nothing else of it.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    separator::Separator,
    spinner::Spinner,
    text::{TextView, TextViewState},
    v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::{
    div, AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{
    Compaction, Entry, Handoff, HandoffMove, HandoffSide, HandoffState, ModelChoice, ModelOptions,
    ModelRef, Runtime,
};

use super::{code_actions, divider, message_style, rule_line, small_text, Action, ActionHandler};
use crate::design::space;
use crate::previews::Previews;
use crate::work::Disclosure;
use crate::{link_menu, path_links::PathLinks, usage};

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

/// The names of a session's models, as the daemon lists each runtime's,
/// as the model picker names them, else as the session's options list
/// them (`None` until the session has options): a handoff to another
/// runtime moves between models the session's options list only on one
/// side.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ModelLabels<'a> {
    options: Option<&'a ModelOptions>,
    listed: &'a [ModelChoice],
    /// The runtimes it names as previews.
    previews: Previews,
}

impl<'a> ModelLabels<'a> {
    pub(crate) fn new(
        options: Option<&'a ModelOptions>,
        listed: &'a [ModelChoice],
        previews: Previews,
    ) -> Self {
        Self {
            options,
            listed,
            previews,
        }
    }

    /// The name of the model the session runs on, once it has options.
    fn current(self) -> Option<String> {
        self.options.map(|options| self.model(options.current()))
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
    fn side(self, side: &HandoffSide, other: &HandoffSide) -> String {
        let runtime = runtime_name(side, self.previews);
        match &side.model {
            Some(model) if side.runtime != other.runtime => {
                format!("{runtime} · {}", self.model(model))
            }
            Some(model) => self.model(model),
            None => runtime.to_string(),
        }
    }

    /// The side `moves` moved the session from.
    fn from(self, moves: &HandoffMove) -> String {
        self.side(&moves.from, &moves.to)
    }

    /// The side `moves` moved the session to.
    fn to(self, moves: &HandoffMove) -> String {
        self.side(&moves.to, &moves.from)
    }

    /// What `moves` moved the session between: "A → B", or one name for a
    /// handoff that started over on the same model.
    pub(crate) fn moved(self, moves: &HandoffMove) -> String {
        if moves.from == moves.to {
            self.to(moves)
        } else {
            format!("{} → {}", self.from(moves), self.to(moves))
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
    pub(super) ix: usize,
    pub(super) handoff: &'a Handoff,
    pub(super) labels: ModelLabels<'a>,
    /// Its summary, parsed, once it has one.
    pub(super) summary: Option<&'a Entity<TextViewState>>,
    /// Whether its summary shows.
    pub(super) shows: Disclosure,
    /// Whether it is the session's latest handoff, so the session is still
    /// on the model it runs on now, should this one have failed.
    pub(super) latest: bool,
    /// The model its Retry hands off to, if it offers one ([`retry`]).
    pub(super) again: Option<&'a ModelRef>,
    /// The paths and links the session mentions, as its replies link them.
    pub(super) links: &'a Entity<PathLinks>,
    pub(super) act: &'a ActionHandler,
    pub(super) retry: &'a HandoffRetry,
}

impl Notice<'_> {
    pub(super) fn render(self, cx: &App) -> AnyElement {
        let id = SharedString::from(format!("handoff-{}", self.ix));
        let theme = cx.theme();
        let (labels, moves) = (self.labels, &self.handoff.moves);
        let icon = |icon: Lucide| Icon::new(icon).xsmall().flex_shrink_0().into_any_element();
        // The rule, its label, and what shows under it.
        let (line, label, under) = match &self.handoff.state {
            HandoffState::Running => {
                let label = format!("Handing off · {}", labels.moved(moves));
                let mark = Spinner::new().xsmall().into_any_element();
                let line = divider(mark, label.clone(), None, theme.muted_foreground);
                (line, label, Vec::new())
            }
            HandoffState::Done(counts) if moves.from.runtime != moves.to.runtime => {
                return self.seam(&id, counts, cx);
            }
            HandoffState::Done(counts) => {
                let label = self.done_label(counts);
                let toggle = self.summary.map(|_| self.summary_toggle(&id));
                let line = divider(
                    icon(Lucide::ArrowRightLeft),
                    label.clone(),
                    toggle,
                    theme.muted_foreground,
                );
                let summary = self
                    .summary
                    .filter(|_| self.shows.is_open())
                    .map(|text| summary_text(&id, text, self.links, cx));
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
                let label = format!(
                    "Couldn't hand off to {}: {error} · still on {kept}",
                    labels.to(moves),
                );
                let again = (self.again.cloned()).map(|model| retry_button(&id, model, self.retry));
                // A failure's reason wraps, so all of it reads.
                let text = div().min_w_0().child(label.clone());
                let line = rule_line(icon(Lucide::TriangleAlert), text, again, theme.warning);
                (line, label, Vec::new())
            }
        };
        v_flex()
            .id(id)
            .test_support()
            .aria_label(label)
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
            let model = side.model.as_ref().map(|model| labels.model(model));
            v_flex()
                .items_center()
                .min_w_0()
                .gap(space::PART)
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(runtime_name(side, labels.previews)),
                )
                .children(model.map(|model| div().text_xs().truncate().child(model)))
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
            .child(div().min_w_0().truncate().child(format!(
                "{} starts from a summary of the conversation above",
                moves.to.runtime.map_or("Another runtime", Runtime::name)
            )))
            .children(self.summary.map(|_| self.summary_toggle(id)));
        let summary = self
            .summary
            .filter(|_| self.shows.is_open())
            .map(|text| summary_text(id, text, self.links, cx));
        let rule = || {
            h_flex()
                .w_full()
                .child(Separator::horizontal_dashed().flex_1())
        };
        v_flex()
            .id(id.clone())
            .test_support()
            .aria_label(label)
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
    fn done_label(&self, counts: &Compaction) -> String {
        format!(
            "Handed off · {} · {} → {} tokens",
            self.labels.moved(&self.handoff.moves),
            usage::tokens(counts.before.tokens),
            usage::tokens(counts.after.tokens),
        )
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
                .child(div().min_w_0().truncate().child(why))
                .into_any_element(),
        )
    }

    /// The Summary disclosure, of the notice `id`.
    fn summary_toggle(&self, id: &str) -> AnyElement {
        let (act, entry) = (Rc::clone(self.act), self.ix);
        Button::new(SharedString::from(format!("{id}-summary")))
            .ghost()
            .xsmall()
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
        .child(
            TextView::new(text)
                // The summary's headings name its sections, as labels in a
                // quote, so they keep the body's size.
                .style(message_style(small_text(cx), cx).heading_font_size(|_, body| body))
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
        .xsmall()
        .icon(Lucide::RefreshCw)
        .label("Retry")
        .on_click(move |_, window, cx| retry(model.clone(), window, cx))
        .into_any_element()
}
