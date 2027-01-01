//! The expanded part of a process row. Only the output scrolls here;
//! the full command wraps in the surrounding list.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    clipboard::Clipboard,
    h_flex,
    message_scroller::{MessageScroller, MessageScrollerState},
    v_flex, ActiveTheme as _, ElementExt as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled as _,
    Window,
};
use rho_ui_core::{OutputLine, ProcessStream};

use super::processes::{Done, Part, Processes};
use crate::design::TOOL;

#[derive(IntoElement)]
pub(super) struct OutputView {
    pub(super) processes: Entity<Processes>,
    pub(super) command: SharedString,
}

impl RenderOnce for OutputView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let drawn = Processes::drawn(&self.processes, Part::Output, window, cx);
        let processes = self.processes.read(cx);
        let Some(followed) = processes.followed() else {
            return div().into_any_element();
        };
        let lines = followed.log.lines().len();
        let scroller = followed.scroller.clone();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let command = h_flex()
            .items_start()
            .px_2()
            .py_1()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py_1()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.foreground)
                    .child(self.command.clone()),
            )
            .child(
                Clipboard::new("process-command-copy")
                    .with_size(TOOL)
                    .accessibility_label("Copy command")
                    .tooltip("Copy command")
                    .value(self.command),
            );
        let empty = match followed.done() {
            Some(Done::Gone) => "Output is no longer kept.",
            Some(Done::Ended) => "No output",
            None => "No output yet",
        };
        let mut body = v_flex().flex_1().min_w_0().gap_1();
        if let Some(error) = processes.error() {
            body = body.child(
                div()
                    .text_color(theme.danger)
                    .child(format!("Couldn't read output: {error}")),
            );
        } else if lines == 0 {
            body = body.child(empty);
        }
        if followed.log.evicted() {
            body = body.child("Earlier output is no longer kept.");
        }
        if lines > 0 {
            // One rem per unwrapped line. Leave most of a short window
            // for the command and the other rows, even on a long log.
            let height = (window.viewport_size().height / 3.).max(window.rem_size());
            let rows = u16::try_from(lines).unwrap_or(u16::MAX);
            let height = height.min(window.rem_size() * f32::from(rows));
            body = body.child(
                v_flex()
                    .h(height)
                    .child(render_lines(&self.processes, scroller)),
            );
        }
        v_flex()
            .id("process-output")
            .test_support()
            .on_prepaint(drawn)
            .ml(rems(super::INSET_REMS + super::STEP_REMS))
            .mr_3()
            .mb_2()
            .rounded(theme.radius)
            .bg(theme.secondary)
            .text_xs()
            .text_color(muted)
            .child(command)
            .child(
                h_flex()
                    .items_start()
                    .p_2()
                    .gap_1()
                    .child(body)
                    .when(lines > 0, |this| this.child(copy_button(self.processes))),
            )
            .into_any_element()
    }
}

/// Copies the output `processes` follows.
fn copy_button(processes: Entity<Processes>) -> Clipboard {
    Clipboard::new("process-output-copy")
        .with_size(TOOL)
        .accessibility_label("Copy output")
        .tooltip("Copy output")
        .value_fn(move |_, cx| output_text(&processes, cx))
}

/// The output shown, a line each, without what marks stderr.
fn output_text(processes: &Entity<Processes>, cx: &App) -> SharedString {
    let processes = processes.read(cx);
    let lines = processes
        .followed()
        .map_or(&[][..], |followed| followed.log.lines());
    let lines: Vec<&str> = lines.iter().map(OutputLine::text).collect();
    lines.join("\n").into()
}

/// Follow new lines only while scrolled to the bottom.
fn render_lines(
    processes: &Entity<Processes>,
    scroller: Entity<MessageScrollerState>,
) -> AnyElement {
    let processes = processes.clone();
    MessageScroller::new("process-output-lines", scroller, move |ix, _, cx| {
        let processes = processes.read(cx);
        let line = processes
            .followed()
            .and_then(|followed| followed.log.lines().get(ix));
        match line {
            Some(line) => render_line(ix, line, cx),
            None => div().into_any_element(),
        }
    })
    // Kit spaces messages 32px apart; output lines sit together.
    .with_list_style(StyleRefinement::default().py_0())
    .with_row_style(StyleRefinement::default().pb_0())
    .flex_1()
    .min_h_0()
    .into_any_element()
}

/// Line `ix` of the output, in the code font, wrapped; one written to
/// stderr is marked so, as rho's terminal UI marks it.
fn render_line(ix: usize, line: &OutputLine, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let text = SharedString::from(line.text().to_owned());
    h_flex()
        .id(("process-line", ix))
        .test_support()
        .aria_label(text.clone())
        .items_start()
        .gap_2()
        .w_full()
        // An empty line keeps the height of one with text.
        .min_h_4()
        .line_height(rems(1.))
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .when(line.stream() == ProcessStream::Stderr, |this| {
            this.child(
                div()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child("stderr"),
            )
        })
        .child(div().flex_1().min_w_0().child(text))
        .into_any_element()
}
