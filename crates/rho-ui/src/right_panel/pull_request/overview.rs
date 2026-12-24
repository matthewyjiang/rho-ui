//! The session's PRs, from the same snapshots as its sidebar mark. Only
//! opening one asks for detail. The list keeps merged and closed PRs in a
//! fold under the open ones.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    Icon, IconName, Selectable as _,
};
use gpui_kit::{Anchor, Focusable as _, WeakEntity};
use rho_ui_core::{PullRequestLinkOrigin, PullRequestRollup, PullRequestState, PullRequestTrouble};

use super::{header::full_name, *};
use crate::{
    design::{CHROME, TOOL},
    fold::Folding,
    machines::MachineId,
    pr_mark::state_shown,
    pull_requests::Choice,
    session_list::{Row, Status},
    work::Disclosure,
};

pub(super) struct Overview {
    search: Entity<InputState>,
    _events: Subscription,
    filters: Filters,
    board: bool,
    /// Whether the list shows its merged and closed PRs. It lives as long
    /// as its tab, as the Agents surface's finished part does.
    done: Disclosure,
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
    fn of(row: &Row) -> Self {
        match row.status() {
            Some(Status::NeedsYou(_) | Status::CantRestore) => Self::NeedsYou,
            // Done for the user to read, and its pull request goes on.
            Some(Status::Done) if row.watching => Self::InProgress,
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
            done: Disclosure::Folded,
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
            .map(Work::of);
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
            empty(&choices, &reading, &self.session.machine, cx)
        } else {
            // A filter or a search shows its matches whole, as the board
            // does: what it found doesn't hide in the fold.
            let whole = overview.filters != Filters::default() || !query.is_empty();
            let list = if overview.board {
                board(&rows, &self.under_way, cx)
            } else if whole {
                v_flex()
                    .px_2()
                    .children(rows.iter().map(|pr| card(pr, &self.under_way, cx)))
                    .into_any_element()
            } else {
                let (open, done) = split_done(rows);
                let done: Vec<_> = done
                    .iter()
                    .map(|pr| card(pr, &self.under_way, cx))
                    .collect();
                v_flex()
                    .px_2()
                    .children(open.iter().map(|pr| card(pr, &self.under_way, cx)))
                    .when(!done.is_empty(), |list| {
                        list.child(done_fold(done, overview.done, cx))
                    })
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
                        .child(link_button(cx)),
                )
            })
            .into_any_element()
    }

    /// Has the daemon read linked PR `id`, whose summary it couldn't, again.
    fn retry(&mut self, id: PullRequestId, window: &Window, cx: &mut Context<'_, Self>) {
        self.pr_mut(&id).retrying = true;
        let shown = Shown {
            session: self.session.clone(),
            which: Which::Linked(id.clone()),
        };
        let read = self.prs.update(cx, |prs, cx| prs.read_again(shown, cx));
        let failed = format!("Couldn't read {}", full_name(&id));
        let of = id.clone();
        let land = move |this: &mut Self, _, _: &mut Window, _: &mut Context<'_, Self>| {
            this.pr_mut(&of).retrying = false;
        };
        Self::follow(id, failed, read, land, window, cx);
        cx.notify();
    }
}

fn agent_link(pr: &Choice<'_>) -> bool {
    pr.link
        .is_some_and(|link| link.watched || link.origin == PullRequestLinkOrigin::Agent)
}

/// Whether `pr` is done with: merged or closed.
fn is_done(pr: &Choice<'_>) -> bool {
    pr.summary.is_some_and(|summary| {
        matches!(
            summary.state,
            PullRequestState::Merged | PullRequestState::Closed
        )
    })
}

/// `rows` parted into those still open, in their order, and those merged
/// or closed, last updated first. One whose summary isn't read yet stays
/// with the open ones.
fn split_done<'a, 'b>(rows: Vec<&'b Choice<'a>>) -> (Vec<&'b Choice<'a>>, Vec<&'b Choice<'a>>) {
    let (mut done, open): (Vec<_>, Vec<_>) = rows.into_iter().partition(|pr| is_done(pr));
    // The forge's timestamps, which sort as text. Stable, so a tie keeps
    // the list's order.
    let updated = |pr: &Choice<'_>| pr.summary.map(|summary| summary.updated_at.clone());
    done.sort_by_key(|pr| std::cmp::Reverse(updated(pr)));
    (open, done)
}

