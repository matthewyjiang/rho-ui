//! A session's pull request in one line, on its sidebar row and in its
//! title bar: its state's icon and its number, a dot for how its checks
//! stand, and how many more the session links.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    separator::Separator,
    ActiveTheme as _, ColorName, Icon, Sizable as _, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{div, App, Div, ElementId, Hsla, ParentElement as _, Styled as _, Window};
use rho_ui_core::{
    session_list::{Check, Note},
    PullRequestState,
};

use crate::design::{pill, Pill as _, Touch as _};
use crate::pull_requests::Mark;
use crate::window_fit::Room;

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

/// What [`pr_mark`] shows of `mark`, in words: "#12, checks failing, 1
/// more".
pub(crate) fn mark_label(mark: &Mark<'_>) -> String {
    let checks = Check::of(mark.pr).map_or_default(|check| format!(", {}", check.words()));
    let more = match mark.more {
        0 => String::new(),
        more => format!(", {more} more"),
    };
    format!("#{}{checks}{more}", mark.pr.id.number)
}

/// `mark`'s PR's state as an icon, colored as the surface's tag colors
/// its text: where a line has no room for more, as a child's row.
pub(crate) fn state_icon(mark: &Mark<'_>, theme: &Theme) -> Icon {
    let (_, icon, color) = state_shown(mark.pr.state, theme);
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
/// checks while it is open, and "+2" when the session links two more.
pub(crate) fn pr_mark(mark: &Mark<'_>, theme: &Theme) -> Div {
    h_flex()
        .gap(pill::GAP)
        .child(
            h_flex()
                .gap_0p5()
                .child(state_icon(mark, theme))
                .child(format!("#{}", mark.pr.id.number)),
        )
        .children(Check::of(mark.pr).map(|check| dot(check, theme)))
        .when(mark.more > 0, |this| this.child(format!("+{}", mark.more)))
}

/// How a pill says the agent watches its PR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Watched {
    /// "| watched", as the Pull request surface says it.
    Words,
    /// An eye, as the Agents list marks it, where the title bar is short
    /// of room.
    Eye,
}

/// `mark` as the title bar's button `id`: [`pr_mark`] in a pill that says
/// "watched" as `watched` says while the agent watches the PR, with the
/// PR's state and title for a tooltip.
pub(crate) fn pr_pill(
    id: impl Into<ElementId>,
    mark: &Mark<'_>,
    watched: Watched,
    window: &Window,
    cx: &App,
) -> Button {
    let theme = cx.theme();
    let (state, ..) = state_look(mark.pr.state);
    let mut label = mark_label(mark);
    if mark.watched {
        label.push_str(", watched by the agent");
    }
    let muted = theme.muted_foreground;
    let line = pr_mark(mark, theme).when(mark.watched, |this| match watched {
        Watched::Words => this
            .child(Separator::vertical().h_3())
            .child(div().text_color(muted).child("watched")),
        Watched::Eye => this.child(Icon::new(Lucide::Eye).xsmall().text_color(muted)),
    });
    Button::new(id)
        .map(|button| match Room::of(window) {
            Room::Sides => button.outline(),
            // The frame of one a finger hits would fill the bar.
            Room::Page => button.ghost(),
        })
        .xsmall()
        .pill(theme)
        .touch_area(window)
        .accessibility_label(label)
        .tooltip(format!("{state}: {}", mark.pr.title))
        .child(line)
}
