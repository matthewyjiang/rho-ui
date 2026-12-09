//! An active lead's card ([`crate::session_list`]'s `lead_tree`): a raised
//! band across the sidebar that sets the lead and its tree apart from
//! plain sessions. It holds the lead's own row, its project and title over
//! its status; a row for each request under it that waits on the person,
//! the question over who asks, which opens the asking session; a row for
//! each workstream, its title over what it comes to ("2 of 4 merged ·
//! Working"); and the line over the finished ones. The list is virtual, so
//! each item draws its own piece of the card: the top with the lead, the
//! rest under it, and the bottom as an item of its own. Cards one after
//! another share the hairline between them.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, IconName, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, Context, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    Rems, SharedString, StatefulInteractiveElement as _, Styled, WeakEntity,
};

use super::children::nested_line;
use super::{
    project_line, status, title_line, Clock, Indent, SidebarView, FOLD_REMS, GUTTER_REMS,
    LINE_REMS, NEST_REMS, SHELVED_PAD_REMS, TITLE_REMS,
};
use crate::design::space;
use crate::machines::MachineTag;
use crate::machines::SessionKey;
use crate::motion;
use crate::pr_mark::state_shown;
use crate::pull_requests::PullRequests;
use crate::session_list::{
    Activity, AskLine, DoneLine, Fold, Phase, PrState, Progress, Rollup, Row, StreamKind,
};
use rho_ui_core::{InputRequest, PullRequestState};

/// Inside the card, above its first row and below its last.
const CARD_PAD_REMS: f32 = space::PART.0;

/// The card's last piece, under its last row.
pub(super) const CARD_END_REMS: f32 = CARD_PAD_REMS;

/// The lead's own row atop its card: its projects and status, then its
/// title, under the card's padding.
pub(super) const LEAD_REMS: f32 = CARD_PAD_REMS
    + LINE_REMS
    + TITLE_REMS
    + space::PART.0
    + 2. * SHELVED_PAD_REMS
    + 2. * GUTTER_REMS;

/// A needs-you or workstream row: its title over one line of small text.
pub(super) const TWO_LINE_REMS: f32 =
    TITLE_REMS + LINE_REMS + 2. * SHELVED_PAD_REMS + 2. * GUTTER_REMS;

/// How far past the lead's content a row under it sets its glyph. Its
/// highlight stays as wide as the lead's ([`Indent::Flush`]); a started
/// session's row sets its highlight [`NEST_REMS`] in instead, and its glyph
/// a slot's `px_2` (0.5 rem) inside that, so the two glyphs line up.
const UNDER: Rems = Rems(NEST_REMS - 0.5);

/// Whether a card draws the hairline along its top.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TopEdge {
    Own,
    /// The card right over it drew it, along its bottom.
    Shared,
}

/// Where in its card an item's piece is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Piece {
    /// The lead's row.
    Top(TopEdge),
    Middle,
    Bottom,
}

/// The card's surface, raised over the sidebar's.
fn card_bg(theme: &Theme) -> Hsla {
    theme.group_box
}

/// `content`, `height` tall, as `piece` of a card: a band across the
/// sidebar, so its rows' highlights line up with every other row's. A
/// hairline edges it top and bottom: a theme's grouped surface can sit a
/// shade off the sidebar's, as the light themes' does. The surface is
/// drawn behind the content, so the hairlines don't move the rows.
fn card_piece(content: impl IntoElement, height: f32, piece: Piece, theme: &Theme) -> AnyElement {
    let surface = div()
        .absolute()
        .inset_0()
        .bg(card_bg(theme))
        .border_color(theme.border)
        .map(|this| match piece {
            Piece::Top(TopEdge::Own) => this.border_t_1(),
            Piece::Top(TopEdge::Shared) | Piece::Middle => this,
            Piece::Bottom => this.border_b_1(),
        });
    div()
        .relative()
        .h(rems(height))
        .when(matches!(piece, Piece::Top(_)), |this| {
            this.pt(rems(CARD_PAD_REMS))
        })
        .child(surface)
        .child(content)
        .into_any_element()
}

