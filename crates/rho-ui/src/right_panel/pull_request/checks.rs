//! What the Overview tab says of the PR's checks and of its threads on the
//! code: a row for each check that failed, or was cancelled if none did, and
//! a line for those that run, for the rest, and for the threads still open.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::{ObservedElement, TestSupportExt as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, relative, AnyElement, App, Context, Div, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
};

use rho_ui_core::{PullRequestCheck, PullRequestCheckStatus, PullRequestDetail};

use super::{conversation::is_open, header::web_url, line, quiet, Fold, PrTab, PullRequestSurface};
use crate::{design::space, pull_requests::site_name};

impl PullRequestSurface {
    /// The checks and open threads of the PR; `None` if it has neither.
    pub(super) fn facts(
        &self,
        detail: &PullRequestDetail,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        use PullRequestCheckStatus::{Cancelled, Failed, Pending, Running};
        // Each with its place among all, which names its row.
        let of =
            |test: &dyn Fn(PullRequestCheckStatus) -> bool| -> Vec<(usize, &PullRequestCheck)> {
                let checks = detail.checks.iter().enumerate();
                checks.filter(|(_, check)| test(check.status)).collect()
            };
        // With none failed, a cancelled one is what the forge calls failing.
        let has_failed = detail.checks.iter().any(|check| check.status == Failed);
        let blames = if has_failed { Failed } else { Cancelled };
        let failed = of(&|status| status == blames);
        let running = of(&|status| matches!(status, Running | Pending));
        let ended = of(&|status| status != blames && !matches!(status, Running | Pending));
        let more = u32::try_from(detail.checks.len())
            .ok()
            .and_then(|shown| detail.checks_total.checked_sub(shown))
            .filter(|&more| more > 0);
        let threads = detail.threads.iter().filter(|thread| is_open(thread));
        let threads = threads.count();
        if detail.checks.is_empty() && more.is_none() && threads == 0 {
            return None;
        }
        let facts = v_flex()
            .id("pull-request-facts")
            .children(failed.iter().map(|(ix, check)| check_row(*ix, check, cx)))
            .children(self.folded_checks(Fold::Running, &running, cx))
            .children(self.folded_checks(Fold::Ended, &ended, cx))
            .children(more.map(|more| {
                let site = site_name(&detail.summary.id.host);
                quiet(format!("{more} more on {site}"), cx)
            }))
            .when(threads > 0, |this| {
                this.child(
                    line(
                        "pull-request-open-threads",
                        Lucide::MessageSquare,
                        format!("{threads} open on the code"),
                        cx.theme().foreground,
                        Lucide::ChevronRight,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.turn_to_top(PrTab::Conversation, cx);
                        // The line that had it is gone.
                        this.page.focus(window, cx);
                    })),
                )
            });
        Some(facts.into_any_element())
    }

    /// `checks` as a line that counts them and opens to a row each.
    fn folded_checks(
        &self,
        fold: Fold,
        checks: &[(usize, &PullRequestCheck)],
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        if checks.is_empty() {
            return None;
        }
        let (id, icon) = if fold == Fold::Running {
            ("pull-request-running", Lucide::LoaderCircle)
        } else {
            ("pull-request-ended", Lucide::CircleCheck)
        };
        let is_open = self.is_open(&fold);
        let words = counts(checks.iter().map(|(_, check)| check.status));
        let muted = cx.theme().muted_foreground;
        let rows = checks.iter().filter(|_| is_open);
        Some(
            v_flex()
                .child(
                    line(id, icon, words, muted, self.chevron(&fold), cx)
                        .aria_expanded(is_open)
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(&fold, cx))),
                )
                .children(rows.map(|(ix, check)| check_row(*ix, check, cx)))
                .into_any_element(),
        )
    }
}

/// The icon and color of a check's status.
fn status_look(status: PullRequestCheckStatus, cx: &App) -> (Lucide, Hsla) {
    let theme = cx.theme();
    match status {
        PullRequestCheckStatus::Failed => (Lucide::CircleX, theme.danger),
        PullRequestCheckStatus::Running => (Lucide::LoaderCircle, theme.warning),
        PullRequestCheckStatus::Pending => (Lucide::Hourglass, theme.muted_foreground),
        PullRequestCheckStatus::Cancelled => (Lucide::CircleSlash, theme.muted_foreground),
        PullRequestCheckStatus::Passed => (Lucide::CircleCheck, theme.success),
        PullRequestCheckStatus::Neutral | PullRequestCheckStatus::Skipped => {
            (Lucide::CircleMinus, theme.muted_foreground)
        }
        // A status a newer rho sends.
        _ => (Lucide::CircleQuestionMark, theme.muted_foreground),
    }
}

/// A row in a list that a click acts on: its fill on hover reaches past
/// the list's edges, so what it starts with lines up with the heading.
fn row(id: impl Into<SharedString>, cx: &App) -> ObservedElement<Stateful<Div>> {
    let theme = cx.theme();
    h_flex()
        .id(id.into())
        .test_support()
        .h_7()
        .mx_neg_2()
        .px_2()
        .gap(space::SIBLING)
        .rounded(theme.radius)
}

/// One check: its status, name and workflow. A click opens its log.
fn check_row(
    ix: usize,
    check: &PullRequestCheck,
    cx: &Context<'_, PullRequestSurface>,
) -> impl IntoElement {
    let theme = cx.theme();
    let (icon, color) = status_look(check.status, cx);
    let url = check
        .url
        .as_deref()
        .and_then(web_url)
        .map(SharedString::from);
    row(format!("pull-request-check-{ix}"), cx)
        .text_sm()
        .when_some(url, |this, url| {
            this.cursor_pointer()
                .hover(|style| style.bg(theme.list_hover))
                .on_click(cx.listener(move |this, event, window, cx| {
                    this.links.open(&url, event, window, cx);
                }))
        })
        .child(Icon::new(icon).small().flex_shrink_0().text_color(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(check.name.clone()),
        )
        .when_some(check.workflow.clone(), |this, workflow| {
            this.child(
                div()
                    .flex_shrink_0()
                    .max_w(relative(0.4))
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(workflow),
            )
        })
}

/// How many of `statuses` there are of each, in their order, the daemon's:
/// "16 passed, 4 skipped".
fn counts(statuses: impl Iterator<Item = PullRequestCheckStatus>) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for status in statuses {
        let word = match status {
            PullRequestCheckStatus::Failed => "failed",
            PullRequestCheckStatus::Running => "running",
            PullRequestCheckStatus::Pending => "waiting",
            PullRequestCheckStatus::Cancelled => "cancelled",
            PullRequestCheckStatus::Passed => "passed",
            PullRequestCheckStatus::Neutral => "neutral",
            PullRequestCheckStatus::Skipped => "skipped",
            _ => "unknown",
        };
        match counts.iter_mut().find(|(known, _)| *known == word) {
            Some((_, count)) => *count += 1,
            None => counts.push((word, 1)),
        }
    }
    let words = counts.iter().map(|(word, count)| format!("{count} {word}"));
    words.collect::<Vec<_>>().join(", ")
}