/// "Done · 3": the list's merged and closed `rows`, folded under a button
/// that opens and folds them, as `shows` says.
fn done_fold(
    rows: Vec<Div>,
    shows: Disclosure,
    cx: &Context<'_, PullRequestSurface>,
) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    let open = shows.is_open();
    let label = format!("Done · {}", rows.len());
    v_flex()
        .pt_2()
        .child(
            h_flex().px_2().child(
                Button::new("pr-done")
                    .ghost()
                    .small()
                    // Its label over the rows' titles, past its padding.
                    .ml_neg_2()
                    .text_color(muted)
                    .label(label)
                    .child(
                        Icon::new(if open {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        })
                        .xsmall()
                        .opacity(0.7),
                    )
                    .aria_expanded(open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(overview) = &mut this.overview {
                            overview.done.toggle();
                            cx.notify();
                        }
                    })),
            ),
        )
        // Folded rows aren't drawn at all.
        .child(Folding::new("pr-done-rows", shows, move |_, _| {
            v_flex().children(rows).into_any_element()
        }))
}

fn group(pr: &Choice<'_>) -> StatusGroup {
    pr.summary
        .map(|pr| pr.state)
        .filter(|state| GROUPS.contains(&Some(*state)))
}

fn title<'a>(pr: &Choice<'a>) -> &'a str {
    match pr.summary {
        Some(summary) => &summary.title,
        None if pr.trouble.is_some() => "Summary unavailable",
        None => "Loading summary…",
    }
}

/// How an open PR's CI stands, in the Agents tab's words: a merged or
/// closed one's is history, and one with no checks has none.
fn ci(pr: &PullRequestSummary, cx: &App) -> Option<(&'static str, Lucide, gpui_kit::Hsla)> {
    let theme = cx.theme();
    if !matches!(pr.state, PullRequestState::Open | PullRequestState::Draft) {
        return None;
    }
    match pr.rollup {
        PullRequestRollup::Failing => Some(("CI failing", Lucide::CircleX, theme.danger)),
        PullRequestRollup::Pending => {
            Some(("CI running", Lucide::CircleDashed, theme.muted_foreground))
        }
        PullRequestRollup::Passing => Some(("CI passed", Lucide::CircleCheck, theme.success)),
        PullRequestRollup::None => None,
        // The forge couldn't tell, or a value a newer rho sends.
        _ => Some((
            "CI unknown",
            Lucide::CircleQuestionMark,
            theme.muted_foreground,
        )),
    }
}

/// Whether reading a link again may end `trouble`: not a pause, which ends
/// by itself, nor one a newer rho sends.
fn retry_helps(trouble: &PullRequestTrouble) -> bool {
    matches!(
        trouble,
        PullRequestTrouble::NotInstalled
            | PullRequestTrouble::NoForge { .. }
            | PullRequestTrouble::SignedOut { .. }
            | PullRequestTrouble::NotFound { .. }
            | PullRequestTrouble::Failed { .. }
    )
}

/// A PR's row, which opens it: its title, state, name and CI. One whose
/// summary couldn't be read says why, beside Retry where that may help.
fn card(
    pr: &Choice<'_>,
    under_way: &HashMap<PrKey, PrState>,
    cx: &Context<'_, PullRequestSurface>,
) -> Div {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let id = pr.id.clone();
    let (state, icon, color) = look(group(pr), cx);
    let repo = full_name(&id);
    let title = title(pr);
    let ci = pr.summary.and_then(|pr| ci(pr, cx));
    let mut label = format!("{repo}  {title} · {state}");
    if let Some((words, ..)) = ci {
        label.push_str(" · ");
        label.push_str(words);
    }
    if let Some(why) = &pr.trouble {
        label.push_str(" · ");
        label.push_str(why);
    }
    let unread = pr.trouble.clone().filter(|_| pr.summary.is_none());
    let retry = pr
        .link
        .filter(|_| unread.is_some())
        .and_then(|link| link.trouble.as_ref())
        .is_some_and(retry_helps)
        .then(|| {
            let id = id.clone();
            let retrying = under_way.get(&PrKey::of(&id)).is_some_and(|pr| pr.retrying);
            Button::new(SharedString::from(format!("pr-retry-{}/{id}", id.host)))
                .outline()
                .with_size(TOOL)
                .label("Retry")
                .loading(retrying)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.retry(id.clone(), window, cx)),
                )
        });
    let open = Button::new(SharedString::from(format!("pr-{}/{id}", id.host)))
        .ghost()
        .h_auto()
        .flex_1()
        .min_w_0()
        .px_2()
        .py_2()
        .rounded(theme.radius)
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
                        .text_color(muted)
                        .child(Icon::new(icon).small().text_color(color).flex_shrink_0())
                        .child(div().min_w_0().truncate().child(repo))
                        .when_some(ci, |this, (words, icon, color)| {
                            this.child("·").child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap_1()
                                    .text_color(color)
                                    .child(Icon::new(icon).xsmall())
                                    .child(words),
                            )
                        })
                        .when(pr.trouble.is_some() && pr.summary.is_some(), |this| {
                            this.child("· Stale")
                        }),
                )
                .when_some(unread, |this, why| {
                    this.child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .text_left()
                            .text_xs()
                            .text_color(muted)
                            .child(why),
                    )
                }),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.pick(&id, cx)));
    h_flex()
        .w_full()
        .gap(space::SIBLING)
        .rounded(theme.radius)
        .child(open)
        .children(retry.map(|retry| div().flex_shrink_0().pr_2().child(retry)))
}

