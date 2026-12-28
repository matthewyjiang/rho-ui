//! The terminal beyond its shell: its scrollback, its links, what a
//! dropped connection leaves, and the panel moving over it. What the shell
//! gets is in `the_terminal_surface_runs_a_shell`.

#![cfg(unix)]

use gpui_kit::{
    point, InputEvent as _, Modifiers, ModifiersChangedEvent, MouseMoveEvent, Point, ScrollDelta,
};
use rho_ui_core::{fake_sshd::FakeSshd, REDIAL_WAIT};

use super::*;
use crate::{
    desktop::Handed,
    machines::{MachineId, MachineStatus, RemoteMachine},
};

impl Harness {
    /// Runs `command` in the terminal's shell.
    fn run_in_terminal(&mut self, command: &str) {
        self.input_method(|input, cx| input.commit_text(command, cx));
        self.press_in_terminal("enter");
    }

    /// Waits for `what`, a line of the terminal that says `line`.
    fn wait_for_line(&mut self, what: &str, line: &str) {
        self.wait_for_terminal(what, |lines| lines.iter().any(|shown| shown == line));
    }

    /// Waits for the terminal to show `line`, the last a command prints, and
    /// the shell's prompt after it, so nothing more moves the screen.
    fn wait_for_prompt_after(&mut self, line: &str) {
        self.wait_for_terminal(line, |lines| {
            lines.windows(2).any(|pair| pair == [line, "$"])
        });
    }

    /// Runs `act`, then draws only what it changed, as the app does.
    /// [`Self::act`] has the whole window drawn anew.
    fn as_the_app_draws(&mut self, act: impl FnOnce(&mut Window, &mut App)) {
        self.cx
            .update_window(self.window, |_, window, cx| act(window, cx))
            .expect("window is open");
        self.cx.run_until_parked();
    }

    fn press_in_terminal(&mut self, key: &str) {
        self.act(|window, cx| window.press(key, cx));
    }

    /// The numbers on the terminal's screen, as `seq` prints them.
    fn terminal_numbers(&mut self) -> Vec<u32> {
        let lines = self.terminal_lines();
        lines.iter().filter_map(|line| line.parse().ok()).collect()
    }
}

/// The lines above the screen are reached with Shift+Page Up and the
/// scrollbar, and typing goes back to the bottom. A full-screen program
/// that takes no mouse has none: it gets the wheel as arrow keys, and
/// Shift+Page Up itself.
#[test]
fn the_terminal_scrolls_back_without_the_wheel() {
    let mut ui = Harness::with_terminal("terminal-scrollback");
    ui.run_in_terminal("seq 200");
    ui.wait_for_prompt_after("200");
    let bottom = ui.terminal_numbers();
    shots(&mut ui, "bottom");
    ui.press_in_terminal("shift-pageup");
    let up = ui.terminal_numbers();
    assert!(up[0] < bottom[0], "{} is above {}", up[0], bottom[0]);
    shots(&mut ui, "scrolled-up");
    ui.press_in_terminal("shift-pagedown");
    assert_eq!(ui.terminal_numbers(), bottom);

    // The scrollbar runs down the terminal's right edge.
    let terminal = ui.bounds_of("terminal");
    let track = point(terminal.right() - px(3.), terminal.top() + px(6.));
    ui.act(|window, cx| {
        window.pointer_down(track, MouseButton::Left, cx);
        window.pointer_up(track, MouseButton::Left, cx);
    });
    assert_eq!(ui.terminal_numbers()[0], 1, "a click at its top");
    ui.press_in_terminal("x");
    ui.wait_for_line("the bottom, where it was typed", "$ x");

    ui.press_in_terminal("ctrl-u");
    ui.run_in_terminal(r"printf '\033[?1049h\033[Hready\n'; cat -v");
    ui.wait_for_terminal("the full-screen program", |lines| lines[0] == "ready");
    ui.act(|window, cx| {
        // By the pixel, as the app glides a notch: a line is 20 high.
        let up = ScrollDelta::Pixels(point(px(0.), px(45.)));
        let down = ScrollDelta::Pixels(point(px(0.), px(-30.)));
        window.scroll("terminal", up, cx);
        window.scroll("terminal", down, cx);
        window.press("shift-pageup", cx);
    });
    ui.wait_for_terminal("the wheel as arrows, then the key", |lines| {
        lines[1] == "^[[A^[[A^[[B^[[5;2~"
    });
}

