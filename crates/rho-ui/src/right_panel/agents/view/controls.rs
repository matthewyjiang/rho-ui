//! Filters and layout shared by leads and bots.

use gpui_kit::component::{
    button::ButtonVariants as _,
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
    Selectable as _,
};
use gpui_kit::Anchor;
use rho_ui_core::PullRequestState;

use super::*;
use crate::design::{Pill as _, Touch as _, CHROME};
use crate::menus::DropdownMenu as _;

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
    pub(super) fn toolbar(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        h_flex()
            .flex_shrink_0()
            .px_3()
            .pt_2()
            .gap_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(self.filters.active(), |left| {
                        left.child(self.chips(window, cx))
                    }),
            )
            .child(self.controls(window, cx))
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
        self.scroll.scroll_to_top();
        if self.board.is_some() {
            self.board = Some(board::Board::default());
        }
        cx.notify();
    }

    fn controls(&self, window: &Window, cx: &Context<'_, Self>) -> impl IntoElement {
        let filters = self.filters;
        let view = cx.weak_entity();
        let (icon, switch) = if self.board.is_some() {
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
            .gap_1()
            .child(
                Button::new("agents-filter")
                    .ghost()
                    .with_size(CHROME)
                    .touch_area(window)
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
                    .touch_area(window)
                    .icon(icon)
                    .accessibility_label(switch)
                    .tooltip(switch)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.board = this.board.is_none().then(board::Board::default);
                        this.scroll = InView::default();
                        cx.notify();
                    })),
            )
    }
}
