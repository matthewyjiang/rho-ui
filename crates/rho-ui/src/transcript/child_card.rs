//! A child's card in its parent's transcript, after the call that started
//! it: the same for a subagent and a session the parent started. It says
//! what the child is and is doing, as its row in the sidebar does, what a
//! subagent returned, where it ends up, and opens it.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button, h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled,
};
use rho_ui_core::{
    CallLink, Child, ChildCall, ChildRole, NoticeTone, QueueBudget, QueuePlace, Runtime,
};

use crate::design::space;
use crate::rail::{Link, OpenHandler};
use crate::session_list::Status;
use crate::sidebar::{self, child_meta};

/// A session the transcript links to, as its row in the sidebar says it,
/// or last said it once the sidebar no longer lists it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Linked {
    /// Its title, once it has one.
    pub(crate) title: Option<SharedString>,
    /// What it is doing; none at rest.
    pub(crate) status: Option<Status>,
    /// Whether the sidebar lists it now, rather than last did.
    pub(crate) listed: bool,
    pub(crate) runtime: Option<Runtime>,
    /// What it is to the session on screen, when that one started it.
    pub(crate) child: Option<Child>,
}

/// What `call`'s child is called: as the sidebar titles its session, else
/// as the call does until it lists it.
pub(crate) fn title(call: &ChildCall, linked: Option<&Linked>) -> SharedString {
    linked
        .and_then(|linked| linked.title.clone())
        .unwrap_or_else(|| SharedString::from(call.label().to_owned()))
}

/// The card of `call`, entry `ix`, with what the sidebar says or last said
/// of its session, if it ever listed it: titled by the call until it does.
/// It shows [`excerpt`] of a result, and how the run ended once the
/// sidebar no longer says. `open` opens its session.
pub(crate) fn render(
    ix: usize,
    call: &ChildCall,
    linked: Option<&Linked>,
    excerpt: Option<SharedString>,
    open: &OpenHandler,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let id = SharedString::from(format!("child-{ix}"));
    // As the sidebar says a failed run, should it no longer list it.
    let failed = call
        .result()
        .is_some_and(|result| result.tone == NoticeTone::Error);
    // Once rho no longer lists a subagent's run, its result says how it
    // ended.
    let ended = || call.result().map(|result| Status::Ended(result.end));
    let status = match linked {
        Some(linked) if linked.listed => linked.status,
        _ => ended(),
    };
    let asks = matches!(status, Some(Status::NeedsYou(_)));
    let title = title(call, linked);
    let child = linked.and_then(|linked| linked.child.as_ref());
    let runtime = linked.and_then(|linked| linked.runtime);
    let glyph = || {
        Icon::new(Lucide::Bot)
            .xsmall()
            .flex_shrink_0()
            .into_any_element()
    };
    let meta = match child {
        Some(child) => child_meta(&id, glyph(), child, runtime, theme),
        None => h_flex()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(glyph()),
    };
    let (role, target) = match call.link() {
        CallLink::Subagent { session, .. } => (
            ChildRole::Delegated,
            session.clone().map(|session| Link::Subagent {
                session,
                title: title.clone(),
            }),
        ),
        CallLink::Started(session) | CallLink::Named(session) => {
            (ChildRole::Started, Some(Link::Session(session.clone())))
        }
    };
    let (ends, ends_says) = sidebar::ends(role);
    let open_label = if asks { "Open to answer" } else { "Open" };
    // One line under the title: where a queued child waits, else what a
    // subagent returned.
    let line = match (status, excerpt) {
        (Some(Status::Queued(Some(place))), _) => {
            Some(("waits", waits_for(place).into(), theme.muted_foreground))
        }
        (_, Some(text)) if failed => Some(("result", text, theme.danger)),
        (_, Some(text)) => Some(("result", text, theme.muted_foreground)),
        (_, None) => None,
    };
    v_flex()
        .id(id.clone())
        .test_support()
        .aria_label(title.clone())
        .gap(space::PART)
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(if asks { theme.warning } else { theme.border })
        .child(
            meta.child(div().flex_1())
                .children(status.map(|status| status_word(&id, status, cx))),
        )
        .child(
            div()
                .min_w_0()
                .text_sm()
                .font_semibold()
                .truncate()
                .child(title),
        )
        .when_some(line, |card, (part, text, color)| {
            card.child(
                div()
                    .id(SharedString::from(format!("{id}-{part}")))
                    .test_support()
                    .aria_label(text.clone())
                    .text_xs()
                    .text_color(color)
                    .line_clamp(2)
                    .child(text),
            )
        })
        .child(
            h_flex()
                .gap_1()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(Icon::new(ends).xsmall())
                .child(ends_says)
                .child(div().flex_1())
                .children(target.map(|target| open_button(&id, target, open_label, open))),
        )
        .into_any_element()
}

