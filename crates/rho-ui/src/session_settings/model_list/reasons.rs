//! The reasons a list gives under a runtime, wrapped to its rows.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    font, rems, App, Font, IndentAdjustment, LineFragment, LineWrapper, Pixels, Rems, SharedString,
    Window,
};

use super::{text_lane, Row, Section, ROW_INSET};
use crate::design::LIST_ROW;
use crate::session_settings::panel::{content_width, PANEL_INSET};

/// The size of a reason's text, `text_xs`'s.
pub(super) const REASON_TEXT: Rems = Rems(0.75);

/// How many of a reason's lines a row holds: a [`LIST_ROW`] of 2 rem holds
/// two lines of [`REASON_TEXT`] at [`REASON_LEADING`].
pub(super) const REASON_LINES: usize = 2;

/// The line height of a reason, so [`REASON_LINES`] fill a row.
pub(super) const REASON_LEADING: Rems = Rems(LIST_ROW.0 / 2.);

/// How a reason wraps: on the text lane, to the row's far inset, in the UI
/// font at [`REASON_TEXT`], as the window draws them. The list sizes every
/// row alike, so a long reason takes more rows rather than one taller row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ReasonWrap {
    font: Font,
    size: Pixels,
    width: Pixels,
}

impl ReasonWrap {
    pub(super) fn of(window: &Window, cx: &App) -> Self {
        let rem = window.rem_size();
        let far_edge = content_width(window) + rems(PANEL_INSET.0 - ROW_INSET.0).to_pixels(rem);
        Self {
            font: font(cx.theme().font_family.clone()),
            size: REASON_TEXT.to_pixels(rem),
            width: far_edge - text_lane(rem),
        }
    }

    /// `sections` with each reason in rows of [`REASON_LINES`] lines.
    pub(super) fn lines(&self, sections: Vec<Section>, cx: &App) -> Vec<Section> {
        let mut wrapper = cx.text_system().line_wrapper(self.font.clone(), self.size);
        sections
            .into_iter()
            .map(|section| Section {
                heading: section.heading,
                groups: section.groups,
                rows: section
                    .rows
                    .into_iter()
                    .flat_map(|row| match row {
                        Row::Reason(why, tone) => wrap(&why, &mut wrapper, self.width)
                            .chunks(REASON_LINES)
                            .map(|lines| Row::Reason(lines.join("\n").into(), tone))
                            .collect(),
                        row => vec![row],
                    })
                    .collect(),
            })
            .collect()
    }
}

/// `text`'s lines as `wrapper` breaks each at `width`, blank ones left out.
fn wrap(text: &str, wrapper: &mut LineWrapper, width: Pixels) -> Vec<SharedString> {
    text.lines()
        .flat_map(|line| wrap_line(line, wrapper, width))
        .collect()
}

fn wrap_line(text: &str, wrapper: &mut LineWrapper, width: Pixels) -> Vec<SharedString> {
    let fragments = [LineFragment::text(text)];
    let mut ends: Vec<usize> = wrapper
        .wrap_line(&fragments, width, IndentAdjustment::NoIndent)
        .map(|boundary| boundary.ix)
        .collect();
    ends.push(text.len());
    let mut start = 0;
    ends.into_iter()
        .filter_map(|end| {
            let line = text.get(start..end)?.trim();
            start = end;
            (!line.is_empty()).then(|| SharedString::from(line.to_owned()))
        })
        .collect()
}
