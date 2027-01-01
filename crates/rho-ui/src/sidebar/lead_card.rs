//! How a workstream's row in the Agents tab says how far it got, and what
//! a request asks in words.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, Icon, Sizable as _, Theme,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, Hsla, InteractiveElement as _, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled,
};
use rho_ui_core::InputRequest;

use super::{children::Under, status_icon, LINE_REMS};
use crate::design::{pill, space};
use crate::machines::SessionKey;
use crate::pr_mark::{dot, note_shown, state_shown};
use crate::pull_requests::PullRequests;
use crate::session_list::{Check, PrState, Progress, Rollup, Row, Says, SessionList, StreamKind};

/// `request`'s question, which `asker` in `list` asks, as plain text. rho
/// titles an approval with its command in code spans, which read there as
/// stray backticks.
pub(crate) fn question(list: &SessionList, asker: &Row, request: &InputRequest) -> SharedString {
    if let Some(control) = request.control() {
        let name = list.title_acted_on(&asker.id.machine, control);
        return control.title(name.as_deref()).into();
    }
    request.title().replace('`', "").into()
}

/// What leads a workstream's row: a tree for an orchestrator, a pull
/// request for a worker.
pub(crate) fn stream_glyph(kind: StreamKind) -> Lucide {
    match kind {
        StreamKind::Orchestrator => Lucide::Network,
        StreamKind::Worker => Lucide::GitPullRequest,
    }
}

/// What a rollup reads of session `id`'s pull request in `prs`.
pub(crate) fn pr_state(prs: &PullRequests, id: &SessionKey) -> Option<PrState> {
    let mark = prs.mark(id)?;
    Some(PrState::of(mark.id.number, Some(mark)))
}

pub(crate) struct RollupText {
    says: Option<(SharedString, Option<Lucide>, Hsla)>,
    under: Option<Under>,
    pub(crate) label: String,
}

/// The same words for display, accessibility and Agents search.
pub(crate) fn rollup_text(rollup: Rollup, theme: &Theme) -> RollupText {
    let own = rollup.says.and_then(|says| match says {
        Says::Status(status) => Some(status),
        Says::Note(_) | Says::State(_) | Says::Idle => None,
    });
    let under = (rollup.under).and_then(|counts| Under::in_agents(counts, own, theme));
    let says = rollup.says.map(|says| says_shown(says, theme));
    let label = [
        rollup.progress.map(|progress| {
            let checks = (rollup.check).map_or_default(|check| format!(", {}", check.words()));
            format!("{}{checks}", progress.label()).into()
        }),
        says.as_ref().map(|(word, ..)| word.clone()),
        under.as_ref().map(|under| under.label.clone()),
    ];
    let label = Vec::from_iter(label.into_iter().flatten()).join(" · ");
    RollupText { says, under, label }
}

/// `rollup` as a line of small text, `id`'s `-rollup`: how far it got,
/// muted, with its pull request's state's icon and a dot for its checks as
/// a pull request's mark has them, then what it does, in its color with its
/// icon. A pull request's number is a button, `id`'s `-pr`, which does
/// `open_pr`. Last comes what it says of the sessions under it ([`Under`]),
/// beside which "2 of 4 merged" is left to [`progress_mark`].
/// `None` when it says nothing.
pub(crate) fn rollup_line(
    id: &str,
    rollup: Rollup,
    open_pr: Option<impl FnOnce(Button) -> Button>,
    theme: &Theme,
) -> Option<AnyElement> {
    if rollup.progress.is_none() && rollup.says.is_none() && rollup.under.is_none() {
        return None;
    }
    let RollupText { says, under, label } = rollup_text(rollup, theme);
    let apart = gives_way(rollup);
    let progress = rollup.progress.filter(|_| !apart).map(|progress| {
        let label = progress.label();
        match (progress, open_pr) {
            (Progress::Pr(_), Some(open)) => {
                open(Button::new(SharedString::from(format!("{id}-pr"))))
                    .ghost()
                    .with_size(crate::design::INLINE)
                    // Its padding hangs outside the line's own spacing.
                    .mx(-space::PART)
                    .text_color(theme.muted_foreground)
                    .accessibility_label(format!("Open {label}"))
                    .label(label)
                    .into_any_element()
            }
            _ => div().flex_shrink_0().child(label).into_any_element(),
        }
    });
    let separated = progress.is_some();
    let check = rollup.check.filter(|_| !apart);
    let says = says.map(|(word, icon, color)| {
        h_flex()
            .min_w_0()
            .gap_1()
            .text_color(color)
            .children(icon.map(|icon| Icon::new(icon).xsmall().flex_shrink_0()))
            .child(div().min_w_0().truncate().child(word))
    });
    let line = h_flex()
        .id(SharedString::from(format!("{id}-rollup")))
        .test_support()
        .aria_label(label)
        .h(rems(LINE_REMS))
        .min_w_0()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .children(rollup.state.map(|state| {
            let (_, icon, color) = state_shown(state, theme);
            Icon::new(icon)
                .with_size(pill::ICON)
                .text_color(color)
                .flex_shrink_0()
        }))
        .children(progress)
        .children(check.map(|check| checks_dot(id, check, theme)))
        .when(separated && (says.is_some() || under.is_some()), |line| {
            line.child("·")
        })
        .children(says)
        .children(under.map(|under| under.mark()));
    Some(line.into_any_element())
}

/// Whether `rollup`'s progress is a mark after the row's title
/// ([`progress_mark`]): "2 of 4 merged" beside what is under it.
fn gives_way(rollup: Rollup) -> bool {
    rollup.under.is_some() && matches!(rollup.progress, Some(Progress::Merged { .. }))
}

/// `rollup`'s progress with the dot for its checks, `id`'s `-progress`,
/// where a narrow row drops them before the count of what is under it:
/// [`rollup_line`] leaves both out then.
pub(crate) fn progress_mark(id: &str, rollup: Rollup, theme: &Theme) -> Option<AnyElement> {
    let progress = rollup.progress.filter(|_| gives_way(rollup))?;
    let mark = h_flex()
        .id(SharedString::from(format!("{id}-progress")))
        .test_support()
        .gap_1()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(progress.label())
        .children(rollup.check.map(|check| checks_dot(id, check, theme)))
        .child("·");
    Some(mark.into_any_element())
}

/// The dot for a rollup's checks, `id`'s `-checks`.
fn checks_dot(id: &str, check: Check, theme: &Theme) -> impl IntoElement {
    dot(check, theme)
        .id(SharedString::from(format!("{id}-checks")))
        .test_support()
}

/// How what a rollup says reads, its word, icon if any, and color: a
/// session's status as its row in the sidebar has it, and a pull request's
/// note and state as the Pull request surface does.
pub(crate) fn says_shown(says: Says, theme: &Theme) -> (SharedString, Option<Lucide>, Hsla) {
    let pr = |(word, icon, color): (&'static str, _, _)| (word.into(), Some(icon), color);
    match says {
        Says::Status(status) => {
            let (icon, color) = status_icon(status, theme);
            (status.word().into(), Some(icon), color)
        }
        Says::Note(note) => pr(note_shown(note, theme)),
        Says::State(state) => pr(state_shown(state, theme)),
        Says::Idle => ("Idle".into(), None, theme.muted_foreground),
    }
}
