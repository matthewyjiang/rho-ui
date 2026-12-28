//! Shells belong to the client. Only the visible shell has an input and a grid.

mod grid;
mod keys;

use std::sync::Arc;

use crate::design::{BODY, GROUP, Icon, SIBLING, SMALL, chrome, icon, ink, quiet};
use crate::live::Live;
use nsh_base::{alert_dialog, button, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{Client, Terminal};

pub(crate) fn page(
    client: Arc<Client>,
    machine: String,
    session: String,
    folder: String,
    back: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let live = use_context::<Live>();
    let label = live
        .and_then(|live| {
            live.machines().with(|machines| {
                machines
                    .iter()
                    .find(|m| m.saved.id == machine)
                    .map(|m| m.saved.label.clone())
            })
        })
        .unwrap_or_else(|| machine.clone());
    let folder = folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&folder)
        .to_owned();
    let subtitle = format!("{label} · {folder}");
    let folder = stored(folder);
    let client = stored(client);
    let machine = stored(machine);
    let session = stored(session);
    let shells = move || client.get().terminals(&machine.get(), &session.get());
    let selected = signal_with(shells().pop(), SignalEquals::Never);
    let showing = signal(false);
    let error = signal(None::<String>);
    let size = stored(None);
    let leave = move || {
        dismiss_keyboard();
        back();
    };
    let select = move |shell: Arc<Terminal>| {
        showing.set(false);
        error.set(None);
        if !selected.with(|current| current.as_ref().is_some_and(|s| Arc::ptr_eq(s, &shell))) {
            client.get().select_terminal(&shell);
            selected.set(Some(shell));
        }
    };
    let open = move || {
        let Some(size) = size.get() else { return };
        showing.set(false);
        match client
            .get()
            .open_terminal(&machine.get(), &session.get(), size)
        {
            Ok(shell) => select(shell),
            Err(message) => error.set(Some(message)),
        }
    };
    let close = move |shell: Arc<Terminal>| {
        client.get().close_terminal(&shell);
        if let Some(next) = shells().pop() {
            select(next);
        } else {
            leave();
        }
    };
    let disconnected = move || {
        live.is_some_and(|live| {
            live.machines().with(|machines| {
                machines.iter().any(|m| {
                    m.saved.id == machine.get()
                        && m.state != rho_mobile_core::ConnectionState::Connected
                })
            })
        })
    };
    let available = move || {
        // A connection change can make New shell available again without
        // replacing the ended shell or discarding its last screen.
        if let Some(live) = live {
            live.machines().with(|_| ());
        }
        client
            .get()
            .can_open_terminal(&machine.get(), &session.get())
    };
    view()
        .flex_1()
        .bg(|| theme().background)
        .pt_safe_area()
        .pl(|| safe_area().left)
        .pr(|| safe_area().right)
        .pb(|| keyboard_height().max(safe_area().bottom))
        .child(header(selected, subtitle, showing, leave))
        .child(
            view()
                .flex_1()
                .on_layout(move |bounds: &Bounds<Points>| {
                    let (width, height) = (bounds.size.width.0, bounds.size.height.0);
                    if width > 0.
                        && height > 0.
                        && size.replace(Some(grid::size(width, height))).is_none()
                        && selected.get_untracked().is_none()
                    {
                        open();
                    }
                })
                .child(dynamic(move || {
                    selected
                        .get()
                        .map(|shell| untracked(|| terminal(shell, disconnected, available, open)))
                })),
        )
        .child(dynamic(move || {
            error.get().map(|message| {
                view()
                    .flex_row()
                    .items_center()
                    .gap(SIBLING)
                    .px_4()
                    .child(
                        text(message)
                            .flex_1()
                            .text_size(SMALL)
                            .text_color(|| theme().destructive),
                    )
                    .child(
                        button()
                            .min_h(px(48.))
                            .justify_center()
                            .on_press(open)
                            .child(text("Retry").text_color(ink).text_size(BODY)),
                    )
            })
        }))
        .child(crate::panel(
            showing,
            "Terminals",
            when(showing, move || {
                let mut shells = shells();
                shells.sort_by_key(|s| s.number());
                let rows = shells.into_iter().map(move |shell| {
                    let checked = selected
                        .get_untracked()
                        .is_some_and(|s| Arc::ptr_eq(&s, &shell));
                    row(shell, folder.get(), checked, select, close)
                });
                view()
                    .max_h(|| window().height * 0.65)
                    .child(scroll().min_h(px(0.)).flex_shrink(1.).children(rows))
                    .child(
                        button()
                            .test_id("new-terminal")
                            .min_h(px(56.))
                            .flex_row()
                            .items_center()
                            .gap(GROUP)
                            .active(|s| s.opacity(0.65))
                            .disabled(move || !available())
                            .style_when(move || !available(), |s| s.opacity(0.5))
                            .on_press(open)
                            .child(
                                image(asset!("icons/plus.svg"))
                                    .size(px(22.))
                                    .tint_color(ink),
                            )
                            .child(text("New terminal").text_size(BODY).text_color(ink)),
                    )
            }),
        ))
}

