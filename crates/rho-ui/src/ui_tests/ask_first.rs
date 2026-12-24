//! What asks, or offers Undo, before a click loses work, and what closes at
//! once because it would lose nothing. A side chat, a machine, a sign-in
//! and Rho's settings ask in the tests of each.

use super::configured::{retype, reveal, wait_gone};
use super::*;

const EDITOR: &str = "agent-def-file";

/// A way to close a dialog.
pub(super) type Close = fn(&mut Harness);

/// Whether a confirmation is up.
pub(super) fn asking(ui: &mut Harness) -> bool {
    ui.settle();
    ui.cx
        .update_window(ui.window, |_, window, _| is_visible(window, "confirm-ok"))
        .expect("window is open")
}

/// What the question on screen says under its title.
pub(super) fn question(ui: &mut Harness) -> String {
    ui.settle();
    ui.cx
        .update_window(ui.window, |_, window, _| {
            let said = window.elements();
            let said = said.iter().filter_map(|element| element.description());
            said.collect::<Vec<_>>().join("\n")
        })
        .expect("window is open")
}

fn open_reviewer(ui: &mut Harness) {
    reveal(ui, "agent-def-reviewer/edit");
    ui.click("agent-def-reviewer/edit");
    ui.wait_until("the file's text", |window, _, _| {
        window
            .try_find("agent-def-file-save")
            .is_some_and(|save| save.disabled() != Some(true))
    });
    ui.settle();
}

