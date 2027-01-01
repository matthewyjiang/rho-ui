//! Shells belong to the client. Only the visible shell has an input and a grid.

mod grid;
mod keys;

use std::sync::Arc;

use crate::controls::{row_detail, row_icon, row_title};
use crate::design::{BODY, GROUP, Icon, PART, SIBLING, SMALL, icon, ink, main_button, quiet};
use crate::live::Live;
use chrono::{DateTime, Local};
use nsh_base::{alert_dialog, button, theme};
use nsh_core::prelude::*;
use rho_mobile_core::{Client, ShellForeground, Terminal};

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
    let folder = stored(folder);
    let label = stored(label);
    let owner = Owner::current();
    let busy = signal(false);
    let client = stored(client);
    let machine = stored(machine);
    let session = stored(session);
    let shells = move || client.get().terminals(&machine.get(), &session.get());
    let selected = signal_with(shells().pop(), SignalEquals::Never);
    let showing = signal(false);
    let error = signal(None::<(Start, String)>);
    let size = stored(None);
    let leave = move || {
        dismiss_keyboard();
        back();
    };
    let select = move |shell: Arc<Terminal>| {
        showing.set(false);
        error.set(None);
        if !selected.with(|current| current.as_ref().is_some_and(|s| Arc::ptr_eq(s, &shell))) {
            client.get().select_terminal(&session.get(), &shell);
            selected.set(Some(shell));
        }
    };
    let start = move |action: Start| {
        let Some(size) = size.get() else { return };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        showing.set(false);
        error.set(None);
        owner.run(|| {
            spawn(async move {
                let (client, machine, session) = (client.get(), machine.get(), session.get());
                let result = match action {
                    Start::Resume => client.resume_terminal(&machine, &session, size).await,
                    Start::New => client.open_terminal(&machine, &session, size).await,
                };
                busy.set(false);
                match result {
                    Ok(shell) => select(shell),
                    Err(message) => error.set(Some((action, message))),
                }
            });
        });
    };
    let open = move || start(Start::New);
    let connection = move || {
        use rho_mobile_core::ConnectionState;
        live.and_then(|live| {
            live.machines().with(|machines| {
                match &machines.iter().find(|m| m.saved.id == machine.get())?.state {
                    ConnectionState::Connected => None,
                    ConnectionState::Failed { failure } => {
                        Some(crate::rows::failure_reason(failure))
                    }
                    _ => Some("Connection lost"),
                }
            })
        })
    };
    let available = move || {
        // A connection change can make New shell available again without
        // replacing the ended shell or discarding its last screen.
        if let Some(live) = live {
            live.machines().with(|_| ());
        }
        !busy.get()
            && client
                .get()
                .can_open_terminal(&machine.get(), &session.get())
    };
    view()
        .flex_1()
        .bg(|| theme().background)
        .pt(|| safe_area().top)
        .pb(|| keyboard_height().max(safe_area().bottom))
        .child(header(
            selected,
            move || {
                if selected.get().is_some_and(|s| s.opened_at().is_some()) {
                    label.get()
                } else {
                    format!("{} · {}", label.get(), folder_name(&folder.get()))
                }
            },
            showing,
            busy,
            leave,
        ))
        .child(
            view()
                .flex_1()
                .ml(|| safe_area().left)
                .mr(|| safe_area().right)
                .on_layout(move |bounds: &Bounds<Points>| {
                    let (width, height) = (bounds.size.width.0, bounds.size.height.0);
                    if width > 0.
                        && height > 0.
                        && size.replace(Some(grid::size(width, height))).is_none()
                        && selected.get_untracked().is_none()
                    {
                        start(Start::Resume);
                    }
                })
                .child(dynamic(move || {
                    selected
                        .get()
                        .map(|shell| untracked(|| terminal(shell, connection, available, open)))
                })),
        )
        .child(dynamic(move || {
            error.get().map(|(action, message)| {
                view()
                    .flex_row()
                    .items_center()
                    .gap(SIBLING)
                    .px_4()
                    .ml(|| safe_area().left)
                    .mr(|| safe_area().right)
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
                            .on_press(move || start(action))
                            .child(text("Retry").text_color(ink).text_size(BODY)),
                    )
            })
        }))
        .child(crate::panel(
            showing,
            "Terminals",
            when(showing, move || {
                let listing = signal_with(None, SignalEquals::Never);
                let refresh = move || {
                    spawn(async move {
                        let result = client
                            .get()
                            .machine_terminals(&machine.get(), &session.get())
                            .await;
                        let result = result.or_else(|message| {
                            // Older machines lose their shells on disconnect, but their last screens remain readable.
                            let local = shells();
                            if !local.is_empty()
                                && local.iter().all(|shell| shell.opened_at().is_none())
                            {
                                Ok(local)
                            } else {
                                Err(message)
                            }
                        });
                        listing.set(Some(result));
                    });
                };
                refresh();
                let close = move |shell: Arc<Terminal>| {
                    busy.set(true);
                    owner.run(|| {
                        spawn(async move {
                            let result = client.get().close_terminal(&shell).await;
                            busy.set(false);
                            if let Err(message) = result {
                                listing.try_set(Some(Err(message)));
                            } else if selected
                                .get_untracked()
                                .is_some_and(|s| Arc::ptr_eq(&s, &shell))
                            {
                                if let Some(next) = shells().pop() {
                                    select(next);
                                } else {
                                    leave();
                                }
                            } else if let Some(Some(Ok(mut rows))) = listing.try_get() {
                                rows.retain(|s| !Arc::ptr_eq(s, &shell));
                                listing.set(Some(Ok(rows)));
                            }
                        });
                    });
                };
                switcher(listing, refresh, selected, busy, select, close, move || {
                    new_terminal(available, open)
                })
            }),
        ))
}