impl SidebarView {
    /// The lead's own row atop its card: as an active row, but with no
    /// branch line, which a lead, working in many projects, has none for.
    /// The machine's label, with more than one machine, follows its title.
    pub(super) fn render_lead(
        &self,
        row: &Row,
        machine: Option<MachineTag>,
        top: TopEdge,
        clock: Clock,
        view: &WeakEntity<Self>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let projects = &self.projects_of(row.kind, Some(row.workspace), &row.added, cx);
        let state = self.row_state(row);
        let right = state
            .hovered
            .then(|| self.render_actions(row, cx))
            .flatten()
            .unwrap_or_else(|| status(row, self.asked(row), clock, theme));
        let lit = super::row_bg(state, theme).map_or(card_bg(theme), |bg| card_bg(theme).blend(bg));
        let title = self.rename_box(row, cx).unwrap_or_else(|| {
            title_line(
                &row.element_id,
                row.title().into(),
                row.runtime,
                state,
                theme,
            )
            .when_some(
                machine,
                |this,
                 MachineTag {
                     label,
                     icon,
                     asleep,
                 }| {
                    let spoken = if asleep {
                        SharedString::from(format!("{label}, asleep"))
                    } else {
                        label.clone()
                    };
                    this.child(div().flex_1()).child(
                        h_flex()
                            .id(SharedString::from(format!("{}-machine", row.element_id)))
                            .test_support()
                            .aria_label(spoken)
                            .flex_shrink_0()
                            .gap_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(Icon::new(icon).xsmall())
                            .child(label)
                            .when(asleep, |this| this.child(super::elsewhere::moon(theme))),
                    )
                },
            )
            .into_any_element()
        });
        let inner = v_flex()
            .id(SharedString::from(&row.element_id))
            .test_support()
            .gap(space::PART)
            .py(rems(SHELVED_PAD_REMS))
            .child(project_line(&row.element_id, projects, lit, theme).child(right))
            .child(title);
        let height = LEAD_REMS - CARD_PAD_REMS;
        let frame = Self::row_frame(rems(height), row, Indent::Flush, state, inner, view, cx);
        card_piece(frame, LEAD_REMS, Piece::Top(top), theme)
    }

