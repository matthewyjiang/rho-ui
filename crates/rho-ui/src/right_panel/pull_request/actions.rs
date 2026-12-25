//! What the Pull request surface does to a PR besides commenting: marks a
//! draft ready for review, turns an open PR back into a draft, and merges
//! it, a second click confirming, in a way its repository allows.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, DropdownButton},
    h_flex,
    menu::PopupMenuItem,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::{
    div, AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window,
};

use rho_ui_core::{
    ForgeActParams, ForgePullRequestAction, PullRequestActionKind, PullRequestCheckStatus,
    PullRequestDetail, PullRequestId, PullRequestMergeMethod, PullRequestMergeable,
    PullRequestRollup, PullRequestState, PullRequestSummary,
};

use super::{header::full_name, PrState, PullRequestSurface};
use crate::{
    design::{space, TOOL},
    updates::UpdateRho,
};

/// Where an action on the PR stands.
#[derive(Default)]
pub(super) enum Acting {
    #[default]
    Idle,
    /// This merge was asked for, of the heads then on screen; a second
    /// click does it.
    Confirming(ForgeActParams),
    /// Doing it, until the PR was read again after.
    Running(ForgePullRequestAction),
    /// It wasn't done, and why.
    Failed(SharedString),
}

/// `action` on the PR as `summary`, on screen, has it: what is pinned to
/// the heads the user saw is refused once one moved, in any repository.
pub(super) fn as_seen(
    summary: &PullRequestSummary,
    action: ForgePullRequestAction,
) -> ForgeActParams {
    ForgeActParams::new(summary.id.clone(), action).with_seen(summary.seen.clone())
}

/// A merge `method`'s way of the PR as `summary` has it.
fn merge_as_seen(summary: &PullRequestSummary, method: PullRequestMergeMethod) -> ForgeActParams {
    let head_oid = summary.head_oid.clone();
    as_seen(summary, ForgePullRequestAction::Merge { method, head_oid })
}

impl PullRequestSurface {
    /// Does `act` to its PR, the one on screen.
    pub(super) fn act(&mut self, act: ForgeActParams, window: &Window, cx: &mut Context<'_, Self>) {
        self.pr_mut(&act.pull_request).acting = Acting::Running(act.action.clone());
        self.act_on(act, window, cx, |pr, result, _, _| {
            pr.acting = match result {
                Ok(()) => Acting::Idle,
                Err(why) => Acting::Failed(why),
            };
        });
    }

