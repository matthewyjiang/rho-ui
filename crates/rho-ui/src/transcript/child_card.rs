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
use rho_ui_core::{CallLink, Child, ChildCall, ChildRole, NoticeTone, Runtime};

use crate::design::space;
use crate::rail::{Link, OpenHandler};
use crate::session_list::Status;
use crate::sidebar::{self, child_meta};

/// A session the transcript links to, as its row in the sidebar says it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Linked {
    pub(crate) title: SharedString,
    /// What it is doing; none at rest.
    pub(crate) status: Option<Status>,
    pub(crate) runtime: Option<Runtime>,
    /// What it is to the session on screen, when that one started it.
    pub(crate) child: Option<Child>,
}

/// Whether the transcript shows `call`'s card: always a subagent's; a
/// session's only while the sidebar says this session started it, as a
/// `sessions` call names any session it acts on, and the first need not
/// have started it.
pub(crate) fn shows(call: &ChildCall, linked: Option<&Linked>) -> bool {
    match call.link() {
        CallLink::Subagent { .. } => true,
        CallLink::Session(_) => {
            linked.is_some_and(|linked| linked.child.as_ref().is_some_and(|c| !c.is_delegated()))
        }
    }
}

/// The card of `call`, entry `ix`, with what the sidebar says of its
/// session, if it lists it: titled by the call until it does. `open` opens
/// its session.
pub(crate) fn render(
    ix: usize,
    call: &ChildCall,
    linked: Option<&Linked>,
    open: &OpenHandler,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let id = SharedString::from(format!("child-{ix}"));
    let status = linked.and_then(|linked| linked.status);
    let asks = matches!(status, Some(Status::NeedsYou(_)));
    let title = linked.map_or_else(
        || SharedString::from(call.label().to_owned()),
        |linked| linked.title.clone(),
    );
    let child = linked.and_then(|linked| linked.child.as_ref());
    let runtime = linked.and_then(|linked| linked.runtime);
    let glyph = || {
        Icon::new(Lucide::Bot)
            .xsmall()
            .flex_shrink_0()
            .into_any_element()
    };
    let meta = match child {
        Some(child) => child_meta(&id, glyph(), child, runtime, None, theme),
        None => h_flex()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(glyph()),
    };
    // A session's card shows only once the sidebar says this one started it.
    let role = if call.is_subagent() {
        ChildRole::Delegated
    } else {
        ChildRole::Started
    };
    let (ends, ends_says) = sidebar::ends(role);
    let target = match call.link() {
        CallLink::Subagent { session, .. } => session.clone().map(|session| Link::Subagent {
            session,
            title: title.clone(),
        }),
        CallLink::Session(session) => Some(Link::Session(session.clone())),
    };
    let result = call.result();
    let excerpt = result
        .and_then(|result| result.text.as_deref())
        .and_then(excerpt);
    // As the sidebar says a failed run, should it no longer list it.
    let failed = result.is_some_and(|result| result.tone == NoticeTone::Error);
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
        .when_some(excerpt, |card, text| {
            card.child(
                div()
                    .id(SharedString::from(format!("{id}-result")))
                    .test_support()
                    .aria_label(text.clone())
                    .text_xs()
                    .text_color(if failed {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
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
                .children(target.map(|target| open_button(&id, target, status, open))),
        )
        .into_any_element()
}

/// The first paragraph of a subagent's result, `text`, on one line, past
/// any headings: the card is a glance, and the child's session holds the
/// rest. None from a result with no paragraph.
fn excerpt(text: &str) -> Option<SharedString> {
    let paragraph: Vec<&str> = text
        .lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty() || line.starts_with('#'))
        .take_while(|line| !line.is_empty())
        .collect();
    (!paragraph.is_empty()).then(|| paragraph.join(" ").into())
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

/// Opens the child, doing what `status` says: to answer it, when it asks
/// the user.
fn open_button(
    id: &SharedString,
    target: Link,
    status: Option<Status>,
    open: &OpenHandler,
) -> Button {
    let open = Rc::clone(open);
    let label = match status {
        Some(Status::NeedsYou(_)) => "Open to answer",
        _ => "Open",
    };
    Button::new(SharedString::from(format!("{id}-open")))
        .outline()
        .xsmall()
        .icon(Icon::new(Lucide::PanelLeftOpen))
        .label(label)
        .on_click(move |_, window, cx| open(&target, window, cx))
}