fn board(
    rows: &[&Choice<'_>],
    under_way: &HashMap<PrKey, PrState>,
    cx: &Context<'_, PullRequestSurface>,
) -> AnyElement {
    let lanes = GROUPS.into_iter().filter_map(|status| {
        let cards: Vec<_> = rows
            .iter()
            .filter(|pr| group(pr) == status)
            .map(|pr| card(pr, under_way, cx).bg(cx.theme().background))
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
    machine: &MachineId,
    cx: &App,
) -> AnyElement {
    let update = (choices.is_empty() && matches!(reading.seen, Seen::Unserved(_)))
        .then(|| UpdateRho::new("pull-request", machine));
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
        .children(update)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use rho_ui_core::{PullRequestId, PullRequestRollup, PullRequestState, PullRequestSummary};

    use super::{split_done, Choice};

    /// Merged and closed PRs leave the open ones' order alone and fold
    /// last updated first; one with no summary yet stays open.
    #[test]
    fn done_prs_part_from_the_open_ones() {
        use PullRequestState::{Closed, Draft, Merged, Open};
        // Each case: the rows in the list's order, as (number, state and
        // when it was last updated, if its summary is read), then the
        // open ones' numbers and the done ones'.
        type Row = (u32, Option<(PullRequestState, &'static str)>);
        type Case = (&'static str, Vec<Row>, &'static [u32], &'static [u32]);
        let cases: [Case; 5] = [
            ("none", vec![], &[], &[]),
            (
                "all open",
                vec![(1, Some((Open, "a"))), (2, Some((Draft, "b"))), (3, None)],
                &[1, 2, 3],
                &[],
            ),
            (
                "all done",
                vec![(1, Some((Merged, "b"))), (2, Some((Closed, "c")))],
                &[],
                &[2, 1],
            ),
            (
                "mixed",
                vec![
                    (1, Some((Merged, "2026-11-02T00:00:00Z"))),
                    (2, Some((Open, "2026-11-01T00:00:00Z"))),
                    (3, Some((Closed, "2026-11-03T00:00:00Z"))),
                    (4, None),
                    (5, Some((Merged, "2026-11-01T00:00:00Z"))),
                ],
                &[2, 4],
                &[3, 1, 5],
            ),
            (
                "a tie keeps the list's order",
                vec![(1, Some((Closed, "a"))), (2, Some((Merged, "a")))],
                &[],
                &[1, 2],
            ),
        ];
        for (case, rows, open, done) in cases {
            let ids: Vec<_> = rows
                .iter()
                .map(|(number, _)| PullRequestId::new("github.com", "acme", "widgets", *number))
                .collect();
            let summaries: Vec<_> = rows
                .iter()
                .zip(&ids)
                .map(|((_, read), id)| {
                    read.map(|(state, updated)| {
                        PullRequestSummary::new(
                            id.clone(),
                            "",
                            "",
                            state,
                            PullRequestRollup::None,
                            "",
                            updated,
                        )
                    })
                })
                .collect();
            let choices: Vec<_> = ids
                .iter()
                .zip(&summaries)
                .map(|(id, summary)| Choice {
                    id,
                    summary: summary.as_ref(),
                    link: None,
                    trouble: None,
                })
                .collect();
            let (got_open, got_done) = split_done(choices.iter().collect());
            let numbers = |rows: Vec<&Choice<'_>>| -> Vec<u32> {
                rows.iter().map(|pr| pr.id.number).collect()
            };
            assert_eq!(numbers(got_open), open, "{case}: open");
            assert_eq!(numbers(got_done), done, "{case}: done");
        }
    }
}
