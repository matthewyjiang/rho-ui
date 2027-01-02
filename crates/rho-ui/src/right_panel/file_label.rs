//! A file as the panel's lists name it: its name, then its folder, smaller
//! and muted, with what was searched for in color.

use std::ops::Range;

use gpui_kit::component::{h_flex, ActiveTheme as _};
use gpui_kit::{div, App, Div, HighlightStyle, ParentElement as _, Styled as _, StyledText};

use crate::{design::space, transcript::find::Matcher};

/// The folder and the name of the file at `path`.
pub(super) fn parts(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// The file at `path` on one line, what `found` finds in the path in color.
/// `style` is for its name alone. The folder gives way first.
pub(super) fn file_label(
    path: &str,
    found: Option<&Matcher>,
    style: impl FnOnce(Div) -> Div,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let marks: Vec<Range<usize>> = found.map_or_default(|found| found.find(path).collect());
    let mark = HighlightStyle {
        color: Some(theme.link),
        ..HighlightStyle::default()
    };
    // Raw GPUI: Kit's `Label` marks a text by itself, and a match can go
    // from the folder into the name.
    let text = |part: &str, at: usize| {
        let marks = marks.iter().filter_map(|range| {
            let start = range.start.max(at);
            let end = range.end.min(at + part.len());
            (start < end).then(|| (start - at..end - at, mark))
        });
        StyledText::new(part.to_owned()).with_highlights(marks.collect::<Vec<_>>())
    };
    let (folder, name) = parts(path);
    let named = div()
        .flex_shrink_0()
        .max_w_full()
        .truncate()
        .text_ellipsis_start();
    let within = div()
        .min_w_0()
        .truncate()
        // Folders differ at their end.
        .text_ellipsis_start()
        .text_xs()
        .text_color(theme.muted_foreground);
    h_flex()
        .min_w_0()
        .gap(space::SIBLING)
        .child(style(named).child(text(name, path.len() - name.len())))
        .child(within.child(text(folder, 0)))
}