pub(super) fn click_at(ui: &mut Harness, at: gpui_kit::Point<Pixels>) {
    ui.act(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
}

/// Clicks in the window's left margin, outside every dialog.
pub(super) fn click_outside(ui: &mut Harness) {
    click_at(ui, gpui_kit::point(px(20.), px(400.)));
}

/// Clicks the × of the dialog on top, as the one below has its own.
pub(super) fn click_close(ui: &mut Harness) {
    let at = ui
        .cx
        .update_window(ui.window, |_, window, _| {
            window
                .elements()
                .iter()
                .rfind(|element| element.visible() && element.label() == Some("Close"))
                .map(|close| close.bounds().center())
        })
        .expect("window is open")
        .expect("the dialog has a ×");
    click_at(ui, at);
}

/// A settings file's dialog closes at once untouched. Once its text is
/// edited, Escape, a click outside and the × each ask first; Cancel keeps
/// the edits, and Discard closes the dialog alone, writing nothing.
#[test]
fn unsaved_edits_to_a_settings_file_are_discarded_only_when_confirmed() {
    let mut ui = Harness::start("ask-file", Script::default());
    ui.cx.update(|cx| {
        let mut settings = cx.global::<Settings>().clone();
        settings.smooth_scroll = SmoothScroll::Off;
        settings.apply(cx);
    });
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Agents");
    ui.wait_until("the agents", |window, _, _| {
        is_visible(window, "agent-def-new")
    });
    let before = ui.fake().agent_text("reviewer", None).expect("a file");

    open_reviewer(&mut ui);
    ui.act(|window, cx| window.press("escape", cx));
    assert!(!asking(&mut ui), "nothing to lose");
    wait_gone(&mut ui, EDITOR);

    open_reviewer(&mut ui);
    retype(&mut ui, "agent-def-file-text", "my long rewritten prompt");
    let ways: [(&str, Close); 3] = [
        ("escape", |ui| {
            ui.act(|window, cx| window.press("escape", cx));
        }),
        ("a click outside", click_outside),
        ("the close button", click_close),
    ];
    for (way, close) in ways {
        close(&mut ui);
        assert!(asking(&mut ui), "{way} asks");
        shots(&mut ui, "asks");
        ui.act(|window, cx| window.press("enter", cx));
        assert!(!asking(&mut ui), "Cancel closes the question");
        ui.act(|window, _| {
            assert!(is_visible(window, EDITOR), "{way}, cancelled, keeps it");
        });
    }
    // The text typed is still there to save or lose.
    ui.act(|window, cx| window.press("escape", cx));
    ui.click("confirm-ok");
    wait_gone(&mut ui, EDITOR);
    ui.act(|window, _| assert!(is_visible(window, "settings-view"), "Settings stays"));
    assert_eq!(ui.fake().agent_text("reviewer", None), Some(before));
}

/// A discarded draft comes back with Undo as it was: its message, its
/// session and the model picked there. Without Undo it goes with its
/// notice, and its session with it.
#[test]
fn a_discarded_draft_comes_back_with_undo() {
    let mut ui = Harness::start("ask-draft", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    let (row, session) = leave_a_draft(&mut ui, "fix the flaky test");
    ui.act(|window, cx| window.click(row.clone(), cx));
    ui.click("config-panel");
    ui.click("model-fake/large");
    ui.wait_until("the model picked", |window, _, _| {
        window
            .try_find("config-panel")
            .and_then(|button| button.label().map(str::to_owned))
            .is_some_and(|label| label.starts_with("Large"))
    });
    ui.act(|window, cx| window.press("escape", cx));
    ui.settle();

    // Discarded on screen, it leaves the pane too.
    let discard = |ui: &mut Harness| {
        ui.act(|window, cx| window.hover(row.clone(), cx));
        ui.click("discard-draft");
        ui.wait_until("the draft gone", |window, _, app| {
            !is_visible(window, row.clone()) && app.draft().is_none()
        });
    };
    discard(&mut ui);
    // Past the notice's entrance.
    ui.cx.advance_clock(Duration::from_millis(500));
    shots(&mut ui, "undo");
    ui.click("undo-discard");
    ui.wait_until("the draft back as it was", |window, cx, app| {
        is_visible(window, row.clone())
            && app.draft().is_some_and(|draft| {
                let draft = draft.read(cx);
                draft.composer_prompt(cx).text() == "fix the flaky test"
                    && draft.session_key().as_ref() == Some(&session)
            })
    });
    assert!(
        ui.label("config-panel")
            .is_some_and(|label| label.starts_with("Large")),
        "with its model"
    );
    // Its notice going takes nothing with it now.
    ui.settle();
    assert_eq!(ui.fake().followers(session.id.as_str()), 1);

    discard(&mut ui);
    ui.poll(
        WAIT,
        "the draft's session let go with its notice",
        |ui| {
            ui.cx.advance_clock(Duration::from_secs(1));
            ui.frame();
            ui.fake().followers(session.id.as_str()) == 0
        },
        Harness::labels_seen,
    );
    ui.act(|window, _| assert!(!is_visible(window, "undo-discard")));
}

/// Discarding a draft whose message still waits to go calls the message
/// off: its session opening while Undo is on offer sends nothing.
#[test]
fn a_discarded_draft_sends_nothing() {
    let mut ui = Harness::start("ask-draft-sending", Script::default());
    ui.wait_until("saved sessions in the sidebar", |window, _, _| {
        is_visible(window, "session-local-s1")
    });
    ui.fake().hold(Answers::Attaches);
    ui.click("new-session");
    close_project_window(&mut ui);
    ui.wait_for_daemon("the draft's attach asked", |fake| {
        fake.waiting(Answers::Attaches) == 1
    });
    ui.type_in("list files");
    let row = draft_row(&mut ui);
    let app = ui.app.clone();
    let draft = ui
        .cx
        .update(|cx| app.read(cx).draft().expect("the draft is on screen"));
    let session = ui
        .cx
        .update(|cx| draft.read(cx).session_key().expect("its session is open"));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the message waiting", |_, cx, _| {
        draft.read(cx).waits_to_send()
    });
    ui.click("session-local-s1");
    ui.act(|window, cx| window.hover(row.clone(), cx));
    ui.click("discard-draft");
    ui.fake().release(Answers::Attaches);
    ui.wait_until("the discarded draft's session attached", |_, cx, _| {
        draft
            .read(cx)
            .session()
            .is_some_and(|session| !session.is_attaching())
    });
    // Past the notice's entrance.
    ui.settle();
    ui.click("undo-discard");
    ui.wait_until("the draft listed again", |window, _, _| {
        is_visible(window, row.clone())
    });
    ui.act(|window, cx| window.click(row.clone(), cx));
    ui.wait_until("its message back in the composer", |_, cx, app| {
        app.draft()
            .is_some_and(|draft| draft.read(cx).composer_prompt(cx).text() == "list files")
    });
    assert_eq!(ui.fake().prompts(session.id.as_str()), 0, "nothing sent");
}

