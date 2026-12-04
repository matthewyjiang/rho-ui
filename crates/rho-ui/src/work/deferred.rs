//! A step's tool output that a remote daemon left out of the session's
//! events, to fetch as the step opens (R6): a placeholder in the item's
//! own frame, with its size, while it comes; and what went wrong if it
//! can't.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    button::Button, h_flex, skeleton::Skeleton, spinner::Spinner, v_flex, ActiveTheme as _, Icon,
    Sizable as _,
};
use gpui_kit::{
    div, rems, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rho_ui_core::{Deferred, OutputKind, OutputRef, ToolCall, ToolContent};

use crate::transcript::IMAGE_HEIGHT;

/// Where each deferred item the open steps show stands, by its ref. One
/// that is in the step has none: it was fetched.
pub(crate) type Outputs = HashMap<OutputRef, OutputFetch>;

/// Where a deferred item's fetch stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutputFetch {
    /// On its way.
    Loading,
    /// The daemon no longer holds it, as after a rewind: asking again
    /// can't help.
    Gone,
    /// It takes more than one answer can carry, so it isn't asked for.
    TooLarge,
    /// It failed, as when the link dropped: Retry asks again.
    Failed,
}

/// Retries every failed item, as one dropped link fails them all.
pub(crate) type OutputRetry = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the steps of a work row need to draw their deferred items.
#[derive(Clone, Copy)]
pub(crate) struct Fetches<'a> {
    pub(crate) outputs: &'a Outputs,
    pub(crate) retry: &'a OutputRetry,
}

/// The deferred items of `tool` its open step shows: a call with a card
/// shows the card's text rather than its content's, so its text isn't
/// fetched.
pub(crate) fn shown(tool: &ToolCall) -> impl Iterator<Item = &Deferred> {
    let carded = tool.card().is_some();
    tool.content()
        .iter()
        .filter_map(move |content| match content {
            ToolContent::Deferred(deferred) if !(carded && deferred.kind() == OutputKind::Text) => {
                Some(deferred)
            }
            _ => None,
        })
}

/// `bytes` as people read a download's size: "840 B", "227 KB", "1.4 MB".
fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} KB", (bytes + 500) / 1_000),
        _ => {
            let tenths = (bytes + 50_000) / 100_000;
            format!("{}.{} MB", tenths / 10, tenths % 10)
        }
    }
}

/// The placeholders of step `ix`'s deferred items, in their frames: a line
/// for text, a tile for an image, the diff card's frame for a diff.
pub(crate) fn placeholders(
    tool: &ToolCall,
    ix: usize,
    fetches: Fetches<'_>,
    cx: &App,
) -> Option<AnyElement> {
    let rows: Vec<AnyElement> = shown(tool)
        .enumerate()
        .map(|(n, deferred)| {
            let fetch = fetches
                .outputs
                .get(deferred.item())
                .copied()
                .unwrap_or(OutputFetch::Loading);
            let id = SharedString::from(format!("deferred-{ix}-{n}"));
            placeholder(deferred, fetch, id, fetches.retry, cx)
        })
        .collect();
    (!rows.is_empty()).then(|| v_flex().gap_2().children(rows).into_any_element())
}

/// One deferred item's placeholder, as its fetch stands.
fn placeholder(
    deferred: &Deferred,
    fetch: OutputFetch,
    id: SharedString,
    retry: &OutputRetry,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let size = size(deferred.bytes());
    let status = h_flex()
        .gap_1p5()
        .text_xs()
        .text_color(theme.muted_foreground);
    // What the line shows, and its label, which reads the same.
    let (status, label) = match fetch {
        OutputFetch::Loading => (
            status.child(Spinner::new().xsmall()).child(size.clone()),
            size,
        ),
        OutputFetch::Gone => {
            let said = "No longer available";
            let icon = Icon::new(Lucide::CircleSlash).xsmall();
            (status.child(icon).child(said), said.to_owned())
        }
        OutputFetch::TooLarge => {
            let said = format!("Too large to load · {size}");
            let icon = Icon::new(Lucide::CircleSlash).xsmall();
            (status.child(icon).child(said.clone()), said)
        }
        OutputFetch::Failed => {
            let said = "Couldn't load";
            let retry = Rc::clone(retry);
            let status = status
                .child(
                    Icon::new(Lucide::TriangleAlert)
                        .xsmall()
                        .text_color(theme.warning),
                )
                .child(div().text_color(theme.foreground).child(said))
                .child(format!("· {size}"))
                .child(
                    Button::new(SharedString::from(format!("{id}-retry")))
                        .label("Retry")
                        .xsmall()
                        .outline()
                        .on_click(move |_, window, cx| retry(window, cx)),
                );
            (status, format!("{said} · {size}"))
        }
    };
    let frame = div().id(id).aria_label(label).test_support();
    match deferred.kind() {
        OutputKind::Text => frame.child(status).into_any_element(),
        // A 3:2 tile, the shape most screenshots have.
        OutputKind::Image => frame
            .w(rems(IMAGE_HEIGHT * 1.5))
            .h(rems(IMAGE_HEIGHT))
            .relative()
            .child(Skeleton::new().size_full().rounded_md())
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(status),
            )
            .into_any_element(),
        OutputKind::Diff => frame
            .w_full()
            .px_3()
            .py_2()
            .border_1()
            .border_color(theme.border)
            .rounded_md()
            .child(status)
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::size;

    /// Sizes read as a download's do, rounded to what fits on the line.
    #[test]
    fn a_size_reads_as_a_download() {
        assert_eq!(size(840), "840 B");
        assert_eq!(size(16_384), "16 KB");
        assert_eq!(size(227_499), "227 KB");
        assert_eq!(size(1_449_999), "1.4 MB");
        assert_eq!(size(1_450_000), "1.5 MB");
    }
}