// Rho limits kept shells per machine, not per session.
const SHELL_LIMIT: usize = 10;

#[derive(Clone, Copy, PartialEq)]
enum Start {
    Resume,
    New,
}

fn shell_title(shell: &Terminal) -> String {
    if shell.opened_at().is_some() {
        folder_name(shell.folder()).to_owned()
    } else {
        format!("Terminal {}", shell.number())
    }
}

/// The software keyboard is open on a phone on its side: too little height
/// for the header too.
fn typing_sideways() -> bool {
    keyboard_height() > px(0.) && window().width > window().height
}

/// What the list calls each of `shells`: a kept one by its program, as a tab
/// on the desktop, else by its folder. The same name again gets a number, the
/// oldest shell first.
fn listed_titles(shells: &[Arc<Terminal>]) -> Vec<String> {
    let mut oldest: Vec<_> = (0..shells.len()).rev().collect();
    oldest.sort_by_key(|&at| shells[at].opened_at());
    let mut titles = vec![String::new(); shells.len()];
    for at in oldest {
        let name = (shells[at].listed_program()).unwrap_or_else(|| shell_title(&shells[at]));
        let mut title = name.clone();
        let mut number = 1;
        while titles.contains(&title) {
            number += 1;
            title = format!("{name} {number}");
        }
        titles[at] = title;
    }
    titles
}

fn folder_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
}

fn opened_at(seconds: u64) -> Option<String> {
    let opened = DateTime::from_timestamp(seconds.try_into().ok()?, 0)?.with_timezone(&Local);
    let today = Local::now().date_naive();
    Some(if opened.date_naive() == today {
        crate::design::clock(opened)
    } else if Some(opened.date_naive()) == today.pred_opt() {
        "Yesterday".to_owned()
    } else {
        opened.format("%b %-d").to_string()
    })
}