/// What a queued child waits for, and how many run at once there: "Waits
/// for a slot in the agent budget (10)".
fn waits_for(place: QueuePlace) -> String {
    let budget = match place.budget {
        QueueBudget::Agents => "the agent budget",
        QueueBudget::ClaudeAgents => "Claude Code's budget",
        QueueBudget::Other => "its budget",
    };
    format!("Waits for a slot in {budget} ({})", place.limit)
}

/// The gist of what `call`'s subagent returned, if it did: the result's
/// first paragraph of prose, as plain text, past headings, lists and code.
/// The card is a glance; the child's session holds the rest.
pub(crate) fn excerpt(call: &ChildCall) -> Option<SharedString> {
    first_paragraph(call.result()?.text.as_deref()?)
}

/// The first top-level paragraph of Markdown `text`, as plain text, read
/// as Kit reads it. Text that panics the parser has none (see
/// [`crate::figures::diagram_sources`]).
fn first_paragraph(text: &str) -> Option<SharedString> {
    let parsed =
        std::panic::catch_unwind(|| markdown::to_mdast(text, &crate::figures::parse_options()));
    let Ok(Ok(root)) = parsed else {
        return None;
    };
    let paragraph = root
        .children()?
        .iter()
        .find(|node| matches!(node, markdown::mdast::Node::Paragraph(_)))?;
    let plain = paragraph
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!plain.is_empty()).then(|| plain.into())
}

/// What the child is doing, as its row in the sidebar says it.
fn status_word(id: &SharedString, status: Status, cx: &App) -> AnyElement {
    let (icon, color) = sidebar::status_icon(status, cx.theme());
    let word = status.word();
    h_flex()
        .id(SharedString::from(format!("{id}-status")))
        .test_support()
        .aria_label(word.clone())
        .flex_shrink_0()
        .gap_1()
        .text_color(color)
        .child(icon.xsmall())
        .child(word)
        .into_any_element()
}

/// Opens the child, `label` saying what for.
fn open_button(id: &SharedString, target: Link, label: &'static str, open: &OpenHandler) -> Button {
    let open = Rc::clone(open);
    Button::new(SharedString::from(format!("{id}-open")))
        .outline()
        .xsmall()
        .icon(Icon::new(Lucide::PanelLeftOpen))
        .label(label)
        .on_click(move |_, window, cx| open(&target, window, cx))
}

#[cfg(test)]
mod tests {
    use super::first_paragraph;

    /// A card shows a result's first prose, whatever comes first: a
    /// heading, code, or inline marks would read as noise at a glance.
    #[test]
    fn an_excerpt_is_the_first_prose_of_a_result() {
        let cases = [
            (
                "Found it.\nIn two files.\n\nMore.",
                Some("Found it. In two files."),
            ),
            (
                "## Summary\n\n**14** callers in `src/`.",
                Some("14 callers in src/."),
            ),
            (
                "```rust\nfn a() {}\n```\nIt compiles.",
                Some("It compiles."),
            ),
            (
                "#12 is ready, see `__init__.py`.",
                Some("#12 is ready, see __init__.py."),
            ),
            ("## Only a heading\n", None),
        ];
        for (text, want) in cases {
            assert_eq!(first_paragraph(text).as_deref(), want, "{text:?}");
        }
    }
}