    /// Does `act` to its PR, the one on screen, [following](Self::follow)
    /// it; `land` puts its result in what is under way on that PR.
    pub(super) fn act_on(
        &self,
        act: ForgeActParams,
        window: &Window,
        cx: &mut Context<'_, Self>,
        land: impl FnOnce(&mut PrState, Result<(), SharedString>, &mut Window, &mut App) + 'static,
    ) {
        let id = act.pull_request.clone();
        let failed = failed(&act.action, &id);
        let done = self.prs.update(cx, |prs, cx| prs.act(act, cx));
        let of = id.clone();
        let land =
            move |this: &mut Self, result, window: &mut Window, cx: &mut Context<'_, Self>| {
                land(this.pr_mut(&of), result, window, cx);
            };
        Self::follow(id, failed, done, land, window, cx);
        cx.notify();
    }

    /// Asks to confirm a merge `method`'s way of the head of the PR on
    /// screen as last read whole, whose checks show: the merge is of that
    /// commit only, and of the heads then in any other repositories.
    fn confirm_merge(&mut self, method: PullRequestMergeMethod, cx: &mut Context<'_, Self>) {
        let Some(detail) = self.shown_detail(cx) else {
            return;
        };
        let act = merge_as_seen(&detail.summary, method);
        let pr = self.pr_mut(&act.pull_request);
        pr.acting = Acting::Confirming(act);
        cx.notify();
    }

    /// The PR's actions, of those its forge can do, while it is open or a
    /// draft: none once it merged or closed. They are off while one runs.
    /// A machine whose rho is too old to act says so in their place.
    pub(super) fn actions(
        &self,
        detail: &PullRequestDetail,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let machine = &self.at().machine;
        if let Some(why) = self.prs.read(cx).too_old_to_act(machine, cx) {
            let color = cx.theme().muted_foreground;
            return Some(
                v_flex()
                    .items_start()
                    .gap(space::SIBLING)
                    .child(note("pull-request-actions-outdated", why, color))
                    .child(UpdateRho::new("pull-request-actions", machine))
                    .into_any_element(),
            );
        }
        let can = |action| detail.actions.contains(&action);
        let acting = &self.pr()?.acting;
        let running = match acting {
            Acting::Running(action) => Some(action),
            Acting::Idle | Acting::Confirming(_) | Acting::Failed(_) => None,
        };
        let off = running.is_some();
        let merge = can(PullRequestActionKind::Merge);
        let draft = can(PullRequestActionKind::Draft);
        let buttons = match (detail.summary.state, acting) {
            (PullRequestState::Draft, _) if can(PullRequestActionKind::Ready) => h_flex().child(
                Button::new("pull-request-ready")
                    .with_size(TOOL)
                    .primary()
                    .label("Ready for review")
                    .loading(running == Some(&ForgePullRequestAction::Ready))
                    .disabled(off)
                    .on_click(cx.listener({
                        let ready = as_seen(&detail.summary, ForgePullRequestAction::Ready);
                        move |this, _, window, cx| this.act(ready.clone(), window, cx)
                    })),
            ),
            // One asked of a head since moved is asked again.
            (
                PullRequestState::Open,
                Acting::Confirming(
                    act @ ForgeActParams {
                        action: ForgePullRequestAction::Merge { method, .. },
                        ..
                    },
                ),
            ) if merge && *act == merge_as_seen(&detail.summary, *method) => {
                confirm(*method, act, detail, cx)
            }
            (PullRequestState::Open, _) if merge || draft => h_flex()
                .flex_wrap()
                .gap(space::SIBLING)
                .children(merge.then(|| merge_button(detail, running, cx)).flatten())
                .children(draft.then(|| {
                    Button::new("pull-request-draft")
                        .with_size(TOOL)
                        .ghost()
                        .label("Convert to draft")
                        .loading(running == Some(&ForgePullRequestAction::Draft))
                        .disabled(off)
                        .on_click(cx.listener({
                            let draft = as_seen(&detail.summary, ForgePullRequestAction::Draft);
                            move |this, _, window, cx| this.act(draft.clone(), window, cx)
                        }))
                })),
            // Merged, closed, or a state a newer rho sends: nothing to do.
            _ => return None,
        };
        let theme = cx.theme();
        let conflicts = merge
            && detail.mergeable == PullRequestMergeable::Conflicting
            && detail.summary.state == PullRequestState::Open;
        // Why merging is off now, under what the last action failed for,
        // which may be long past.
        let off = conflicts.then(|| format!("It conflicts with {}.", base_name(detail)).into());
        let failed = match acting {
            Acting::Failed(why) => Some(why.clone()),
            Acting::Idle | Acting::Confirming(_) | Acting::Running(_) => None,
        };
        Some(
            v_flex()
                .gap(space::SIBLING)
                .child(buttons)
                .children(failed.map(|why| note("pull-request-action-failed", why, theme.danger)))
                .children(
                    off.map(|why| note("pull-request-action-off", why, theme.muted_foreground)),
                )
                .into_any_element(),
        )
    }
}

/// A line of `text` in the actions' place or under them.
fn note(id: &'static str, text: SharedString, color: Hsla) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .text_xs()
        .text_color(color)
        .child(text)
        .into_any_element()
}

/// What a failed `action` on PR `id` is called where the PR isn't on
/// screen.
fn failed(action: &ForgePullRequestAction, id: &PullRequestId) -> String {
    let id = full_name(id);
    match action {
        ForgePullRequestAction::Comment { .. } => format!("Couldn't comment on {id}"),
        ForgePullRequestAction::Merge { .. } => format!("Couldn't merge {id}"),
        ForgePullRequestAction::Ready => format!("Couldn't mark {id} ready for review"),
        ForgePullRequestAction::Draft => format!("Couldn't convert {id} to a draft"),
        _ => format!("Couldn't change {id}"),
    }
}

