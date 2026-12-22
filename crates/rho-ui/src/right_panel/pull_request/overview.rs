//! The session's PRs, from the same snapshots as its sidebar mark. Only
//! opening one asks for detail.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    Icon, IconName, Selectable as _,
};
use gpui_kit::{Anchor, Focusable as _, WeakEntity};
use rho_ui_core::{PullRequestLinkOrigin, PullRequestState};

use super::*;
use crate::{design::CHROME, pr_mark::state_shown, pull_requests::Choice, session_list::Status};

pub(super) struct Overview {
    search: Entity<InputState>,
    _events: Subscription,
    filters: Filters,
    board: bool,
    page: PageScroll,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Filters {
    work: Option<Work>,
    status: Option<StatusGroup>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    NeedsYou,
    InProgress,
    Finished,
}

impl Work {
    fn of(status: Option<Status>) -> Self {
        match status {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Self::NeedsYou,
            None | Some(Status::Done | Status::Ended(_)) => Self::Finished,
            Some(
                Status::Working(_)
                | Status::Watching
                | Status::Failed
                | Status::Queued(_)
                | Status::Asking
                | Status::Background,
            ) => Self::InProgress,
        }
    }
}

type StatusGroup = Option<PullRequestState>;
const GROUPS: [StatusGroup; 5] = [
    Some(PullRequestState::Open),
    Some(PullRequestState::Draft),
    Some(PullRequestState::Merged),
    Some(PullRequestState::Closed),
    None,
];

fn look(status: StatusGroup, cx: &App) -> (&'static str, Lucide, gpui_kit::Hsla) {
    status.map_or(
        (
            "Unknown",
            Lucide::CircleQuestionMark,
            cx.theme().muted_foreground,
        ),
        |state| state_shown(state, cx.theme()),
    )
}

impl Filters {
    fn menu(
        self,
        mut menu: PopupMenu,
        view: &WeakEntity<PullRequestSurface>,
        work: Option<Work>,
        cx: &App,
    ) -> PopupMenu {
        let choice = |label: &'static str, next: Self| {
            let view = view.clone();
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    if let Some(overview) = &mut this.overview {
                        overview.filters = next;
                        cx.notify();
                    }
                });
            })
        };
        if work.is_some() || self.work.is_some() {
            menu = menu.label("Working status");
            for (label, stage) in [
                ("Needs you", Work::NeedsYou),
                ("In progress", Work::InProgress),
                ("Finished", Work::Finished),
            ] {
                let checked = self.work == Some(stage);
                menu = menu.item(
                    choice(
                        label,
                        Self {
                            work: (!checked).then_some(stage),
                            ..self
                        },
                    )
                    .checked(checked),
                );
            }
            menu = menu.separator();
        }
        menu = menu.label("Pull request");
        for status in GROUPS {
            let checked = self.status == Some(status);
            menu = menu.item(
                choice(
                    look(status, cx).0,
                    Self {
                        status: (!checked).then_some(status),
                        ..self
                    },
                )
                .checked(checked),
            );
        }
        menu.separator()
            .item(choice("Clear filters", Self::default()).disabled(self == Self::default()))
    }
}

impl Overview {
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.search.focus_handle(cx), cx);
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, PullRequestSurface>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a linked PR"));
        let events = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            search,
            _events: events,
            filters: Filters::default(),
            board: false,
            page: PageScroll::new(cx.entity_id(), cx),
        }
    }

    fn controls(
        &self,
        work: Option<Work>,
        cx: &Context<'_, PullRequestSurface>,
    ) -> impl IntoElement {
        let filters = self.filters;
        let view = cx.weak_entity();
        let active = filters != Filters::default();
        let label = if active {
            "Filter pull requests (active)"
        } else {
            "Filter pull requests"
        };
        let (icon, switch) = if self.board {
            (Lucide::LayoutList, "Switch to list view")
        } else {
            (Lucide::Columns2, "Switch to board view")
        };
        h_flex()
            .px_3()
            .py_2()
            .gap_1()
            .flex_shrink_0()
            .child(
                div()
                    .id("pr-search")
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .mr_1()
                    .child(
                        Input::new(&self.search)
                            .aria_label("Find a linked PR")
                            .small()
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true),
                    ),
            )
            .child(
                Button::new("pr-filter")
                    .ghost()
                    .with_size(CHROME)
                    .icon(Lucide::ListFilter)
                    .selected(active)
                    .accessibility_label(label)
                    .tooltip(label)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                        filters.menu(menu, &view, work, cx)
                    }),
            )
            .child(
                Button::new("pr-layout")
                    .ghost()
                    .with_size(CHROME)
                    .icon(icon)
                    .accessibility_label(switch)
                    .tooltip(switch)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(overview) = &mut this.overview {
                            overview.board = !overview.board;
                            cx.notify();
                        }
                    })),
            )
    }
}