/// Ctrl+click (Cmd on macOS) opens the web page under the pointer, as a
/// link in a message does; a click without it opens nothing, nor does a
/// drag that selects.
#[test]
fn a_terminal_link_opens_with_the_modifier_held() {
    let mut ui = Harness::with_terminal("terminal-link");
    ui.act(|window, _| window.activate_window());
    ui.run_in_terminal(
        r"printf 'at \033]8;;https://real.dev/\033\\http://shown.dev\033]8;;\033\\\n'",
    );
    ui.wait_for_prompt_after("at http://shown.dev");
    let (_, cell) = ui.terminal_cell("at http://shown.dev", 6);
    let hover = |ui: &mut Harness, position: Point<Pixels>, modifiers: Modifiers| {
        ui.act(|window, cx| {
            let event = MouseMoveEvent {
                position,
                modifiers,
                ..Default::default()
            };
            window.dispatch_event(event.to_platform_input(), cx);
        });
        ui.label("terminal-link-address")
    };
    assert_eq!(hover(&mut ui, cell.center(), Modifiers::default()), None);
    ui.click_terminal(cell.center(), ClickOptions::new());
    assert_eq!(*ui.handed.borrow(), [], "a plain click selects");

    let held = ui.cx.update(|cx| Modifiers::secondary_key(cx));
    assert_eq!(
        hover(&mut ui, cell.center(), held).as_deref(),
        Some("https://real.dev/"),
        "where it goes, not what it says"
    );
    shots(&mut ui, "held");
    ui.click("composer");
    assert!(hover(&mut ui, cell.center(), held).is_some());
    ui.act(|window, cx| {
        let released = ModifiersChangedEvent::default();
        window.dispatch_event(released.to_platform_input(), cx);
    });
    assert_eq!(
        ui.label("terminal-link-address"),
        None,
        "let go of with the keyboard in the composer"
    );
    let (_, end) = ui.terminal_cell("at http://shown.dev", 12);
    ui.act(|window, cx| {
        let drag = |position| {
            MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                modifiers: held,
            }
            .to_platform_input()
        };
        window.pointer_down(cell.center(), MouseButton::Left, cx);
        window.dispatch_event(drag(end.center()), cx);
        window.pointer_up(end.center(), MouseButton::Left, cx);
    });
    assert_eq!(*ui.handed.borrow(), [], "a drag selects");
    ui.click_terminal(cell.center(), ClickOptions::new().with_modifiers(held));
    assert_eq!(
        *ui.handed.borrow(),
        [Handed::Page("https://real.dev/".to_owned())]
    );

    ui.run_in_terminal(r"printf '\033[?1000hmouse\n'");
    ui.wait_for_prompt_after("mouse");
    assert_eq!(
        hover(&mut ui, cell.center(), held),
        None,
        "the program gets the click"
    );
    let shift = Modifiers {
        shift: true,
        ..held
    };
    assert!(hover(&mut ui, cell.center(), shift).is_some());
}

/// A full-screen program whose shell stops keeps every row it drew, though
/// the line over it leaves the pane shorter, and leaves the app its keys.
#[test]
fn a_stopped_full_screen_program_keeps_its_top_rows() {
    let mut ui = Harness::with_terminal("terminal-stopped-full-screen");
    // The cursor on the last row, so a shorter screen would lose the first.
    ui.run_in_terminal(r"printf '\033[?1049h\033[Htop\033[999Hbottom'; cat");
    ui.wait_for_terminal("the full-screen program", |lines| {
        lines.last().is_some_and(|line| line == "bottom")
    });
    let screen = ui.terminal_lines();
    ui.fake().restart();
    ui.wait_until("the shell stopped", |window, _, _| {
        is_visible(window, "terminal-stopped")
    });
    ui.frame();
    assert_eq!(ui.terminal_lines(), screen);
    shots(&mut ui, "stopped");
    ui.act(|window, cx| {
        window.press("secondary-l", cx);
        window.input("next", cx);
    });
    assert_eq!(ui.composer_text(), "next", "the app has its keys back");
}

