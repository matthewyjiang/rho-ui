//! A lead's controls and its stage lanes. A worker's own state decides
//! where it belongs, never the rollup of its whole workstream.

use gpui_kit::component::{
    button::ButtonVariants as _,
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    Selectable as _,
};
use gpui_kit::Anchor;
use rho_ui_core::PullRequestState;

use super::*;
use crate::design::CHROME;
use crate::menus::DropdownMenu as _;
use crate::session_list::Status;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Filters {
    stage: Option<Stage>,
    pr: PrFilter,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PrFilter {
    #[default]
    Any,
    Without,
    State(PullRequestState),
}

impl Filters {
    pub(super) fn active(self) -> bool {
        self != Self::default()
    }

    pub(super) fn matches(self, agent: &Agent, prs: &PullRequests) -> bool {
        self.stage.is_none_or(|stage| stage == agent.stage())
            && match self.pr {
                PrFilter::Any => true,
                PrFilter::Without => {
                    agent.child.is_delegated()
                        || (agent.pr.is_none()
                            && prs.of(&agent.id).is_none_or(|set| set.linked.is_empty()))
                }
                PrFilter::State(state) => agent.pr.as_ref().is_some_and(|pr| pr.state == state),
            }
    }

    fn menu(self, mut menu: PopupMenu, view: &gpui_kit::WeakEntity<AgentsSurface>) -> PopupMenu {
        let choice = |label: &'static str, next: Self| {
            let view = view.clone();
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.filters = next;
                    cx.notify();
                });
            })
        };
        menu = menu.label("Working status");
        for stage in Stage::ALL {
            let next = (Some(stage) != self.stage).then_some(stage);
            menu = menu.item(
                choice(
                    Part::from(stage).label(),
                    Self {
                        stage: next,
                        ..self
                    },
                )
                .checked(self.stage == Some(stage)),
            );
        }
        menu = menu.separator().label("Pull request");
        for (label, pr) in [
            ("Open", PrFilter::State(PullRequestState::Open)),
            ("Draft", PrFilter::State(PullRequestState::Draft)),
            ("Merged", PrFilter::State(PullRequestState::Merged)),
            ("Closed", PrFilter::State(PullRequestState::Closed)),
            ("No PR", PrFilter::Without),
        ] {
            let checked = self.pr == pr;
            let next = if checked { PrFilter::Any } else { pr };
            menu = menu.item(choice(label, Self { pr: next, ..self }).checked(checked));
        }
        menu.separator()
            .item(choice("Clear filters", Self::default()).disabled(!self.active()))
    }
}

impl AgentsSurface {
    pub(super) fn controls(&self, cx: &Context<'_, Self>) -> impl IntoElement {
        let filters = self.filters;
        let view = cx.weak_entity();
        let (icon, switch) = if self.board {
            (Lucide::LayoutList, "Switch to list view")
        } else {
            (Lucide::Columns2, "Switch to board view")
        };
        let label = if filters.active() {
            "Filter agents (active)"
        } else {
            "Filter agents"
        };
        h_flex()
            .justify_end()
            .flex_shrink_0()
            .px_3()
            .pt_2()
            .gap_1()
            .child(
                Button::new("agents-filter")
                    .ghost()
                    .with_size(CHROME)
                    .icon(Lucide::ListFilter)
                    .selected(filters.active())
                    .accessibility_label(label)
                    .tooltip(label)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        filters.menu(menu, &view)
                    }),
            )
            .child(
                Button::new("agents-layout")
                    .ghost()
                    .with_size(CHROME)
                    .icon(icon)
                    .accessibility_label(switch)
                    .tooltip(switch)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.board = !this.board;
                        this.scroll = InView::default();
                        cx.notify();
                    })),
            )
    }

    /// `agent`'s card, from its `row`: its title, its workstream's under a
    /// `parent`, what it asks the person, and its state. It opens the agent.
    pub(super) fn card(
        &self,
        agent: &Agent,
        row: &Row,
        parent: Option<&Row>,
        cx: &Context<'_, Self>,
    ) -> Item {
        let row_id: SharedString = format!("agents-item-{}", agent.id).into();
        let id = agent.id.clone();
        let state = self.agent_state(agent, &row_id, cx);
        // The job list can still hold a request its open view saw answered.
        let waits = matches!(agent.status, Some(Status::NeedsYou(_)));
        let list = self.sidebar.read(cx).list();
        let asks = row.asks.iter().filter(|_| waits);
        let asks = asks.enumerate().map(|(ix, ask)| {
            question_text(
                format!("{row_id}-ask-{ix}").into(),
                sidebar::question(list, row, ask),
            )
        });
        let asks: Vec<_> = asks.collect();
        let card = Button::new(row_id)
            .ghost()
            .tab_stop(false)
            .h_auto()
            .w_full()
            .accessibility_label(agent.title.clone())
            .px_2()
            .py_2()
            .rounded(cx.theme().radius)
            .bg(cx.theme().background)
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(div().text_sm().truncate().child(agent.title.clone()))
                    .children(parent.map(|row| {
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(SharedString::from(row.display_title()))
                    }))
                    .children(asks)
                    .children(state),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_session(&id, cx)));
        Item::row(RowId::Session(agent.id.clone()), agent.title.clone(), card)
    }
}

/// The board of `lanes`, a part each with its cards.
pub(super) fn board(
    lanes: impl Iterator<Item = (Part, Vec<AnyElement>)>,
    cx: &App,
) -> impl StatefulInteractiveElement + IntoElement {
    let lanes = lanes.map(|(part, cards)| {
        v_flex()
            .min_w_0()
            .flex_grow(1.)
            // Two lanes fit in the expanded panel; a narrow panel wraps to one.
            .flex_basis(rems(12.))
            .rounded(cx.theme().radius)
            .bg(cx.theme().muted)
            .p_2()
            .gap_2()
            .child(part_header(part.id(), part.label(), cx))
            .children(cards)
    });
    h_flex()
        .id("agents-board")
        .test_support()
        .flex_wrap()
        .items_start()
        .p_3()
        .gap_3()
        .children(lanes)
}