fn header(
    selected: Signal<Option<Arc<Terminal>>>,
    subtitle: String,
    showing: Signal<bool>,
    leave: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .bg(chrome)
        .border_b_1()
        .border_color(|| theme().border)
        .flex_row()
        .items_center()
        .min_h(px(56.))
        .child(
            button()
                .accessibility_label("Back")
                .test_id("terminal-back")
                .size(px(48.))
                .items_center()
                .justify_center()
                .active(|s| s.opacity(0.65))
                .on_press(leave)
                .child(icon(Icon::Back, 23., ink)),
        )
        .child(
            view()
                .flex_1()
                .child(
                    text(move || {
                        selected.get().map_or_else(
                            || "Terminal".to_owned(),
                            |s| format!("Terminal {}", s.number()),
                        )
                    })
                    .text_size(BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .number_of_lines(1),
                )
                .child(
                    text(subtitle)
                        .text_size(SMALL)
                        .text_color(quiet)
                        .number_of_lines(1),
                ),
        )
        .child(
            button()
                .accessibility_label("Terminals")
                .test_id("terminals")
                .has_popup(true)
                .expanded(move || Some(showing.get()))
                .size(px(48.))
                .items_center()
                .justify_center()
                .active(|s| s.opacity(0.65))
                .on_press(move || {
                    dismiss_keyboard();
                    showing.set(true);
                })
                .child(
                    image(asset!("icons/copy.svg"))
                        .size(px(22.))
                        .tint_color(ink),
                ),
        )
}

fn watch_end(shell: Arc<Terminal>) -> Signal<bool> {
    let ended = signal(shell.ended());
    if !ended.get_untracked() {
        spawn(async move {
            shell.wait_ended().await;
            ended.set(true);
        });
    }
    ended
}

fn terminal(
    shell: Arc<Terminal>,
    disconnected: impl Fn() -> bool + Copy + 'static,
    available: impl Fn() -> bool + Copy + 'static,
    open: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    // A new native input, including a fresh composition, for every switch.
    let focused = signal(false);
    let preedit = signal(String::new());
    let ended = watch_end(shell.clone());
    let status = shell.clone();
    view()
        .key(format!("terminal-{}", shell.number()))
        .flex_1()
        .child(grid::screen(shell.clone(), focused, preedit))
        .child(
            when(ended, move || {
                view()
                    .mx(GROUP)
                    .pt(GROUP)
                    .border_t_1()
                    .border_color(|| theme().border)
                    .flex_row()
                    .items_center()
                    .gap(SIBLING)
                    .child(
                        view()
                            .flex_1()
                            .child(
                                text(status.startup_error().unwrap_or("Shell ended").to_owned())
                                    .test_id("shell-ended")
                                    .text_size(SMALL)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ink),
                            )
                            .child(when(disconnected, || {
                                text("Connection lost").text_size(SMALL).text_color(quiet)
                            })),
                    )
                    .child(
                        button()
                            .test_id("new-shell")
                            .min_h(px(48.))
                            .px_4()
                            .rounded(px(16.))
                            .justify_center()
                            .bg(|| theme().primary)
                            .active(|s| s.opacity(0.65))
                            .disabled(move || !available())
                            .style_when(move || !available(), |s| s.opacity(0.5))
                            .on_press(open)
                            .child(
                                text("New shell")
                                    .text_size(SMALL)
                                    .text_color(|| theme().primary_foreground),
                            ),
                    )
            })
            .otherwise(move || keys::keyboard(shell.clone(), focused, preedit)),
        )
}