/// Merge, in the viewer's default way, with the repository's other
/// ways in its menu; each asks to confirm. While a merge is `running`,
/// it is that way's, loading. Off as the other actions are, by what is
/// `running`, and while the PR conflicts. Methods a newer rho sends aren't
/// offered.
fn merge_button(
    detail: &PullRequestDetail,
    running: Option<&ForgePullRequestAction>,
    cx: &Context<'_, PullRequestSurface>,
) -> Option<AnyElement> {
    let merging = match running {
        Some(ForgePullRequestAction::Merge { method, .. }) => Some(*method),
        _ => None,
    };
    let mut methods: Vec<(PullRequestMergeMethod, MergeWords)> = detail
        .merge_methods
        .iter()
        .filter_map(|&method| Some((method, merge_words(method)?)))
        .collect();
    methods.sort_by_key(|&(method, _)| Some(method) != merging);
    let ((first, first_words), others) = methods.split_first()?;
    let first = *first;
    let disabled = running.is_some() || detail.mergeable == PullRequestMergeable::Conflicting;
    let button = Button::new("pull-request-merge")
        .with_size(TOOL)
        .primary()
        .label(first_words.label)
        .loading(merging.is_some())
        .disabled(disabled)
        .on_click(cx.listener(move |this, _, _, cx| this.confirm_merge(first, cx)));
    if others.is_empty() {
        return Some(button.into_any_element());
    }
    let view = cx.weak_entity();
    let others = others.to_vec();
    let menu = DropdownButton::new("pull-request-merge-ways")
        .with_size(TOOL)
        .primary()
        .button(button)
        .menu_accessibility_label("Other ways to merge")
        .disabled(disabled)
        .dropdown_menu(move |mut menu, _, _| {
            for &(method, words) in &others {
                let view = view.clone();
                menu = menu.item(PopupMenuItem::new(words.label).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.confirm_merge(method, cx));
                }));
            }
            menu
        });
    Some(menu.into_any_element())
}

/// What a merge method is called: its button's label, and what its
/// confirmation asks to do.
#[derive(Clone, Copy, Debug)]
struct MergeWords {
    label: &'static str,
    verb: &'static str,
}

/// `method`'s words; none for a method a newer rho sends, which isn't
/// offered.
fn merge_words(method: PullRequestMergeMethod) -> Option<MergeWords> {
    let (label, verb) = match method {
        PullRequestMergeMethod::Merge => ("Merge", "Merge"),
        PullRequestMergeMethod::Squash => ("Squash and merge", "Squash"),
        PullRequestMergeMethod::Rebase => ("Rebase and merge", "Rebase"),
        _ => return None,
    };
    Some(MergeWords { label, verb })
}

/// Which checks merging the PR as last read would go over, as the
/// confirmation says it: " with 1 failed and 2 running checks", or
/// nothing. One that waits to start counts as running. rho reads only
/// some of a long list, so unless all passed the rest count as unread.
fn goes_over(detail: &PullRequestDetail) -> String {
    use PullRequestCheckStatus::{Cancelled, Failed, Pending, Running};
    let checks = &detail.checks;
    let total = usize::try_from(detail.checks_total).unwrap_or(usize::MAX);
    let unread = match detail.summary.rollup {
        PullRequestRollup::Passing => 0,
        _ => total.saturating_sub(checks.len()),
    };
    let count = |test: fn(PullRequestCheckStatus) -> bool| {
        checks.iter().filter(|check| test(check.status)).count()
    };
    let counts = [
        (count(|status| status == Failed), "failed"),
        (count(|status| status == Cancelled), "cancelled"),
        (
            count(|status| matches!(status, Running | Pending)),
            "running",
        ),
        (unread, "unread"),
    ];
    let said: Vec<(usize, String)> = counts
        .into_iter()
        .filter(|&(count, _)| count > 0)
        .map(|(count, word)| (count, format!("{count} {word}")))
        .collect();
    let Some(((last, last_words), before)) = said.split_last() else {
        return match detail.summary.rollup {
            PullRequestRollup::Unknown => " with unknown checks".to_owned(),
            _ => String::new(),
        };
    };
    let noun = if *last == 1 { "check" } else { "checks" };
    let before: Vec<&str> = before.iter().map(|(_, words)| words.as_str()).collect();
    if before.is_empty() {
        format!(" with {last_words} {noun}")
    } else {
        format!(" with {} and {last_words} {noun}", before.join(", "))
    }
}

