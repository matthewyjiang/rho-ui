//! What an update of rho says: its newest line, the command to run by hand
//! instead, and how it failed.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{clipboard::Clipboard, h_flex, v_flex, ActiveTheme as _};
use gpui_kit::{
    div, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};

use crate::{design::space, machines::MachineId};

/// The newest line an update of `machine`'s rho `said`, on one line, among
/// what `place` names.
pub(crate) fn render_said(
    place: &str,
    machine: &MachineId,
    said: &SharedString,
    cx: &App,
) -> impl IntoElement + use<> {
    div()
        .id(SharedString::from(format!("{place}-progress-{machine}")))
        .test_support()
        .aria_label(said.clone())
        .w_full()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .font_family(cx.theme().mono_font_family.clone())
        .truncate()
        .child(said.clone())
}

/// That `command` updates rho on `machine` in a terminal there, with Copy,
/// named `copy` for assistive technology.
pub(crate) fn render_by_hand(
    machine: &MachineId,
    command: &SharedString,
    copy: SharedString,
    cx: &App,
) -> Div {
    v_flex()
        .gap(space::PART)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child("Update it in a terminal there:")
        .child(render_command(machine, command, copy, cx))
}

/// `command`, which updates rho in a terminal, with a button to copy it,
/// named `copy` for assistive technology.
fn render_command(
    machine: &MachineId,
    command: &SharedString,
    copy: SharedString,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .gap_1()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .child(command.clone()),
        )
        .child(
            Clipboard::new(SharedString::from(format!("copy-rho-update-{machine}")))
                .value(command.clone())
                .tooltip("Copy")
                .accessibility_label(copy),
        )
}

/// The last lines of a long error, as an install script's output is: the
/// part that says what went wrong.
pub(crate) fn last_lines(why: &str) -> SharedString {
    /// About as many as a small alert shows before it grows tall.
    const SHOWN: usize = 6;
    let lines: Vec<&str> = why.trim().lines().collect();
    lines[lines.len().saturating_sub(SHOWN)..].join("\n").into()
}