fn header(
    selected: Signal<Option<Arc<Terminal>>>,
    subtitle: impl Fn() -> String + 'static,
    showing: Signal<bool>,
    busy: Signal<bool>,
    leave: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .pl(|| safe_area().left)
        .pr(|| safe_area().right + PART)
        .min_h(crate::composer::header_height)
        .style_when(typing_sideways, |s| s.hidden())
        .child(crate::header_back(leave).test_id("terminal-back"))
        .child(
            view()
                .flex_1()
                .child(
                    text(move || {
                        selected
                            .get()
                            .map_or_else(|| "Terminal".to_owned(), |s| shell_title(&s))
                    })
                    .text_size(BODY)
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .number_of_lines(1),
                )
                .child(
                    text(subtitle)
                        .text_size(px(13.))
                        .line_height(px(16.))
                        .text_color(quiet)
                        .number_of_lines(1),
                ),
        )
        .child(
            button()
                .accessibility_label("Terminals")
                .test_id("terminals")
                .has_popup(true)
                .disabled(busy)
                .expanded(move || Some(showing.get()))
                .size(px(44.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .active(|s| s.opacity(0.65))
                .style_when(busy, |s| s.opacity(0.5))
                .on_press(move || {
                    dismiss_keyboard();
                    showing.set(true);
                })
                .child(icon(Icon::Copy, 20., quiet)),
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
    connection: impl Fn() -> Option<&'static str> + Copy + 'static,
    available: impl Fn() -> bool + Copy + 'static,
    open: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    // A new native input, including a fresh composition, for every switch.
    let focused = signal(false);
    let preedit = signal(String::new());
    let ended = watch_end(shell.clone());
    let attached = signal(false);
    view()
        .key(format!("terminal-{}", shell.number()))
        .flex_1()
        .child(grid::screen(shell.clone(), focused, preedit, attached))
        .child(
            when(ended, move || {
                // Very large words leave no room for the button beside them.
                let beside = || font_scale() <= 1.3;
                view()
                    .mx(GROUP)
                    .pt(GROUP)
                    .items_start()
                    .style_when(beside, |s| s.flex_row().items_center())
                    .gap(SIBLING)
                    .child(
                        view()
                            .style_when(beside, |s| s.flex_1())
                            .child(
                                text("Shell ended")
                                    .test_id("shell-ended")
                                    .text_size(SMALL)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ink),
                            )
                            .child(dynamic(move || {
                                connection()
                                    .map(|message| text(message).text_size(SMALL).text_color(quiet))
                            })),
                    )
                    .child(
                        main_button("New shell".to_owned(), None)
                            .test_id("new-shell")
                            .px_4()
                            .disabled(move || !available())
                            .style_when(move || !available(), |s| s.opacity(0.5))
                            .on_press(open),
                    )
            })
            .otherwise(move || {
                keys::keyboard(shell.clone(), focused, preedit, attached, connection)
            }),
        )
}

type Listing = Option<Result<Vec<Arc<Terminal>>, String>>;

fn switcher<E: IntoElement + 'static>(
    listing: Signal<Listing>,
    refresh: impl Fn() + Copy + 'static,
    selected: Signal<Option<Arc<Terminal>>>,
    busy: Signal<bool>,
    select: impl Fn(Arc<Terminal>) + Copy + 'static,
    close: impl Fn(Arc<Terminal>) + Copy + 'static,
    new_terminal: impl Fn() -> E + Copy + 'static,
) -> impl IntoElement {
    dynamic(move || {
        let mut content = view().max_h(|| window().height * 0.65);
        let mut shells = match listing.get() {
            None => {
                return content.child(text("Loading…").text_color(quiet).text_size(SMALL));
            }
            Some(Err(message)) => {
                return content
                    .child(
                        text(message)
                            .text_color(|| theme().destructive)
                            .text_size(SMALL),
                    )
                    .child(
                        button()
                            .min_h(px(48.))
                            .justify_center()
                            .on_press(refresh)
                            .child(text("Retry").text_color(ink).text_size(BODY)),
                    );
            }
            Some(Ok(shells)) => shells,
        };
        if shells.iter().all(|s| s.opened_at().is_none()) {
            shells.sort_by_key(|s| s.number());
        }
        let mut kept = Vec::new();
        let mut rows = Vec::new();
        let titles = listed_titles(&shells);
        for (shell, title) in shells.into_iter().zip(titles) {
            let checked = selected
                .get_untracked()
                .is_some_and(|s| Arc::ptr_eq(&s, &shell));
            let ended = watch_end(shell.clone());
            if shell.opened_at().is_some() {
                kept.push(ended);
            }
            rows.push(row(shell, title, checked, ended, busy, select, close));
        }
        content = content.child(scroll().min_h(px(0.)).flex_shrink(1.).children(rows));
        content.child(
            when(
                move || kept.iter().filter(|ended| !ended.get()).count() >= SHELL_LIMIT,
                || {
                    view().min_h(px(56.)).justify_center().child(
                        text(format!("Limit of {SHELL_LIMIT} running shells"))
                            .test_id("terminal-limit")
                            .text_size(BODY)
                            .text_color(quiet),
                    )
                },
            )
            .otherwise(new_terminal),
        )
    })
}

fn new_terminal(
    available: impl Fn() -> bool + Copy + 'static,
    open: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id("new-terminal")
        .min_h(px(60.))
        .flex_row()
        .items_center()
        .active(|s| s.opacity(0.65))
        .disabled(move || !available())
        .style_when(move || !available(), |s| s.opacity(0.5))
        .on_press(open)
        .child(row_icon(icon(Icon::Plus, 20., ink)))
        .child(row_title("New terminal"))
}

fn row(
    shell: Arc<Terminal>,
    title: String,
    checked: bool,
    ended: Signal<bool>,
    busy: Signal<bool>,
    select: impl Fn(Arc<Terminal>) + 'static,
    close: impl Fn(Arc<Terminal>) + Copy + 'static,
) -> impl IntoElement {
    let number = shell.number();
    let folder = folder_name(shell.folder()).to_owned();
    let detail = match shell.opened_at() {
        Some(time) => {
            let time = opened_at(time).unwrap_or_default();
            match shell.listed_program() {
                Some(_) => format!("{folder} · {time}"),
                None => time,
            }
        }
        None => folder,
    };
    let action = format!("Close {title}");
    let program = signal(None);
    if shell.opened_at().is_none() && !shell.ended() {
        let shell = shell.clone();
        spawn(async move { program.set(shell.foreground().await) });
    }
    let pick = shell.clone();
    let checking = signal(false);
    view()
        .flex_row()
        .items_center()
        .child(
            button()
                .test_id(&format!("terminal-{number}"))
                .flex_1()
                .min_h(px(60.))
                .flex_row()
                .items_center()
                .selected(checked)
                .disabled(busy)
                .active(|s| s.opacity(0.65))
                .on_press(move || select(pick.clone()))
                .child(row_icon(icon(Icon::Execute, 20., quiet)))
                .child(
                    view()
                        .flex_1()
                        .child(row_title(title).number_of_lines(1))
                        .child(
                            row_detail(move || {
                                if ended.get() {
                                    return "Shell ended".to_owned();
                                }
                                match program.get() {
                                    Some(name) => format!("{name} · {detail}"),
                                    None => detail.clone(),
                                }
                            })
                            .number_of_lines(1),
                        ),
                )
                .children(checked.then(|| icon(Icon::Check, 20., ink))),
        )
        .child(
            button()
                .test_id(&format!("close-terminal-{number}"))
                .accessibility_label(action.clone())
                .size(px(44.))
                .mr(-GROUP)
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .active(|s| s.opacity(0.65))
                .disabled(move || checking.get() || busy.get())
                .on_press(move || {
                    checking.set(true);
                    let shell = shell.clone();
                    let action = action.clone();
                    spawn(async move {
                        if shell.ended() || confirm_close(&shell, &action).await {
                            close(shell);
                        } else {
                            checking.set(false);
                        }
                    });
                })
                .child(icon(Icon::Close, 20., quiet)),
        )
}

async fn confirm_close(shell: &Terminal, action: &str) -> bool {
    // Check again at the tap: the sheet's label can be stale by now.
    let program = match shell.check_foreground().await {
        Ok(ShellForeground::Running(program)) => program,
        Ok(ShellForeground::Gone) => return true,
        Err(message) => {
            let _ = alert_dialog()
                .title("Couldn’t check shell")
                .description(message)
                .cancel("ok", "OK")
                .show()
                .await;
            return false;
        }
    };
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
    alert_dialog()
        .title(format!("{action}?"))
        .description(format!(
            "Closing this shell will stop {}.",
            program.as_deref().unwrap_or("any running program")
        ))
        .cancel("cancel", "Cancel")
        .destructive("close", "Close")
        .show()
        .await
        .is_ok_and(|answer| answer.action.as_deref() == Some("close"))
}

#[cfg(all(test, unix))]
mod tests {
    use crate::tests::phone;
    use nsh_base::button;
    use nsh_core::prelude::*;
    use nsh_engine::{EngineConfig, Root};
    use rho_mobile_core::{FakeMachine, Terminal};
    use std::sync::Arc;

    fn open(desk: &FakeMachine) -> Result<nsh_testing::Headless, String> {
        desk.save_pictures_session("atlas", "Chart routes");
        let mut app = phone(desk, None);
        app.wait_for("label:Chart routes")?;
        app.press("label:Chart routes")?;
        app.wait_for("id:terminal")?;
        app.press("id:terminal")?;
        app.wait_for("id:terminal-grid")?;
        Ok(app)
    }

    /// Clearing the selection must not cancel the clipboard write.
    #[test]
    fn copy_survives_dismissing_the_selection() -> Result<(), String> {
        let desk = FakeMachine::start_kept();
        let mut app = open(&desk)?;
        desk.shells().print_shell("shell-1", b"pears");
        app.long_press_at("id:terminal-grid", point(px(32.), px(24.)))?;
        app.wait_for("text:Copy")?;
        app.press("text:Copy")?;
        app.wait_until("copied", std::time::Duration::from_secs(5), |screen| {
            screen.clipboard() == Some("pears") && screen.matches("text:Copy") == Ok(false)
        })
    }

    /// Shows a listed shell: it has no input until selected, even on a healthy
    /// link.
    fn listed<E: IntoElement>(show: impl Fn(Arc<Terminal>) -> E + 'static) -> impl IntoElement {
        use rho_mobile_core::Client;
        let desk = FakeMachine::start_kept();
        desk.save_pictures_session("atlas", "Chart routes");
        let shell = signal_with(None, SignalEquals::Never);
        spawn(async move {
            let connect = async || {
                let client = Client::new();
                client.connect(&desk.machine("desk".into())).unwrap();
                while !client.can_open_terminal("desk", "atlas") {
                    client.next_event().await;
                }
                client
            };
            connect()
                .await
                .open_terminal("desk", "atlas", (80, 15))
                .await
                .unwrap();
            let client = connect().await;
            shell.set(
                client
                    .machine_terminals("desk", "atlas")
                    .await
                    .unwrap()
                    .pop(),
            );
            stored((client, desk));
        });
        dynamic(move || shell.get().map(&show))
    }

    #[test]
    fn waiting_for_a_kept_shell_is_not_a_connection_loss() -> Result<(), String> {
        #[component]
        fn Waiting() -> impl IntoElement {
            listed(|shell| super::terminal(shell, || None, || false, || {}))
        }
        let mut app =
            nsh_testing::Headless::start(EngineConfig::new(Root::of::<Waiting>())).unwrap();
        app.wait_for("id:terminal-grid")?;
        assert!(!app.screen().matches("text:Connection lost")?);
        Ok(())
    }

    /// The machine can be back before its shell, while the keyboard is open.
    #[test]
    fn a_bar_without_keys_or_words_only_keeps_its_room() -> Result<(), String> {
        #[component]
        fn Bar() -> impl IntoElement {
            let (focused, attached) = (signal(true), signal(true));
            view()
                .flex_1()
                .child(
                    button()
                        .child(text("Detach"))
                        .on_press(move || attached.set(false)),
                )
                .child(listed(move |shell| {
                    let preedit = signal(String::new());
                    super::keys::keyboard(shell, focused, preedit, attached, || None)
                }))
        }
        let bar = |app: &nsh_testing::Headless| -> Result<_, String> {
            let (screen, bar) = (app.screen(), "id:terminal-bar");
            let style = screen.view_style(bar)?.ok_or("no bar")?;
            Ok((
                screen.layout(bar)?.map(|l| l.bounds),
                style.background_color,
            ))
        };
        let mut app = nsh_testing::Headless::start(EngineConfig::new(Root::of::<Bar>())).unwrap();
        app.set_viewport(size(px(874.), px(402.)))?;
        app.set_environment("sideways", |e| e.keyboard_height = px(209.))?;
        app.wait_for("id:terminal-keys")?;
        let (place, fill) = bar(&app)?;
        assert!(fill.is_some());
        app.press("text:Detach")?;
        app.wait_for_gone("id:terminal-keys", std::time::Duration::from_secs(5))?;
        assert_eq!(bar(&app)?, (place, None));
        app.press("label:Hide keyboard")?;
        app.wait_for_gone("id:terminal-bar", std::time::Duration::from_secs(5))
    }

    /// A lost machine must take the keys away without losing focus or ending
    /// the shell, whether the app keeps trying it or has to be told to.
    #[test]
    fn kept_shell_recovers_with_the_keyboard_open() -> Result<(), String> {
        for refused in [false, true] {
            let desk = FakeMachine::start_kept();
            let mut app = open(&desk)?;
            app.press("id:terminal-grid")?;
            app.wait_for("id:terminal-keys")?;
            let fake = desk.shells();
            use nsh_core::platform::Lifecycle;
            let (dir, lost) = (
                tempfile::tempdir().unwrap(),
                format!(
                    "text:{}",
                    if refused {
                        "Update rho"
                    } else {
                        "Connection lost"
                    }
                ),
            );
            let updated = dir.path().join("rho");
            if refused {
                let cost = rho_mobile_core::RestartCost {
                    in_progress: 0,
                    clients: 0,
                };
                fake.speak_older_protocol(cost, &updated);
            } else {
                fake.turn_away(usize::MAX);
            }
            fake.crash();
            app.wait_for(&lost)?;
            assert!(!app.screen().matches("id:terminal-keys")?);
            app.press_char("x")?;
            app.compose("id:terminal-input", "discard")?;
            fake.turn_away(0);
            std::fs::write(&updated, "").unwrap();
            app.set_environment("background", |e| e.lifecycle = Lifecycle::Background)?;
            app.set_environment("foreground", |e| e.lifecycle = Lifecycle::Active)?;
            app.wait_for("id:terminal-keys")?;
            assert!(!app.screen().matches(&lost)?);
            app.press_key("Enter")?;
            app.press_char("y")?;
            crate::tests::wait_for_machine(&mut app, "input after reconnect", || {
                fake.shell_input("shell-1") == b"y"
            });
            fake.exit_shell("shell-1");
            app.wait_for("id:new-shell")?;
        }
        Ok(())
    }

    /// Without the key, a phone on its side has no way back to the header.
    #[test]
    fn hiding_the_keyboard_sideways_brings_the_header_back() -> Result<(), String> {
        let desk = FakeMachine::start_kept();
        let mut app = open(&desk)?;
        app.press("id:terminal-grid")?;
        app.wait_for("id:terminal-keys")?;
        app.set_environment("keyboard", |e| e.keyboard_height = px(336.))?;
        assert!(!app.screen().matches("label:Hide keyboard")?);
        app.set_viewport(size(px(874.), px(402.)))?;
        app.set_environment("sideways", |e| e.keyboard_height = px(209.))?;
        app.wait_for_gone("id:terminal-back", std::time::Duration::from_secs(5))?;
        // A dropped link takes the other keys away, not this one.
        use nsh_core::platform::Lifecycle;
        desk.shells().turn_away(usize::MAX);
        desk.shells().crash();
        app.wait_for("text:Connection lost")?;
        assert!(app.screen().matches("label:Hide keyboard")?);
        desk.shells().turn_away(0);
        app.set_environment("background", |e| e.lifecycle = Lifecycle::Background)?;
        app.set_environment("foreground", |e| e.lifecycle = Lifecycle::Active)?;
        app.wait_for("id:terminal-keys")?;
        app.press("label:Hide keyboard")?;
        app.wait_for_gone("id:terminal-keys", std::time::Duration::from_secs(5))?;
        app.set_environment("keyboard closed", |e| e.keyboard_height = px(0.))?;
        app.press("id:terminal-back")?;
        app.wait_for("id:composer")
    }

    /// Shells of one folder must be told apart before one is closed.
    #[test]
    fn listed_shells_have_names_of_their_own() -> Result<(), String> {
        let desk = FakeMachine::start_kept();
        let mut app = open(&desk)?;
        let timeout = std::time::Duration::from_secs(5);
        for _ in 0..2 {
            app.press("id:terminals")?;
            app.wait_for("id:new-terminal")?;
            app.press("id:new-terminal")?;
            app.wait_until("Terminals available again", timeout, |screen| {
                screen.matches("id:done") == Ok(false) && screen.enabled("id:terminals") == Ok(true)
            })?;
        }
        for (shell, program) in [
            ("shell-1", "bash"),
            ("shell-2", "cargo"),
            ("shell-3", "bash"),
        ] {
            desk.shells().run_in_shell(shell, program);
        }
        app.press("id:terminals")?;
        for name in ["bash", "cargo", "bash 2"] {
            app.wait_for(&format!("label:Close {name}"))?;
        }
        Ok(())
    }

    /// At capacity, ending another shell must free a slot without losing the active one.
    #[test]
    fn kept_shell_limit_allows_closing_a_background_shell() -> Result<(), String> {
        let desk = FakeMachine::start_kept();
        let mut app = open(&desk)?;
        let timeout = std::time::Duration::from_secs(5);
        let ready = |screen: &nsh_testing::Screen| {
            screen.matches("id:done") == Ok(false) && screen.enabled("id:terminals") == Ok(true)
        };
        for number in 2..=10 {
            app.press("id:terminals")?;
            app.wait_for("id:new-terminal")?;
            app.press("id:new-terminal")?;
            app.wait_until("Terminals available again", timeout, ready)?;
            assert_eq!(desk.shells().running_shells(), number);
        }
        app.press("id:terminals")?;
        app.wait_for("id:terminal-limit")?;
        app.answer_dialogs_myself();
        app.press("id:close-terminal-9")?;
        app.wait_until(
            "a warning for an unknown foreground job",
            timeout,
            |screen| !screen.dialogs().is_empty() || desk.shells().running_shells() < 10,
        )?;
        let dialog = app
            .pending_dialog()
            .expect("warn before stopping an unknown job");
        assert_eq!(
            dialog.message.as_deref(),
            Some("Closing this shell will stop any running program.")
        );
        app.answer_dialog(nsh_testing::DialogAnswer::Press("Close".into()))?;
        app.wait_for("id:new-terminal")?;
        assert_eq!(desk.shells().running_shells(), 9);
        app.press("id:new-terminal")?;
        app.wait_until("Terminals available again", timeout, ready)?;
        assert_eq!(desk.shells().running_shells(), 10);
        Ok(())
    }
}
