//! Agent labels and marks shared by the sidebar, Agents tab and transcript.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{h_flex, ActiveTheme as _, Icon, Sizable as _, Size, Theme};
use gpui_kit::{
    div, rems, AnyElement, App, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled,
};
use rho_ui_core::{Child, ChildRole, Runtime};

use super::status_icon;
use crate::design::space;
use crate::logos;
use crate::session_list::{Counts, Status};

/// The most the agent a child's row names takes of it, cut past that: a
/// definition's name can be as long as a title. 5 rem holds "explorer"
/// or "lead" whole, as [`super::MACHINE_LABEL_REMS`] holds a machine's.
const AGENT_LABEL_REMS: f32 = 5.;

/// How many agents there are, then each part of them `parts` counts; see
/// [`tally`]. A fold line and the header of a box of children's cards
/// count alike.
pub(crate) fn tally_words(
    agents: usize,
    parts: &[(usize, Hsla, &str, &str)],
) -> (String, Vec<AnyElement>) {
    let count = match agents {
        1 => "1 agent".to_owned(),
        agents => format!("{agents} agents"),
    };
    tally(count, parts)
}

/// `head`, then each of `parts`, as (count, color, word for one, word for
/// more), in words and as the elements that say it: "5 agents · 1 needs
/// you · 2 working", each part in its color. A part of none is left out.
pub(super) fn tally(
    head: String,
    parts: &[(usize, Hsla, &str, &str)],
) -> (String, Vec<AnyElement>) {
    let mut label = head.clone();
    let mut words = vec![head.into_any_element()];
    for &(n, color, one, many) in parts.iter().filter(|&&(n, ..)| n > 0) {
        let word = if n == 1 { one } else { many };
        let part = format!("{n} {word}");
        label.push_str(" · ");
        label.push_str(&part);
        words.push(
            h_flex()
                .gap_1()
                .child("·")
                .child(div().text_color(color).child(part))
                .into_any_element(),
        );
    }
    (label, words)
}

/// What a row says of the sessions under its own, in the sidebar and in an
/// Agents tab.
pub(crate) struct Under {
    /// All of it: "5 agents · 1 needs you · 2 working".
    pub(crate) label: SharedString,
    pub(crate) icon: Lucide,
    pub(crate) color: Hsla,
    /// What presses most, "1 needs you"; `None` beside the session's own
    /// status, where the icon alone says it.
    pub(crate) words: Option<SharedString>,
}

impl Under {
    /// What the sidebar says of `counts` beside `own`, the session's own
    /// status, if any of it presses.
    pub(crate) fn of(counts: Counts, own: Option<Status>, theme: &Theme) -> Option<Self> {
        let parts = [
            (counts.failed, Status::Failed, "failed"),
            (counts.done, Status::Done, "done"),
            (counts.working, Status::Working(None), "working"),
        ];
        Self::pressing(counts, &parts, own, theme)
    }

    /// What a row in an Agents tab says of `counts` beside `own`: not that
    /// some are Done, or first that some failed, as their starter reads that.
    pub(crate) fn in_agents(counts: Counts, own: Option<Status>, theme: &Theme) -> Option<Self> {
        let parts = [
            (counts.in_progress, Status::Working(None), "in progress"),
            (counts.failed, Status::Failed, "failed"),
        ];
        Self::pressing(counts, &parts, own, theme)
    }

    /// `counts`' sessions that need the user, then `rest`, each shown as a
    /// status with a word: the first of any presses most.
    fn pressing(
        counts: Counts,
        rest: &[(usize, Status, &str)],
        own: Option<Status>,
        theme: &Theme,
    ) -> Option<Self> {
        let needs_you = Status::NeedsYou(None);
        let mut parts = vec![(counts.waiting, needs_you, "needs you", "need you")];
        parts.extend(
            rest.iter()
                .map(|&(n, status, word)| (n, status, word, word)),
        );
        let &(count, status, one, many) = parts.iter().find(|&&(count, ..)| count > 0)?;
        let (icon, color) = status_icon(status, theme);
        let word = if count == 1 { one } else { many };
        let parts = parts.into_iter().map(|(count, status, one, many)| {
            let (_, color) = status_icon(status, theme);
            (count, color, one, many)
        });
        let parts = Vec::from_iter(parts);
        let (label, _) = tally_words(counts.agents, &parts);
        Some(Self {
            label: label.into(),
            icon,
            color,
            words: own.is_none().then(|| format!("{count} {word}").into()),
        })
    }

    /// Its icon and words.
    pub(crate) fn mark(&self) -> Div {
        h_flex()
            .flex_shrink_0()
            .gap(space::PART)
            .text_xs()
            .text_color(self.color)
            .child(Icon::new(self.icon).xsmall())
            .children(self.words.clone())
    }
}

/// How a child of `role` ends, as element `id`'s `-ends`: an icon, and
/// words for it, as a child's row, its row in the Agents tab and its card
/// lead with it. A subagent's result returns into its parent's turn; a
/// session its parent started is kept.
pub(crate) fn ends_mark(id: &str, role: ChildRole, theme: &Theme) -> impl Styled + IntoElement {
    let (glyph, says) = match role {
        ChildRole::Delegated => (Lucide::CornerDownLeft, "Result returns here"),
        ChildRole::Started => (Lucide::MessageSquare, "Kept as a session"),
    };
    div()
        .id(SharedString::from(format!("{id}-ends")))
        .test_support()
        .aria_label(says)
        .flex_shrink_0()
        .text_color(theme.muted_foreground)
        .child(Icon::new(glyph).xsmall())
}

/// What a child's row and card name after its title, as marks that give
/// way from the last in a narrow row ([`design::title_and_marks`]): the
/// agent it names and its runtime's mark. `id`, the row's or card's element
/// ID, prefixes theirs.
pub(crate) fn child_marks(
    id: &str,
    child: &Child,
    runtime: Option<Runtime>,
    cx: &App,
) -> Vec<AnyElement> {
    let theme = cx.theme();
    let label = child.label(runtime).map(|agent| {
        let label = SharedString::from(agent.to_owned());
        div()
            .id(SharedString::from(format!("{id}-agent")))
            .test_support()
            .aria_label(label.clone())
            .max_w(rems(AGENT_LABEL_REMS))
            .truncate()
            .child(label)
            .into_any_element()
    });
    label
        .into_iter()
        .chain(
            logos::runtime_mark(id, runtime, Size::XSmall, cx).map(IntoElement::into_any_element),
        )
        .map(|mark| {
            let muted = div().text_xs().text_color(theme.muted_foreground);
            muted.child(mark).into_any_element()
        })
        .collect()
}