/// A setting reset while the keyboard is in its box stays reset: a box that
/// kept the old text would write it back at the next Enter, or as it loses
/// the keyboard.
#[test]
fn a_setting_reset_from_its_own_box_stays_reset() {
    let fake = FakeDaemon::start(Script::default());
    let mut ui = Harness::open("ask-reset", fake.target(), None, Projects::default());
    let timeout_is =
        |seconds| fake.agent_setting("tools.shell_timeout") == Some(SettingValue::Integer(seconds));
    open_settings(&mut ui);
    open_settings_page(&mut ui, "Rho");
    ui.act(|window, cx| window.press("secondary-f", cx));
    ui.act(|window, cx| window.input("shell timeout", cx));
    click_label(&mut ui, "Shell timeout");
    ui.act(|window, cx| window.press(key("ctrl-a", "cmd-a"), cx));
    ui.act(|window, cx| window.input("90", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_until("the timeout saved", |_, _, _| timeout_is(90));

    ui.click("reset");
    ui.click("confirm-ok");
    ui.wait_until("the timeout reset", |_, _, _| timeout_is(120));
    // The keyboard is back in the box, and Enter writes what it holds.
    ui.act(|window, cx| window.press("enter", cx));
    ui.settle();
    assert!(timeout_is(120), "the box kept its old text");
}

/// Closing a terminal that runs a program asks, naming it. One whose
/// program ended while another tab showed, so its name is old, closes at
/// once: its machine is asked again first.
#[cfg(unix)]
#[test]
fn a_terminal_running_a_program_asks_before_it_closes() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let (pipe, ended) = (dir.path().join("pipe"), dir.path().join("ended"));
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .expect("mkfifo runs");
    assert!(made.success(), "mkfifo made the pipe");

    let mut ui = Harness::with_terminal("ask-terminal");
    let command = format!("cat {}; : > {}", pipe.display(), ended.display());
    ui.input_method(|input, cx| input.commit_text(&command, cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_label("panel-tab-terminal", "cat");

    let ask = |ui: &mut Harness| {
        ui.wait_until("the question", |window, _, _| {
            is_visible(window, "confirm-ok")
        });
        ui.settle();
    };
    // From the keyboard, as from the pane's menu.
    ui.act(|window, cx| window.press(key("ctrl-shift-w", "cmd-w"), cx));
    ask(&mut ui);
    ui.act(|window, cx| window.press("enter", cx));
    assert!(!asking(&mut ui));
    // And from the tab.
    ui.act(|window, cx| window.hover("panel-tab-terminal", cx));
    ui.click("close-panel-tab-terminal");
    ask(&mut ui);
    shots(&mut ui, "running");
    ui.act(|window, cx| window.press("enter", cx));
    assert!(!asking(&mut ui));
    assert_eq!(ui.terminal_panes(), 1, "Cancel keeps it");

    // The other terminal's shell running means the daemon answered what was
    // asked before about this one. Nothing moves the clock until this one
    // closes, so it isn't asked about again and keeps its old name.
    let open_another = |ui: &mut Harness| {
        ui.click("panel-surfaces");
        click_menu_item(ui, "Terminal");
        ui.wait_for_shell();
        ui.click("terminal");
    };
    open_another(&mut ui);
    std::fs::write(&pipe, "").expect("cat reads the pipe's end");
    wait_for_file(&mut ui, &ended, "cat ended");
    assert_eq!(ui.label("panel-tab-terminal").as_deref(), Some("cat"));
    ui.act(|window, cx| window.hover("panel-tab-terminal", cx));
    ui.click("close-panel-tab-terminal");
    ui.wait_until("the terminal closed", |window, _, _| {
        !is_visible(window, "panel-tab-terminal")
    });
    assert!(!asking(&mut ui), "nothing to lose");

    // One whose program started once another tab showed still has its
    // shell's name, and asks too. Confirmed, it closes and the program ends.
    let held = dir.path().join("held");
    let made = std::process::Command::new("mkfifo")
        .arg(&held)
        .status()
        .expect("mkfifo runs");
    assert!(made.success(), "mkfifo made the pipe");
    let command = format!("read go < {}; cat {}", pipe.display(), held.display());
    ui.input_method(|input, cx| input.commit_text(&command, cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_shell_name("panel-tab-terminal-2");
    let shell = ui.label("panel-tab-terminal-2");
    open_another(&mut ui);
    // Past the last look at it, which the daemon answers before the echo.
    for _ in 0..3 {
        ui.settle();
    }
    ui.input_method(|input, cx| input.commit_text("echo answered", cx));
    ui.act(|window, cx| window.press("enter", cx));
    ui.wait_for_terminal("the echo", |lines| {
        lines.iter().any(|line| line == "answered")
    });
    std::fs::write(&pipe, "go\n").expect("the shell reads the pipe");
    // Opens once `cat` has it open, and holds `cat` until it is dropped.
    let _held = std::fs::File::create(&held).expect("cat reads the pipe");
    assert_eq!(
        ui.label("panel-tab-terminal-2"),
        shell,
        "still its old name"
    );
    ui.act(|window, cx| window.hover("panel-tab-terminal-2", cx));
    ui.click("close-panel-tab-terminal-2");
    ui.click("confirm-ok");
    ui.wait_for_daemon("its shell gone", |fake| fake.running_shells() == 1);
}
