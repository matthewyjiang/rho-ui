//! How a workstream's row in the Agents tab says how far it got, and what
//! a request asks in words.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Theme;
use gpui_kit::{Hsla, SharedString};
use rho_ui_core::InputRequest;

use super::{children::Under, status_icon};
use crate::machines::SessionKey;
use crate::pr_mark::{note_shown, state_shown};
use crate::pull_requests::PullRequests;
use crate::session_list::{PrState, Rollup, Row, Says, SessionList};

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

/// What a rollup reads of session `id`'s pull request in `prs`.
pub(crate) fn pr_state(prs: &PullRequests, id: &SessionKey) -> Option<PrState> {
    let mark = prs.mark(id)?;
    Some(PrState::of(mark.id.number, Some(mark)))
}

pub(crate) struct RollupText {
    pub(crate) says: Option<(SharedString, Option<Lucide>, Hsla)>,
    pub(crate) under: Option<Under>,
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