    /// A request under a lead that waits on the person: the question, then
    /// who asks. It opens the asking session, whose transcript holds the
    /// question. It rises into place as the wait begins.
    pub(super) fn render_ask(&self, line: AskLine, cx: &Context<'_, Self>) -> AnyElement {
        let theme = cx.theme();
        let row = self.list.row_at(line.row);
        let request = &row.asks[line.ask];
        let id = SharedString::from(format!("ask-{}-{}", row.id, line.ask));
        let question = question(request);
        let hover = theme.sidebar_accent.opacity(0.5);
        let open = row.id.clone();
        let inner = h_flex()
            .id(id.clone())
            .test_support()
            .aria_label(question.clone())
            .size_full()
            .items_start()
            .px_2()
            .gap(space::PART)
            .py(rems(SHELVED_PAD_REMS))
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open(&open, cx);
            }))
            .child(glyph_cell(Lucide::CircleAlert, theme.warning))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .h(rems(TITLE_REMS))
                            .truncate()
                            .text_sm()
                            .child(question),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id}-asker")))
                            .test_support()
                            .aria_label(row.display_title())
                            .h(rems(LINE_REMS))
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(row.display_title())),
                    ),
            );
        let slot = div()
            .h(rems(TWO_LINE_REMS))
            .px_2()
            .py(rems(GUTTER_REMS))
            .child(inner);
        let entering = match row.activity {
            Activity::Waiting(since) => motion::still_entering(since.elapsed(), cx),
            _ => false,
        };
        let slot = if entering {
            motion::enter(
                SharedString::from(format!("{id}-enter-{}", request.id().as_u64())),
                div().size_full().child(slot),
                cx,
            )
            .into_any_element()
        } else {
            slot.into_any_element()
        };
        card_piece(slot, TWO_LINE_REMS, Piece::Middle, theme)
    }

    /// A workstream under a lead: a glyph for what it is, an orchestrator
    /// or a worker on its own, its title, and what it comes to under it. A
    /// finished one is muted.
    pub(super) fn render_stream(
        &self,
        ix: usize,
        view: &WeakEntity<Self>,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let stream = self.list.stream_at(ix);
        let row = self.list.row_at(stream.row);
        let state = self.row_state(row);
        let prs = self.prs.read(cx);
        let rollup = self.list.rollup(stream, |id| pr_state(prs, id));
        let glyph = stream_glyph(stream.kind);
        let muted = row.finished() && !state.active;
        // Renaming, the box takes the title's line.
        let title = self.rename_box(row, cx).unwrap_or_else(|| {
            div()
                .id(SharedString::from(format!("{}-title", row.element_id)))
                .test_support()
                .h(rems(TITLE_REMS))
                .min_w_0()
                .truncate()
                .text_sm()
                .when(state.active, gpui_kit::component::StyledExt::font_medium)
                .when(muted, |this| this.text_color(theme.muted_foreground))
                .child(SharedString::from(row.display_title()))
                .into_any_element()
        });
        let inner = h_flex()
            .id(SharedString::from(&row.element_id))
            .test_support()
            .items_start()
            .gap(space::PART)
            .py(rems(SHELVED_PAD_REMS))
            .child(glyph_cell(glyph, theme.muted_foreground))
            .child(v_flex().flex_1().min_w_0().child(title).child(rollup_line(
                &row.element_id,
                rollup,
                theme,
            )))
            .children(self.machine_pill(row, cx));
        let frame = Self::row_frame(
            rems(TWO_LINE_REMS),
            row,
            Indent::Flush,
            state,
            inner,
            view,
            cx,
        );
        // A finished one rises into place as the user opens the done line.
        let opened = self
            .done_toggled
            .as_ref()
            .filter(|(lead, _)| row.parent_id() == Some(lead));
        let entering = row.finished()
            && opened.is_some_and(|(_, at)| motion::still_entering(at.elapsed(), cx));
        if entering {
            let id = SharedString::from(format!("{}-enter", row.element_id));
            let frame = motion::enter(id, div().size_full().child(frame), cx);
            return card_piece(frame, TWO_LINE_REMS, Piece::Middle, theme);
        }
        card_piece(frame, TWO_LINE_REMS, Piece::Middle, theme)
    }

    /// "› 2 done": the line over a lead's finished workstreams. A click
    /// shows them under it, or hides them, unless a search or one of them
    /// on screen holds them open, which leaves out the chevron.
    pub(super) fn render_lead_done(&self, line: DoneLine, cx: &Context<'_, Self>) -> AnyElement {
        let lead = self.list.row_at(line.lead);
        let chevron = match line.fold {
            Fold::Open => Some(IconName::ChevronDown),
            Fold::Closed => Some(IconName::ChevronRight),
            Fold::Showing => None,
        };
        let key = lead.id.clone();
        let id = SharedString::from(format!("{}-done", lead.element_id));
        let label = format!("{} done", line.count);
        // Its chevron under the rows' glyphs: the line's own inset, its
        // `px_2` (0.5 rem), and theirs.
        let done = nested_line(id, label.clone(), chevron, cx)
            .pl(rems(0.5 + UNDER.0))
            .when(line.fold != Fold::Showing, |this| {
                this.on_click(cx.listener(move |this, _, _, cx| this.toggle_settled(&key, cx)))
            })
            .child(label);
        let slot = div()
            .h(rems(FOLD_REMS))
            .px_2()
            .py(rems(GUTTER_REMS))
            .child(done);
        card_piece(slot, FOLD_REMS, Piece::Middle, cx.theme())
    }

    /// The card's bottom, under its last row.
    pub(super) fn render_card_end(cx: &Context<'_, Self>) -> AnyElement {
        card_piece(div(), CARD_END_REMS, Piece::Bottom, cx.theme())
    }
}