impl PullRequestSurface {
    pub(super) fn overview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let overview = self
            .overview
            .get_or_insert_with(|| Overview::new(window, cx));
        let top = overview.page.back_to_top(window, cx);
        let prs = self.prs.read(cx);
        let reading = prs.reading(&Shown {
            session: self.session.clone(),
            which: Which::Branch,
        });
        let choices = prs.choices(&self.session);
        let work = self
            .sidebar
            .read(cx)
            .list()
            .row(&self.session)
            .map(|row| Work::of(row.status()));
        let work = work.filter(|_| choices.iter().any(agent_link));
        let query = overview.search.read(cx).value().trim().to_lowercase();
        let rows: Vec<_> = choices
            .iter()
            .filter(|pr| {
                overview
                    .filters
                    .work
                    .is_none_or(|stage| agent_link(pr) && work == Some(stage))
                    && overview
                        .filters
                        .status
                        .is_none_or(|status| group(pr) == status)
                    && (query.is_empty()
                        || format!("{}/{} {}", pr.id.host, pr.id, title(pr))
                            .to_lowercase()
                            .contains(&query))
            })
            .collect();
        let content = if rows.is_empty() {
            empty(&choices, &reading, cx)
        } else {
            let list = if overview.board {
                board(&rows, cx)
            } else {
                v_flex()
                    .px_2()
                    .children(rows.iter().map(|pr| card(pr, cx)))
                    .into_any_element()
            };
            overview
                .page
                .page(div().id("pr-results").test_support().child(list), top)
                .into_any_element()
        };
        v_flex()
            .id("pr-overview")
            .test_support()
            .size_full()
            .child(overview.controls(work, cx))
            .children(self.link_form(cx))
            .when_some(reading.trouble, |this, why| {
                this.child(Alert::warning("trouble", why).small())
            })
            .child(content)
            .when(reading.seen.asks(), |this| {
                this.child(
                    h_flex()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .justify_between()
                        .child(link_button(cx))
                        .child(
                            Button::new("pr-reload")
                                .ghost()
                                .with_size(CHROME)
                                .icon(IconName::RotateCw)
                                .accessibility_label("Refresh pull requests")
                                .tooltip("Refresh pull requests")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.prs.update(cx, |prs, cx| {
                                        prs.list_now(&this.session.machine, cx);
                                    });
                                })),
                        ),
                )
            })
            .into_any_element()
    }
}

fn agent_link(pr: &Choice<'_>) -> bool {
    pr.link
        .is_some_and(|link| link.watched || link.origin == PullRequestLinkOrigin::Agent)
}

fn group(pr: &Choice<'_>) -> StatusGroup {
    pr.summary
        .map(|pr| pr.state)
        .filter(|state| GROUPS.contains(&Some(*state)))
}

fn title<'a>(pr: &Choice<'a>) -> &'a str {
    match pr.summary {
        Some(summary) => &summary.title,
        None if pr.link.is_some_and(|link| link.trouble.is_some()) => "Summary unavailable",
        None => "Loading summary…",
    }
}

fn card(pr: &Choice<'_>, cx: &Context<'_, PullRequestSurface>) -> Button {
    let id = pr.id.clone();
    let (state, icon, color) = look(group(pr), cx);
    let repo = if id.host.eq_ignore_ascii_case("github.com") {
        id.to_string()
    } else {
        format!("{}/{id}", id.host)
    };
    let title = title(pr);
    let label = format!("{repo}  {title} · {state}");
    Button::new(SharedString::from(format!("pr-{}/{id}", id.host)))
        .ghost()
        .h_auto()
        .w_full()
        .px_2()
        .py_2()
        .rounded(cx.theme().radius)
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(div().text_sm().truncate().child(title.to_owned()))
                .child(
                    h_flex()
                        .gap_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(icon).small().text_color(color).flex_shrink_0())
                        .child(div().min_w_0().truncate().child(repo))
                        .when(
                            pr.link.is_some_and(|link| link.trouble.is_some())
                                && pr.summary.is_some(),
                            |this| this.child("· Stale"),
                        ),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.pick(&id, cx)))
}

fn board(rows: &[&Choice<'_>], cx: &Context<'_, PullRequestSurface>) -> AnyElement {
    let lanes = GROUPS.into_iter().filter_map(|status| {
        let cards: Vec<_> = rows
            .iter()
            .filter(|pr| group(pr) == status)
            .map(|pr| card(pr, cx).bg(cx.theme().background))
            .collect();
        if cards.is_empty() {
            return None;
        }
        let (label, ..) = look(status, cx);
        Some(
            v_flex()
                .min_w_0()
                .flex_grow(1.)
                .flex_basis(rems(12.))
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .p_2()
                .gap_2()
                .child(
                    h_flex()
                        .px_1()
                        .gap_2()
                        .text_xs()
                        .child(label)
                        .child(quiet(cards.len().to_string(), cx)),
                )
                .children(cards),
        )
    });
    h_flex()
        .id("pr-board")
        .test_support()
        .flex_wrap()
        .items_stretch()
        .px_3()
        .pb_3()
        .gap_3()
        .children(lanes)
        .into_any_element()
}

fn empty(
    choices: &[Choice<'_>],
    reading: &crate::pull_requests::Reading<'_>,
    cx: &App,
) -> AnyElement {
    let (id, text): (_, SharedString) = if choices.is_empty() {
        match &reading.seen {
            Seen::Disconnected(why) | Seen::Unserved(why) => ("pull-request-unserved", why.clone()),
            _ if reading.trouble.is_some() => {
                ("pr-unavailable", "Pull requests unavailable".into())
            }
            Seen::Looking => ("pr-looking", "Looking for a pull request…".into()),
            Seen::Pr(_) | Seen::Nothing(_) => ("pr-empty", "No linked pull requests".into()),
        }
    } else {
        ("pr-no-match", "No matching pull requests".into())
    };
    v_flex()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .flex_1()
        .justify_center()
        .items_center()
        .gap_2()
        .px_3()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(Lucide::GitPullRequest).large())
        .child(text)
        .into_any_element()
}
