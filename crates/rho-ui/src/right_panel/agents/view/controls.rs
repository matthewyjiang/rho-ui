//! Filters and layout shared by leads and bots.

use gpui_kit::component::{
    button::ButtonVariants as _,
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
};
use gpui_kit::Anchor;
use rho_ui_core::PullRequestState;

use super::*;
use crate::design::{space, Pill as _, Touch as _};
use crate::menus::DropdownMenu as _;
use crate::segmented;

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

const PRS: [(&str, PrFilter); 5] = [
    ("Open", PrFilter::State(PullRequestState::Open)),
    ("Draft", PrFilter::State(PullRequestState::Draft)),
    ("Merged", PrFilter::State(PullRequestState::Merged)),
    ("Closed", PrFilter::State(PullRequestState::Closed)),
    ("No PR", PrFilter::Without),
];

impl Filters {
    pub(super) fn active(self) -> bool {
        self.count() != 0
    }

    fn count(self) -> usize {
        usize::from(self.stage.is_some()) + usize::from(self.pr != PrFilter::Any)
    }

    pub(super) fn matches(self, row: &Row, agent: &Agent, prs: &PullRequests) -> bool {
        self.stage.is_none_or(|stage| {
            stage == agent.stage() && (!row.is_channels() || stage == Stage::NeedsYou)
        }) && match self.pr {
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
                    this.filter(next, cx);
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
        for (label, pr) in PRS {
            let checked = self.pr == pr;
            let next = if checked { PrFilter::Any } else { pr };
            menu = menu.item(choice(label, Self { pr: next, ..self }).checked(checked));
        }
        menu.separator()
            .item(choice("Clear filters", Self::default()).disabled(!self.active()))
    }
}

impl AgentsSurface {
    pub(super) fn toolbar(
        &self,
        search: &search::Search,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        let field = sidebar::search_field(&search.input, cx)
            .touch_row(window)
            .aria_label("Search agents");
        let field = div()
            .id("agents-search")
            .test_support()
            .flex_1()
            .min_w_0()
            .child(field);
        let field = row_keys::listen(field, Self::row_key, cx);
        let filters = self.filters;
        let label = if filters.active() {
            "Filter agents (active)"
        } else {
            "Filter agents"
        };
        let view = cx.weak_entity();
        let filter = sidebar::filter_button("agents-filter", filters.count(), cx)
            .touch_area(window)
            .accessibility_label(label)
            .tooltip(label)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                filters.menu(menu, &view)
            });
        let tools = h_flex()
            .gap(space::SIBLING)
            .child(field)
            .child(filter)
            .child(self.layout_switch(window, cx));
        v_flex()
            .flex_shrink_0()
            .px_3()
            .pt(space::SIBLING)
            .gap(space::SIBLING)
            .child(tools)
            .when(filters.active(), |bar| bar.child(self.chips(window, cx)))
    }

    fn layout_switch(&self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let items = [
            (
                "agents-show-list",
                "Switch to list view",
                Lucide::LayoutList,
                false,
            ),
            (
                "agents-show-board",
                "Switch to board view",
                Lucide::Columns2,
                true,
            ),
        ]
        .map(|(id, label, icon, board)| {
            let pick = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.board = board.then(board::Board::default);
                this.scroll = InView::default();
                cx.notify();
            });
            segmented::item(
                id,
                "",
                (board, self.board.is_some()),
                Some(pick),
                window,
                cx,
            )
            .accessibility_label(label)
            .touch_area(window)
            .px_0()
            .child(Icon::new(icon).small())
        });
        segmented::group("agents-layout", "View", items).flex_shrink_0()
    }

    fn chips(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let filters = self.filters;
        let stage = filters.stage.map(|stage| {
            (
                "agents-clear-stage",
                Part::from(stage).label(),
                Filters {
                    stage: None,
                    ..filters
                },
            )
        });
        let pr = PRS
            .into_iter()
            .find(|(_, pr)| *pr == filters.pr)
            .map(|(label, _)| {
                (
                    "agents-clear-pr",
                    label,
                    Filters {
                        pr: PrFilter::Any,
                        ..filters
                    },
                )
            });
        let buttons = stage.into_iter().chain(pr).map(|(id, label, next)| {
            Button::new(id)
                .ghost()
                .xsmall()
                .pill(cx.theme())
                .bg(cx.theme().secondary)
                .touch_area(window)
                .label(label)
                .child(Icon::new(Lucide::X).xsmall())
                .on_click(cx.listener(move |this, _, _, cx| this.filter(next, cx)))
        });
        h_flex().flex_wrap().gap_1().children(buttons)
    }

    fn filter(&mut self, filters: Filters, cx: &mut Context<'_, Self>) {
        self.filters = filters;
        self.reset_scroll();
        cx.notify();
    }
}