/// What leads a row under the lead: `icon` in `color`, on its title's line,
/// set in by [`UNDER`].
fn glyph_cell(icon: Lucide, color: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .ml(UNDER)
        .h(rems(TITLE_REMS))
        .flex()
        .items_center()
        .text_color(color)
        .child(Icon::new(icon).xsmall())
}

/// `request`'s question on one line of plain text. rho titles an approval
/// with its command in code spans, which read there as stray backticks.
pub(crate) fn question(request: &InputRequest) -> SharedString {
    request.title().replace('`', "").into()
}

/// What leads a workstream's row: a tree for an orchestrator, a pull
/// request for a worker.
pub(crate) fn stream_glyph(kind: StreamKind) -> Lucide {
    match kind {
        StreamKind::Orchestrator => Lucide::Network,
        StreamKind::Worker => Lucide::GitPullRequest,
    }
}

/// What a rollup reads of session `id`'s pull request in `prs`.
pub(crate) fn pr_state(prs: &PullRequests, id: &SessionKey) -> Option<PrState> {
    let mark = prs.mark(id)?;
    Some(PrState {
        number: mark.pr.id.number,
        state: mark.pr.state,
        checks: mark.pr.rollup,
    })
}

/// `rollup` as a line of small text, `id`'s `-rollup`: how far it got,
/// muted, then what it does, in its color with its icon.
pub(crate) fn rollup_line(id: &str, rollup: Rollup, theme: &Theme) -> AnyElement {
    let progress = rollup.progress.map(Progress::label);
    let (icon, color) = phase_mark(rollup.phase, theme);
    h_flex()
        .id(SharedString::from(format!("{id}-rollup")))
        .test_support()
        .aria_label(rollup.label())
        .h(rems(LINE_REMS))
        .min_w_0()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .when_some(progress, |this, progress| {
            this.child(div().flex_shrink_0().child(progress)).child("·")
        })
        .child(
            h_flex()
                .min_w_0()
                .gap_1()
                .text_color(color)
                .child(Icon::new(icon).xsmall().flex_shrink_0())
                .child(div().min_w_0().truncate().child(rollup.phase.word())),
        )
        .into_any_element()
}

/// The icon and color a workstream's rollup says `phase` in: as a
/// session's row says its status, and a pull request's mark its state.
fn phase_mark(phase: Phase, theme: &Theme) -> (Lucide, Hsla) {
    let pr = |state| {
        let (_, icon, color) = state_shown(state, theme);
        (icon, color)
    };
    match phase {
        Phase::NeedsYou => (Lucide::CircleAlert, theme.warning),
        Phase::CantRestore => (Lucide::TriangleAlert, theme.warning),
        Phase::Done | Phase::CiPassed => (Lucide::CircleCheck, theme.success),
        Phase::Working => (Lucide::CircleDashed, theme.blue),
        Phase::Asking => (Lucide::MessageCircleQuestionMark, theme.blue),
        Phase::Queued(_) => (Lucide::Hourglass, theme.muted_foreground),
        Phase::CiFailing => (Lucide::CircleX, theme.danger),
        Phase::CiRunning => (Lucide::CircleDashed, theme.muted_foreground),
        Phase::Merged => pr(PullRequestState::Merged),
        Phase::Draft => pr(PullRequestState::Draft),
        Phase::Closed => pr(PullRequestState::Closed),
        Phase::Open => pr(PullRequestState::Open),
        Phase::Idle => (Lucide::Circle, theme.muted_foreground),
    }
}