/// A terminal whose machine's connection drops keeps its last screen and
/// the lines above it, to scroll and copy but not to type in, also when
/// Restart is pressed too soon or its shell can't start. Once the machine is
/// back, Restart, which Tab reaches, starts a shell that has the keyboard.
#[test]
fn a_dropped_link_keeps_the_terminals_last_screen() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = dir.path().join("home");
    let remote = FakeDaemon::start(Script::default());
    remote.set_shell(&TEST_SHELL);
    reconnect::install_rho(&home, &remote);
    remote.save_session("build", &home, "build");
    keep(&remote, &["build"]);
    let sshd = FakeSshd::start(&home);
    let mut settings = Settings::default();
    settings.machines = vec![RemoteMachine::new("box")];
    let local = FakeDaemon::start(Script::default());
    let mut ui = Harness::open_with(
        "terminal-dropped",
        local.target(),
        Some(local),
        Machines {
            settings,
            remote_ssh: vec![("box".to_owned(), sshd.target())],
            ..Machines::default()
        },
    );
    ui.wait_until("box's session", |window, _, _| {
        is_visible(window, "session-box-build")
    });
    ui.click("session-box-build");
    ui.wait_for_session("the replayed history", |session| !session.is_replaying());
    ui.toggle_panel_key();
    ui.click("open-surface-terminal");
    ui.wait_for_shell();
    ui.click("terminal");
    // It takes the mouse, which would keep a drag from selecting.
    ui.run_in_terminal(r"seq 100; printf '\033[?1000hbuild failed\n'");
    ui.wait_for_prompt_after("build failed");
    // A prompt marked as one, as fish marks its own.
    ui.run_in_terminal(r"PS1=$(printf '\033]133;A\033\\> ')");
    ui.wait_for_line("the marked prompt", ">");
    ui.input_method(|input, cx| input.commit_text("unsent", cx));
    ui.wait_for_line("the unsent command", "> unsent");

    sshd.unreachable();
    sshd.cut();
    ui.wait_until("the shell stopped", |window, _, _| {
        is_visible(window, "terminal-stopped")
    });
    shots(&mut ui, "stopped");
    let screen = ui.terminal_lines();
    assert!(screen.iter().any(|line| line == "build failed"));
    assert!(screen.iter().any(|line| line == "> unsent"));
    ui.press_in_terminal("x");
    assert_eq!(ui.terminal_lines(), screen, "it takes no typing");
    let (_, first) = ui.terminal_cell("build failed", 0);
    let (_, last) = ui.terminal_cell("build failed", 4);
    let (from, to) = (first.left_center(), last.right_center());
    ui.act(|window, cx| {
        window.drag(from + point(px(1.), px(0.)), to - point(px(1.), px(0.)), cx);
    });
    assert_eq!(ui.copy_from_terminal().as_deref(), Some("build"));
    let there = MachineId::remote("box");
    ui.wait_until("the machine gone", |_, cx, app| {
        app.machine_status(&there, cx) == Some(MachineStatus::Connecting)
    });
    ui.click("terminal-restart");
    assert_eq!(ui.terminal_lines(), screen, "nothing to restart it on yet");
    ui.click("terminal");
    ui.press_in_terminal("shift-pageup");
    assert!(ui.terminal_numbers()[0] < 70, "the lines above are kept");
    let up = (ui.terminal_lines(), ui.bounds_of("terminal"));

    sshd.reachable();
    ui.poll(
        WAIT,
        "the machine back",
        |ui| {
            ui.cx.advance_clock(REDIAL_WAIT);
            ui.frame();
            let app = ui.app.clone();
            ui.cx.update(|cx| {
                matches!(
                    app.read(cx).machine_status(&there, cx),
                    Some(MachineStatus::Ready { .. })
                )
            })
        },
        Harness::labels_seen,
    );
    remote.set_shell(Path::new("/no/such/shell"));
    ui.click("terminal-restart");
    ui.wait_until("the shell that can't start", |window, _, _| {
        is_visible(window, "terminal-stopped")
    });
    // A reason several lines long, in any font.
    let still = (ui.terminal_lines(), ui.bounds_of("terminal"));
    assert_eq!(still, up, "the last screen stays where it was");
    remote.set_shell(&TEST_SHELL);
    ui.click("terminal");
    ui.press_in_terminal("tab");
    ui.shot("restart-focused");
    ui.press_in_terminal("enter");
    ui.wait_for_shell();
    ui.act(|window, cx| {
        assert!(!is_visible(window, "terminal-stopped"));
        window.press("y", cx);
    });
    ui.wait_for_line("what is typed next", "$ y");
}

/// A terminal that prints on every frame of the right panel's slide goes on
/// working: GPUI Fast can panic if the panel's place in the element tree
/// changes as it moves ([`crate::motion::column`]).
#[test]
fn a_terminal_prints_as_the_panel_shuts_and_opens() {
    let mut ui = Harness::with_terminal("terminal-panel-slides");
    let terminal = ui.terminal();
    for open in [false, true] {
        ui.press_in_terminal("secondary-alt-b");
        // The slide's 180 ms, and a few frames at rest.
        for _ in 0..16 {
            ui.cx.advance_clock(Duration::from_millis(16));
            ui.as_the_app_draws(|window, cx| {
                window.simulate_next_frame(cx);
            });
            // As new output does.
            ui.as_the_app_draws(|_, cx| terminal.update(cx, |_, cx| cx.notify()));
        }
        ui.wait_until("the panel, shut or open", |window, _, _| {
            is_visible(window, "right-panel") == open
        });
    }
    ui.click("terminal");
    ui.run_in_terminal("echo here");
    ui.wait_for_line("the shell's answer", "here");
}