fn row(
    shell: Arc<Terminal>,
    folder: String,
    checked: bool,
    select: impl Fn(Arc<Terminal>) + 'static,
    close: impl Fn(Arc<Terminal>) + Copy + 'static,
) -> impl IntoElement {
    let number = shell.number();
    let ended = watch_end(shell.clone());
    let program = signal(None);
    if !shell.ended() {
        let shell = shell.clone();
        spawn(async move { program.set(shell.foreground().await) });
    }
    let pick = shell.clone();
    let checking = signal(false);
    view()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            button()
                .test_id(&format!("terminal-{number}"))
                .flex_1()
                .min_h(px(62.))
                .flex_row()
                .items_center()
                .gap(GROUP)
                .selected(checked)
                .active(|s| s.opacity(0.65))
                .on_press(move || select(pick.clone()))
                .child(icon(Icon::Execute, 22., ink))
                .child(
                    view()
                        .flex_1()
                        .child(
                            text(format!("Terminal {number}"))
                                .text_color(ink)
                                .text_size(BODY)
                                .number_of_lines(1),
                        )
                        .child(
                            text(move || {
                                if ended.get() {
                                    return "Shell ended".to_owned();
                                }
                                match program.get() {
                                    Some(name) => format!("{name} · {folder}"),
                                    None => folder.clone(),
                                }
                            })
                            .text_color(quiet)
                            .text_size(SMALL)
                            .number_of_lines(1),
                        ),
                )
                .children(checked.then(|| icon(Icon::Check, 22., ink))),
        )
        .child(
            button()
                .test_id(&format!("close-terminal-{number}"))
                .accessibility_label(format!("Close Terminal {number}"))
                .size(px(48.))
                .items_center()
                .justify_center()
                .active(|s| s.opacity(0.65))
                .disabled(checking)
                .on_press(move || {
                    checking.set(true);
                    let shell = shell.clone();
                    spawn(async move {
                        if shell.ended() || confirm_close(&shell).await {
                            close(shell);
                        } else {
                            checking.set(false);
                        }
                    });
                })
                .child(text("×").text_size(px(24.)).text_color(quiet)),
        )
}

async fn confirm_close(shell: &Terminal) -> bool {
    // Check again at the tap: the sheet's label can be stale by now.
    let program = shell.foreground().await;
    if shell.ended()
        || matches!(
            program.as_deref(),
            Some(
                "sh" | "ash"
                    | "bash"
                    | "csh"
                    | "dash"
                    | "elvish"
                    | "fish"
                    | "ksh"
                    | "mksh"
                    | "nu"
                    | "pwsh"
                    | "tcsh"
                    | "xonsh"
                    | "zsh"
            )
        )
    {
        return true;
    }
    let warning = match program {
        Some(name) => format!("Closing this shell will stop {name}."),
        None => "Closing this shell will stop any running program.".to_owned(),
    };
    alert_dialog()
        .title(format!("Close Terminal {}?", shell.number()))
        .description(warning)
        .cancel("cancel", "Cancel")
        .destructive("close", "Close")
        .show()
        .await
        .is_ok_and(|answer| answer.action.as_deref() == Some("close"))
}
