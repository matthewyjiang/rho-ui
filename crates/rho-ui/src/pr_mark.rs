//! A session's pull request in one line, on its sidebar row and in its
//! title bar: its state's icon and its number, a dot for how its checks
//! stand, and how many more the session links.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    button::Button, h_flex, separator::Separator, ColorName, Icon, Sizable as _, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{div, Div, ElementId, Hsla, ParentElement as _, Styled as _};
use rho_ui_core::{PullRequestRollup, PullRequestState, PullRequestSummary};

use crate::design::{pill, Pill as _};
use crate::pull_requests::Mark;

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

/// How a PR's checks stand, where one line marks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Checks {
    Running,
    Passing,
    Failing,
    /// The forge couldn't tell, or a value a newer rho sends.
    Unknown,
}

impl Checks {
    /// `pr`'s, while they say something: a merged or closed PR's are
    /// history, and one with no checks has none to show.
    fn of(pr: &PullRequestSummary) -> Option<Self> {
        if !matches!(pr.state, PullRequestState::Open | PullRequestState::Draft) {
            return None;
        }
        match pr.rollup {
            PullRequestRollup::Pending => Some(Self::Running),
            PullRequestRollup::Passing => Some(Self::Passing),
            PullRequestRollup::Failing => Some(Self::Failing),
            PullRequestRollup::None => None,
            _ => Some(Self::Unknown),
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Running => "checks running",
            Self::Passing => "checks passing",
            Self::Failing => "checks failing",
            Self::Unknown => "checks unknown",
        }
    }

    /// Its dot: a ring while they run or are unknown, filled once they end, green or
    /// red. A dot and no icon, as a check or a cross beside a number reads
    /// as done or as remove, and it stays apart from the state's icon.
    fn dot(self, theme: &Theme) -> Div {
        let dot = div().flex_shrink_0().size_1p5().rounded_full();
        match self {
            Self::Running => dot.border_1().border_color(theme.warning),
            Self::Passing => dot.bg(theme.success),
            Self::Failing => dot.bg(theme.danger),
            Self::Unknown => dot.border_1().border_color(theme.muted_foreground),
        }
    }
}

/// What [`pr_mark`] shows of `mark`, in words: "#12, checks failing, 1
/// more".
pub(crate) fn mark_label(mark: &Mark<'_>) -> String {
    let checks = Checks::of(mark.pr).map_or_default(|checks| format!(", {}", checks.words()));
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
        .children(Checks::of(mark.pr).map(|checks| checks.dot(theme)))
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
    theme: &Theme,
) -> Button {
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
        .outline()
        .xsmall()
        .pill(theme)
        .accessibility_label(label)
        .tooltip(format!("{state}: {}", mark.pr.title))
        .child(line)
}