/// The branch a merge goes into, in words where the forge left it out.
fn base_name(detail: &PullRequestDetail) -> &str {
    if detail.base.is_empty() {
        "its base branch"
    } else {
        &detail.base
    }
}

/// Asks to confirm `merge`, `method`'s way, and says which checks it would
/// go over.
fn confirm(
    method: PullRequestMergeMethod,
    merge: &ForgeActParams,
    detail: &PullRequestDetail,
    cx: &Context<'_, PullRequestSurface>,
) -> gpui_kit::Div {
    let verb = merge_words(method).map_or("Merge", |words| words.verb);
    let over = goes_over(detail);
    h_flex()
        .gap(space::SIBLING)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .child(format!("{verb} into {}{over}?", base_name(detail))),
        )
        .child(
            Button::new("pull-request-merge-confirm")
                .with_size(TOOL)
                .primary()
                .label("Confirm")
                .on_click(cx.listener({
                    let merge = merge.clone();
                    move |this, _, window, cx| this.act(merge.clone(), window, cx)
                })),
        )
        .child(
            Button::new("pull-request-merge-cancel")
                .with_size(TOOL)
                .ghost()
                .label("Cancel")
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(id) = this.shown_pr(cx) {
                        this.pr_mut(&id).acting = Acting::Idle;
                    }
                    cx.notify();
                })),
        )
}

#[cfg(test)]
mod tests {
    use rho_ui_core::PullRequestCheck;

    use super::*;

    /// A merge's confirmation counts the checks that failed, were
    /// cancelled or haven't ended, and those past the ones read unless all
    /// passed. It says nothing of the rest.
    #[test]
    fn a_merge_says_which_checks_it_goes_over() {
        use PullRequestCheckStatus::{
            Cancelled, Failed, Neutral, Passed, Pending, Running, Skipped,
        };
        use PullRequestRollup::{Failing, Passing};
        let cases: [(&[PullRequestCheckStatus], u32, PullRequestRollup, &str); 9] = [
            (&[], 0, PullRequestRollup::None, ""),
            (&[], 0, PullRequestRollup::Unknown, " with unknown checks"),
            (&[Passed, Neutral, Skipped], 0, Passing, ""),
            (&[Failed, Passed], 0, Failing, " with 1 failed check"),
            (
                &[Running, Pending],
                0,
                PullRequestRollup::Pending,
                " with 2 running checks",
            ),
            (
                &[Failed, Failed, Running],
                0,
                Failing,
                " with 2 failed and 1 running check",
            ),
            (
                &[Failed, Running, Pending, Cancelled],
                0,
                Failing,
                " with 1 failed, 1 cancelled and 2 running checks",
            ),
            (&[Passed], 30, Passing, ""),
            (&[Passed], 30, Failing, " with 30 unread checks"),
        ];
        for (statuses, unread, rollup, want) in cases {
            let summary = PullRequestSummary::new(
                PullRequestId::new("github.com", "acme", "widgets", 12),
                "",
                "",
                PullRequestState::Open,
                rollup,
                "",
                "",
            );
            let mut detail = PullRequestDetail::new(summary, 0);
            detail.checks = statuses
                .iter()
                .map(|&status| PullRequestCheck::new("ci", None, status, None, None))
                .collect();
            detail.checks_total = u32::try_from(statuses.len()).expect("a few") + unread;
            assert_eq!(goes_over(&detail), want, "{statuses:?} and {unread} unread");
        }
    }
}
