//! Pull request state, number and checks for session rows and child cards.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, ColorName, Icon, Sizable as _, Theme};
use gpui_kit::{div, Div, Hsla, ParentElement as _, Styled as _};
use rho_ui_core::{
    session_list::{Check, Note},
    PullRequestState, PullRequestSummary,
};

use crate::design::pill;

/// How a PR's state reads, on the Pull request surface and in its mark:
/// its word, icon and color.
pub(crate) fn state_look(state: PullRequestState) -> (&'static str, Lucide, ColorName) {
    match state {
        PullRequestState::Open => ("Open", Lucide::GitPullRequest, ColorName::Green),
        PullRequestState::Draft => ("Draft", Lucide::GitPullRequestDraft, ColorName::Gray),
        PullRequestState::Merged => ("Merged", Lucide::GitMerge, ColorName::Purple),
        PullRequestState::Closed => ("Closed", Lucide::GitPullRequestClosed, ColorName::Red),
        // A state a newer rho sends.
        _ => ("Unknown", Lucide::CircleQuestionMark, ColorName::Gray),
    }
}

/// How `note` reads, in a session's row in the Agents tab and in a PR's row
/// on the Pull request surface: its words, icon and color.
pub(crate) fn note_shown(note: Note, theme: &Theme) -> (&'static str, Lucide, Hsla) {
    let muted = theme.muted_foreground;
    match note {
        Note::Checks(Check::Failing) => ("CI failing", Lucide::CircleX, theme.danger),
        Note::Checks(Check::Running) => ("CI running", Lucide::CircleDashed, muted),
        Note::Checks(Check::Passed) => ("CI passed", Lucide::CircleCheck, theme.success),
        Note::Checks(Check::Unknown) => ("CI unknown", Lucide::CircleQuestionMark, muted),
        Note::Conflicts => ("Conflicts", Lucide::TriangleAlert, theme.warning),
        Note::Ready => ("Ready to merge", Lucide::GitMerge, theme.success),
    }
}

/// The dot of checks that stand so: a ring while they run or are unknown,
/// filled once they end, green or red. A dot and no icon, as a check or a
/// cross beside a number reads as done or as remove, and it stays apart from
/// the state's icon.
pub(crate) fn dot(check: Check, theme: &Theme) -> Div {
    let dot = div().flex_shrink_0().size_1p5().rounded_full();
    match check {
        Check::Running => dot.border_1().border_color(theme.warning),
        Check::Passed => dot.bg(theme.success),
        Check::Failing => dot.bg(theme.danger),
        Check::Unknown => dot.border_1().border_color(theme.muted_foreground),
    }
}

/// What [`pr_mark`] shows of `mark`, in words: "#12, checks failing".
pub(crate) fn mark_label(mark: &PullRequestSummary) -> String {
    let checks = Check::of(mark).map_or_default(|check| format!(", {}", check.words()));
    format!("#{}{checks}", mark.id.number)
}

/// `mark`'s PR's state as an icon, colored as the surface's tag colors
/// its text: where a line has no room for more, as a child's row.
pub(crate) fn state_icon(mark: &PullRequestSummary, theme: &Theme) -> Icon {
    let (_, icon, color) = state_shown(mark.state, theme);
    Icon::new(icon).with_size(pill::ICON).text_color(color)
}

/// [`state_look`], its color as text on `theme` shows it.
pub(crate) fn state_shown(state: PullRequestState, theme: &Theme) -> (&'static str, Lucide, Hsla) {
    let (word, icon, color) = state_look(state);
    (
        word,
        icon,
        color.scale(if theme.is_dark() { 300 } else { 600 }),
    )
}

/// `mark` in a line: its PR's state as an icon, its number, a dot for its
/// checks while it is open.
pub(crate) fn pr_mark(mark: &PullRequestSummary, theme: &Theme) -> Div {
    h_flex()
        .gap(pill::GAP)
        .child(
            h_flex()
                .gap_0p5()
                .child(state_icon(mark, theme))
                .child(format!("#{}", mark.id.number)),
        )
        .children(Check::of(mark).map(|check| dot(check, theme)))
}
